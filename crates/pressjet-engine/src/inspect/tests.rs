use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;

/// The environment variable naming a directory to keep every report the tests render in, so
/// `scripts/check-spec.py` can validate them against `spec/inspection.schema.json`.
const KEEP_REPORTS: &str = "PRESSJET_INSPECTION_REPORTS";

/// [`crate::inspect`], keeping the report in the directory [`KEEP_REPORTS`] names, if any.
fn inspect(
    request: &serde_json::Value,
    limits: &crate::limits::Limits,
    options: &InspectOptions,
) -> Result<Inspected, crate::Error> {
    let inspected = crate::inspect(request, limits, options)?;

    keep(&inspected.inspection);

    Ok(inspected)
}

fn keep(report: &serde_json::Value) {
    static KEPT: AtomicUsize = AtomicUsize::new(0);

    let Some(directory) = std::env::var_os(KEEP_REPORTS) else {
        return;
    };
    let directory = std::path::PathBuf::from(directory);
    let test = std::thread::current().name().unwrap_or("report").replace("::", "-");
    let index = KEPT.fetch_add(1, Ordering::Relaxed);

    std::fs::create_dir_all(&directory).expect("the report directory");
    std::fs::write(
        directory.join(format!("{test}-{index}.json")),
        serde_json::to_vec(report).expect("JSON"),
    )
    .expect("a kept report");
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn time_of(recording: &Recording, phase: Phase) -> f64 {
    recording.phases.iter().find(|(seen, _)| *seen == phase).map(|(_, ms)| *ms).expect("phase")
}

#[test]
fn off_by_default() {
    assert!(!is_on());
    assert_eq!(span(Phase::Layout, || 1), 1);
}

#[test]
fn record_switches_on_and_off() {
    let (on, _) = record(is_on);

    assert!(on);
    assert!(!is_on());
}

#[test]
fn off_after_panic() {
    let _ = std::panic::catch_unwind(|| record(|| panic!("boom")));

    assert!(!is_on());
}

#[test]
fn exclusive_time() {
    let ((), recording) = record(|| {
        span(Phase::Pagination, || {
            sleep(20);
            span(Phase::Layout, || sleep(30));
        });
    });
    let layout = time_of(&recording, Phase::Layout);
    let pagination = time_of(&recording, Phase::Pagination);

    assert!(layout >= 25.0, "layout {layout}");
    assert!((15.0..45.0).contains(&pagination), "pagination {pagination}");
    assert!(recording.total_ms >= layout + pagination);
}

#[test]
fn phases_in_fixed_order() {
    let layout: serde_json::Value =
        serde_json::from_str(include_str!("../../../../spec/fixtures/invoice.document.json"))
            .expect("fixture");
    let (pdf, recording) =
        record(|| crate::layout::generate(Some(&layout), None, &crate::limits::Limits::default()));

    assert!(pdf.expect("a PDF").starts_with(b"%PDF-"));
    let phases: Vec<Phase> = recording.phases.iter().map(|(phase, _)| *phase).collect();

    assert!(phases.windows(2).all(|pair| pair[0] < pair[1]), "{phases:?}");
    for phase in [Phase::Build, Phase::Layout, Phase::Pagination, Phase::Paint] {
        assert!(phases.contains(&phase), "{phase:?} missing");
    }
    assert!(recording.phases.iter().all(|(_, ms)| *ms >= 0.0));
}

mod report {
    use std::collections::BTreeSet;

    use base64::Engine;
    use serde_json::{Value, json};

    use super::inspect;
    use crate::inspect::InspectOptions;
    use crate::limits::Limits;
    use crate::{check_and_generate, generate_request};

    fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": kind, "properties": properties, "children": children })
    }

    fn request(children: Vec<Value>) -> Value {
        let page = node("page", json!({ "size": "LETTER" }), children);

        json!({ "version": 1, "layout": node("document", json!({}), vec![page]) })
    }

    fn inspected(request: &Value) -> Value {
        inspect(request, &Limits::default(), &InspectOptions::default())
            .expect("an inspection")
            .inspection
    }

    /// Every box of every page, depth first.
    fn boxes(inspection: &Value) -> Vec<(usize, Value)> {
        fn walk(page: usize, node: &Value, out: &mut Vec<(usize, Value)>) {
            out.push((page, node.clone()));
            for child in node["children"].as_array().expect("children") {
                walk(page, child, out);
            }
        }

        let mut out = Vec::new();
        for page in inspection["pages"].as_array().expect("pages") {
            let number = page["number"].as_u64().expect("number") as usize;
            for root in page["boxes"].as_array().expect("boxes") {
                walk(number, root, &mut out);
            }
        }
        out
    }

    fn by_pointer(inspection: &Value, pointer: &str) -> Vec<Value> {
        boxes(inspection)
            .into_iter()
            .map(|(_, node)| node)
            .filter(|node| node["pointer"] == pointer)
            .collect()
    }

    fn numbers(value: &Value) -> Vec<f64> {
        value.as_array().expect("an array").iter().map(|n| n.as_f64().expect("a number")).collect()
    }

    fn fixtures() -> Vec<(String, Value)> {
        let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures");
        let mut found: Vec<(String, Value)> = std::fs::read_dir(directory)
            .expect("fixtures")
            .map(|entry| entry.expect("an entry").path())
            .filter(|path| path.to_string_lossy().ends_with(".document.json"))
            .map(|path| {
                let layout: Value =
                    serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("JSON");
                (path.display().to_string(), json!({ "version": 1, "layout": layout }))
            })
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(found.len() >= 4, "{found:?}");
        found
    }

    #[test]
    fn inspect_matches_generate_bytes() {
        let limits = Limits::default();
        // The verification key is process-wide and other tests install it: install it first so
        // it cannot change between the two renders of a verified document.
        let _ = crate::verification::install_verification_key(&[7; 32]);

        for (name, request) in fixtures() {
            let generated = generate_request(&request, &limits);
            let inspected = inspect(&request, &limits, &InspectOptions::default());

            match (generated, inspected) {
                (Ok(pdf), Ok(inspected)) => assert!(pdf == inspected.pdf, "{name}"),
                (Err(left), Err(right)) => assert_eq!(left, right, "{name}"),
                (left, right) => panic!("{name}: {:?} vs {:?}", left.err(), right.err()),
            }
        }
    }

    #[test]
    fn inspect_refuses_like_generate() {
        let two_pages = json!({ "version": 1, "layout": node("document", json!({}), vec![
            node("page", json!({}), vec![node("text", json!({}), vec![json!("one")])]),
            node("page", json!({}), vec![node("text", json!({}), vec![json!("two")])]),
        ]) });
        let one_page = Limits { maximum_pages: 1, ..Limits::default() };

        for (request, limits) in
            [(json!({ "version": 1 }), Limits::default()), (two_pages, one_page)]
        {
            let generated = generate_request(&request, &limits).expect_err("refused");
            let inspected =
                inspect(&request, &limits, &InspectOptions::default()).expect_err("refused");

            assert_eq!(generated.to_string(), inspected.to_string());
            assert_eq!(generated, inspected);
            assert!(!crate::inspect::is_on());
        }
    }

    #[test]
    fn four_margins() {
        let view = node(
            "view",
            json!({ "style": { "marginTop": 1, "marginRight": 2, "marginBottom": 3, "marginLeft": 4, "height": 10 } }),
            vec![],
        );
        let inspection = inspected(&request(vec![view]));
        let found = by_pointer(&inspection, "/children/0/children/0");

        assert_eq!(found.len(), 1);
        assert_eq!(numbers(&found[0]["margin"]), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(found[0]["kind"], "view");
    }

    #[test]
    fn box_matches_fragment() {
        let layout: Value =
            serde_json::from_str(include_str!("../../../../spec/fixtures/invoice.document.json"))
                .expect("fixture");
        let request = json!({ "version": 1, "layout": layout });
        let (report, _) = check_and_generate(&request, &Limits::default(), true).expect("checked");
        let inspection = inspected(&request);
        let all = boxes(&inspection);
        let fragments = report["fragments"].as_array().expect("fragments");
        let mut used = vec![false; all.len()];

        assert!(fragments.len() > 5);
        for fragment in fragments {
            let page = fragment["page"].as_u64().expect("page") as usize;
            let index = all
                .iter()
                .enumerate()
                .position(|(index, (on, node))| {
                    !used[index] && *on == page && node["pointer"] == fragment["pointer"]
                })
                .unwrap_or_else(|| panic!("no box for {fragment}"));
            used[index] = true;

            let node = &all[index].1;
            assert_eq!(node["kind"], fragment["kind"]);
            // Fragments are rounded to 0.1 pt, boxes to 0.01 pt.
            for key in ["x", "y", "width", "height"] {
                let (left, right) = (node[key].as_f64().unwrap(), fragment[key].as_f64().unwrap());
                assert!((left - right).abs() <= 0.06, "{key}: {node} vs {fragment}");
            }
        }
    }

    #[test]
    fn split_parts() {
        let text = node(
            "text",
            json!({ "style": { "fontSize": 100, "lineHeight": 2, "width": 150 } }),
            vec![json!("aa bb cc dd ee ff gg")],
        );
        let inspection = inspected(&request(vec![text]));
        let parts = by_pointer(&inspection, "/children/0/children/0");

        assert_eq!(inspection["pages"].as_array().unwrap().len(), 3);
        assert_eq!(parts.len(), 3);
        for (index, part) in parts.iter().enumerate() {
            assert_eq!(part["id"], parts[0]["id"]);
            assert_eq!(part["part"], json!({ "index": index, "count": 3 }));
            assert!(part["lines"].as_u64().unwrap() >= 2, "{part}");
        }
    }

    #[test]
    fn transformed_and_absolute() {
        let rotated = node(
            "view",
            json!({ "style": { "transform": "rotate(30deg)", "width": 100, "height": 50 } }),
            vec![],
        );
        let absolute = node(
            "view",
            json!({ "style": { "position": "absolute", "top": 10, "left": 20, "width": 30, "height": 30 } }),
            vec![],
        );
        let inspection = inspected(&request(vec![rotated, absolute]));
        let rotated = by_pointer(&inspection, "/children/0/children/0");
        let absolute = by_pointer(&inspection, "/children/0/children/1");

        assert_eq!((rotated.len(), absolute.len()), (1, 1));
        assert!(rotated[0]["style"]["transform"].is_string(), "{}", rotated[0]);
        assert!(rotated[0].get("part").is_none());
        assert_eq!(absolute[0]["style"]["position"], "absolute");
        assert_eq!(absolute[0]["x"].as_f64(), Some(20.0));
        assert_eq!(absolute[0]["y"].as_f64(), Some(10.0));
    }

    #[test]
    fn style_lists_non_defaults() {
        let text = node(
            "text",
            json!({ "style": { "fontSize": 14, "color": "#ff0000" } }),
            vec![json!("Red")],
        );
        let view = node("view", json!({}), vec![]);
        let inspection = inspected(&request(vec![text, view]));
        let text = &by_pointer(&inspection, "/children/0/children/0")[0];
        let view = &by_pointer(&inspection, "/children/0/children/1")[0];
        let keys: BTreeSet<&str> =
            text["style"].as_object().expect("style").keys().map(String::as_str).collect();

        assert_eq!(keys, BTreeSet::from(["color", "fontSize"]));
        assert_eq!(text["style"]["fontSize"].as_f64(), Some(14.0));
        assert_eq!(text["style"]["color"], "#ff0000");
        assert!(text["lines"].as_u64() == Some(1));
        assert_eq!(view["style"], json!({}));
        assert!(view.get("lines").is_none());
    }

    #[test]
    fn caps_and_range() {
        let many: Vec<Value> = (0..30_000)
            .map(|_| node("view", json!({ "style": { "height": 1 } }), vec![]))
            .collect();
        let limits = Limits { maximum_nodes: 40_000, maximum_pages: 1_000, ..Limits::default() };
        let inspection = inspect(&request(many), &limits, &InspectOptions::default())
            .expect("an inspection")
            .inspection;

        assert_eq!(inspection["version"], 1);
        assert_eq!(boxes(&inspection).len(), 20_000);
        assert_eq!(inspection["omittedBoxes"], 10_000);

        let pages = json!({ "version": 1, "layout": node("document", json!({}), vec![
            node("page", json!({}), vec![node("text", json!({ "style": { "fontFamily": "Courier" } }), vec![json!("one")])]),
            node("page", json!({}), vec![node("text", json!({}), vec![json!("two")])]),
        ]) });
        let options = InspectOptions { pages: Some((2, 2)), ..InspectOptions::default() };
        let inspection =
            inspect(&pages, &Limits::default(), &options).expect("an inspection").inspection;
        let numbers: Vec<&Value> =
            inspection["pages"].as_array().unwrap().iter().map(|page| &page["number"]).collect();
        let families: Vec<&Value> =
            inspection["fonts"].as_array().unwrap().iter().map(|font| &font["family"]).collect();
        let phases: Vec<&Value> = inspection["timings"]["phases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|phase| &phase["name"])
            .collect();

        assert_eq!(numbers, [&json!(2)]);
        assert_eq!(inspection["omittedBoxes"], 0);
        assert!(families.contains(&&json!("Courier")), "{families:?}");
        assert!(families.contains(&&json!("Helvetica")), "{families:?}");
        for phase in ["build", "layout", "pagination", "paint"] {
            assert!(phases.contains(&&json!(phase)), "{phases:?}");
        }
        assert!(inspection["timings"]["totalMs"].as_f64().unwrap() >= 0.0);
        assert_eq!(inspection["breaks"], json!([]));
    }

    #[test]
    fn html_sources_come_first() {
        let mut sources = serde_json::Map::new();
        sources.insert("/children/0".into(), json!({ "line": 1, "tag": "body" }));
        let options = InspectOptions {
            pages: None,
            html: Some(crate::inspect::HtmlSources { sources, phases: vec![("htmlParse", 1.5)] }),
        };
        let request = request(vec![node("text", json!({}), vec![json!("x")])]);
        let inspection =
            inspect(&request, &Limits::default(), &options).expect("an inspection").inspection;

        assert_eq!(inspection["sources"]["/children/0"]["tag"], "body");
        assert_eq!(inspection["timings"]["phases"][0], json!({ "name": "htmlParse", "ms": 1.5 }));
        assert!(inspected(&request).get("sources").is_none());
    }

    #[test]
    fn fonts_used() {
        let regular = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../../fonts/Archivo_400Regular.ttf"));
        let mut request = request(vec![
            node("text", json!({ "style": { "fontFamily": "Brand" } }), vec![json!("Brand")]),
            node("text", json!({}), vec![json!("Plain")]),
        ]);
        request["fonts"] = json!([{ "family": "Brand", "src": regular }]);
        let inspection = inspected(&request);
        let fonts = inspection["fonts"].as_array().expect("fonts");

        assert!(
            fonts.contains(
                &json!({ "family": "Brand", "weight": 400, "style": "normal", "source": "request" })
            ),
            "{fonts:?}"
        );
        assert!(
            fonts.contains(&json!({ "family": "Helvetica", "weight": 400, "style": "normal", "source": "builtIn" })),
            "{fonts:?}"
        );
        assert_eq!(fonts.len(), 2, "{fonts:?}");
    }

    #[test]
    fn checker_findings_kept_with_pdf() {
        let wide = node("view", json!({ "style": { "width": 2000, "height": 10 } }), vec![]);
        let request = request(vec![wide]);
        let inspected = inspect(&request, &Limits::default(), &InspectOptions::default())
            .expect("an inspection");
        let codes: Vec<&Value> = inspected.inspection["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|finding| &finding["code"])
            .collect();

        assert!(inspected.pdf.starts_with(b"%PDF-"));
        assert!(codes.contains(&&json!("outside_page")), "{codes:?}");
        let (report, pdf) = check_and_generate(&request, &Limits::default(), false).unwrap();
        assert!(pdf.is_none());
        assert_eq!(report["diagnostics"], inspected.inspection["diagnostics"]);
    }

    #[test]
    fn omitted_diagnostics_counts_what_the_cap_dropped() {
        let wide: Vec<Value> = (0..60)
            .map(|_| node("view", json!({ "style": { "width": 2000, "height": 5 } }), vec![]))
            .collect();
        let request = request(wide);
        let inspection = inspected(&request);
        let (report, _) = check_and_generate(&request, &Limits::default(), false).unwrap();

        assert_eq!(inspection["diagnostics"].as_array().unwrap().len(), 50);
        assert!(report["dropped"].as_u64().unwrap() >= 10, "{}", report["dropped"]);
        assert_eq!(inspection["omittedDiagnostics"], report["dropped"]);
        assert_eq!(inspected(&self::request(vec![]))["omittedDiagnostics"], 0);
    }

    #[test]
    fn style_values_as_declared() {
        let text = node(
            "text",
            json!({ "style": { "width": "50%", "lineHeight": "14pt", "fontWeight": 700 } }),
            vec![json!("Bold")],
        );
        let inspection = inspected(&request(vec![text]));
        let text = &by_pointer(&inspection, "/children/0/children/0")[0];

        assert_eq!(text["style"]["width"], "50%");
        assert_eq!(text["style"]["lineHeight"], "14pt");
        assert_eq!(text["style"]["fontWeight"], json!(700));
        assert!(
            inspection["fonts"].as_array().unwrap().iter().any(|font| font["weight"] == json!(700)),
            "{}",
            inspection["fonts"]
        );
    }

    fn invoice() -> Value {
        let layout: Value =
            serde_json::from_str(include_str!("../../../../spec/fixtures/invoice.document.json"))
                .expect("fixture");

        json!({ "version": 1, "layout": layout })
    }

    /// The report of the invoice fixture, timings removed, is the golden one the WebAssembly
    /// renderer must also return. `PRESSJET_UPDATE_GOLDEN=1` writes it again.
    #[test]
    fn golden_inspection() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../spec/fixtures/inspection/invoice.inspection.json"
        );
        let mut inspection = inspected(&invoice());

        inspection.as_object_mut().expect("a report").remove("timings");
        if std::env::var_os("PRESSJET_UPDATE_GOLDEN").is_some() {
            let text = serde_json::to_string_pretty(&inspection).expect("JSON") + "\n";
            std::fs::write(path, text).expect("the golden report");
        }
        let golden: Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("the golden report"))
                .expect("JSON");

        assert!(inspection == golden, "the inspection of the invoice differs from {path}");
    }

    /// Renders a report of every shape the schema describes. Run with
    /// `PRESSJET_INSPECTION_REPORTS` naming a directory, these and every other report the tests
    /// render are kept there, and `scripts/check-spec.py` validates them against
    /// `spec/inspection.schema.json`.
    #[test]
    fn reports_match_schema() {
        let _ = crate::verification::install_verification_key(&[7; 32]);
        // Every style the report lists; too many keys for one `json!`.
        let style: Value = serde_json::from_str(
            r##"{
                "display": "block", "boxSizing": "content-box", "flexDirection": "row",
                "flexWrap": "wrap", "alignItems": "center", "alignSelf": "flex-end",
                "justifyContent": "space-between", "flex": 1, "gap": 4, "width": "50%",
                "height": 120, "minWidth": 10, "minHeight": 10, "maxWidth": 400,
                "maxHeight": 300, "padding": 6, "margin": "auto", "position": "absolute",
                "top": 10, "left": "5%", "borderWidth": 1, "borderColor": "#336699",
                "borderStyle": "dashed", "borderRadius": 4, "backgroundColor": "#ff000080",
                "objectFit": "contain", "objectPosition": "left top", "transform": "rotate(5deg)",
                "transformOrigin": "0 0", "color": "#123456", "fontFamily": "Courier",
                "fontSize": 9, "fontWeight": "bold", "fontStyle": "italic",
                "textDecoration": "underline", "letterSpacing": 0.5, "lineHeight": "14pt",
                "textAlign": "center", "opacity": 0.5, "orphans": 3, "widows": 3
            }"##,
        )
        .expect("JSON");
        let every_style = node(
            "view",
            json!({ "style": style }),
            vec![node("text", json!({}), vec![json!("Styled")])],
        );
        let mut sources = serde_json::Map::new();
        sources.insert("/children/0/children/0".into(), json!({ "line": 3, "tag": "div" }));
        let html = crate::inspect::HtmlSources {
            sources,
            phases: vec![("htmlParse", 0.5), ("css", 0.25), ("htmlBuild", 0.125)],
        };
        let styled = inspect(
            &request(vec![every_style]),
            &Limits::default(),
            &InspectOptions { pages: None, html: Some(html) },
        )
        .expect("an inspection")
        .inspection;
        let range = InspectOptions { pages: Some((1, 1)), ..InspectOptions::default() };

        assert!(styled["sources"].is_object());
        assert!(styled["pages"][0]["boxes"][0]["style"].as_object().unwrap().len() > 30);
        // Some fixtures hold defects the render refuses; the others are kept whole and in part.
        for (_, request) in fixtures() {
            for options in [&InspectOptions::default(), &range] {
                let _ = inspect(&request, &Limits::default(), options);
            }
        }
        if let Some(directory) = std::env::var_os(super::KEEP_REPORTS) {
            let kept = std::fs::read_dir(directory).expect("the report directory").count();
            assert!(kept > 0);
        }
    }
}

/// One fixture per pagination reason. Pages are LETTER without padding: 612 by 792 points, with
/// the whole page as the content area, so `remaining` is 792 less the top of the node.
mod breaks {
    use serde_json::{Value, json};

    use super::inspect;
    use crate::inspect::InspectOptions;
    use crate::limits::Limits;

    fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
        json!({ "type": kind, "properties": properties, "children": children })
    }

    fn request(page_style: Value, children: Vec<Value>) -> Value {
        let page = node("page", json!({ "size": "LETTER", "style": page_style }), children);

        json!({ "version": 1, "layout": node("document", json!({}), vec![page]) })
    }

    fn inspected(children: Vec<Value>) -> Value {
        inspected_in(json!({}), children)
    }

    fn inspected_in(page_style: Value, children: Vec<Value>) -> Value {
        inspect(&request(page_style, children), &Limits::default(), &InspectOptions::default())
            .expect("an inspection")
            .inspection
    }

    fn filler(height: f32) -> Value {
        node("view", json!({ "style": { "height": height } }), vec![])
    }

    fn with(mut value: Value, properties: Value) -> Value {
        for (key, property) in properties.as_object().expect("an object") {
            value["properties"][key] = property.clone();
        }
        value
    }

    fn paragraph(words: usize) -> Value {
        let words: Vec<String> = (0..words).map(|index| format!("w{index}")).collect();

        node(
            "text",
            json!({ "style": { "fontSize": 10, "width": 60 } }),
            vec![json!(words.join(" "))],
        )
    }

    fn heading(keep: bool) -> Value {
        node(
            "text",
            json!({ "keepWithNext": keep, "style": { "fontSize": 10 } }),
            vec![json!("Heading")],
        )
    }

    /// A paragraph of seven 200-point lines: three fit on a page.
    fn tall_lines(style: Value) -> Value {
        let mut properties = json!({ "style": { "fontSize": 100, "lineHeight": 2, "width": 150 } });
        for (key, value) in style.as_object().expect("an object") {
            properties["style"][key] = value.clone();
        }
        node("text", properties, vec![json!("aa bb cc dd ee ff gg")])
    }

    fn breaks(inspection: &Value) -> &Vec<Value> {
        inspection["breaks"].as_array().expect("breaks")
    }

    /// The entry with this reason at this pointer, with its decision and `remaining` checked.
    fn entry<'a>(
        inspection: &'a Value,
        reason: &str,
        decision: &str,
        pointer: &str,
        remaining: f64,
    ) -> &'a Value {
        let found = breaks(inspection)
            .iter()
            .find(|entry| entry["reason"] == reason && entry["pointer"] == pointer)
            .unwrap_or_else(|| panic!("no {reason} at {pointer} in {:#}", inspection["breaks"]));

        assert_eq!(found["decision"], decision, "{found}");
        let left = found["remaining"].as_f64().expect("remaining");
        assert!((left - remaining).abs() <= 0.5, "remaining {left}, expected {remaining}: {found}");
        assert!(found["needed"].as_f64().is_some(), "{found}");
        assert!(found["page"].as_u64().is_some_and(|page| page >= 1), "{found}");
        assert!(found["id"].as_u64().is_some(), "{found}");
        found
    }

    fn pages(inspection: &Value) -> &Vec<Value> {
        inspection["pages"].as_array().expect("pages")
    }

    const AT: &str = "/children/0/children/";

    fn at(index: usize) -> String {
        format!("{AT}{index}")
    }

    #[test]
    fn forced_break() {
        let broken = with(filler(50.0), json!({ "break": true }));
        let inspection = inspected(vec![filler(100.0), broken]);
        let found = entry(&inspection, "forced_break", "moved", &at(1), 692.0);

        assert_eq!(found["page"], 1);
        assert_eq!(found["needed"].as_f64(), Some(50.0));
    }

    #[test]
    fn unsplittable() {
        let whole = with(filler(100.0), json!({ "wrap": false }));
        let inspection = inspected(vec![filler(700.0), whole]);

        entry(&inspection, "unsplittable", "moved", &at(1), 92.0);
    }

    #[test]
    fn keep_together() {
        let group = node("view", json!({ "keepTogether": true }), vec![filler(50.0), filler(50.0)]);
        let inspection = inspected(vec![filler(700.0), group]);
        let found = entry(&inspection, "keep_together", "moved", &at(1), 92.0);

        assert_eq!(found["needed"].as_f64(), Some(100.0));
    }

    #[test]
    fn keep_with_next() {
        // The heading fits at the bottom, 16 points above the end of the page; no line of the
        // paragraph does, so the heading moves on with it.
        let inspection = inspected(vec![filler(776.0), heading(true), paragraph(12)]);

        entry(&inspection, "keep_with_next", "moved", &at(1), 16.0);
        assert!(
            !breaks(&inspection).iter().any(|entry| entry["pointer"] == at(2)),
            "{:#}",
            inspection["breaks"]
        );
    }

    #[test]
    fn row_kept_whole() {
        let cell = |padding_top: f32, content: &str| {
            node(
                "view",
                json!({ "style": { "flex": 1, "paddingTop": padding_top } }),
                vec![node("text", json!({ "style": { "fontSize": 10 } }), vec![json!(content)])],
            )
        };
        let row = node(
            "view",
            json!({ "style": { "flexDirection": "row" } }),
            vec![cell(0.0, "LINE-0112"), cell(20.0, "$238.75")],
        );
        let inspection = inspected(vec![filler(767.0), row]);

        entry(&inspection, "row_kept_whole", "moved", &at(1), 25.0);
    }

    #[test]
    fn nothing_left_here() {
        // Seven points are left: no line of the paragraph fits.
        let inspection = inspected(vec![filler(785.0), paragraph(12)]);

        entry(&inspection, "nothing_left_here", "moved", &at(1), 7.0);
    }

    #[test]
    fn text_lines() {
        let inspection = inspected(vec![filler(730.0), paragraph(60)]);
        let found = entry(&inspection, "text_lines", "split", &at(1), 62.0);
        let lines: Vec<u64> = super::report_boxes(&inspection)
            .into_iter()
            .filter(|(_, node)| node["pointer"] == at(1))
            .map(|(_, node)| node["lines"].as_u64().expect("lines"))
            .collect();

        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(found["keptLines"].as_u64(), Some(lines[0]), "{found}");
        assert_eq!(found["movedLines"].as_u64(), Some(lines[1]), "{found}");
        assert_eq!(found["orphans"], 2);
        assert_eq!(found["widows"], 2);
        assert_eq!(found["page"], 1);
    }

    #[test]
    fn view_children() {
        let column = node("view", json!({}), vec![filler(50.0), filler(50.0)]);
        let inspection = inspected(vec![filler(700.0), column]);
        let found = entry(&inspection, "view_children", "split", &at(1), 92.0);

        assert_eq!(found["needed"].as_f64(), Some(100.0));
        // The cut passes through the column into its second child, 42 points below that
        // child's top.
        entry(&inspection, "view_children", "split", &format!("{}/children/1", at(1)), 42.0);
    }

    #[test]
    fn break_inside() {
        let attachment = with(filler(50.0), json!({ "break": true }));
        let inspection = inspected(vec![node("view", json!({}), vec![filler(100.0), attachment])]);

        entry(&inspection, "break_inside", "split", &at(0), 792.0);
        entry(&inspection, "forced_break", "moved", &format!("{}/children/1", at(0)), 692.0);
    }

    #[test]
    fn taller_than_page() {
        let tall = with(filler(900.0), json!({ "wrap": false }));
        let inspection = inspected(vec![tall, paragraph(3)]);
        let found = entry(&inspection, "taller_than_page", "overflowed", &at(0), 792.0);

        assert_eq!(found["needed"].as_f64(), Some(900.0));
    }

    #[test]
    fn no_room_to_move() {
        // The block's only child may not split and does not fit under the block's padding;
        // nothing else flows on the page, so the block stays and overflows.
        let block = node(
            "view",
            json!({ "style": { "paddingTop": 40 } }),
            vec![with(filler(760.0), json!({ "wrap": false }))],
        );
        let inspection = inspected(vec![block]);

        assert_eq!(pages(&inspection).len(), 1);
        entry(&inspection, "no_room_to_move", "overflowed", &at(0), 792.0);
    }

    #[test]
    fn keep_with_next_chain_too_tall() {
        let chain: Vec<Value> = (0..80).map(|_| heading(true)).chain([paragraph(4)]).collect();
        let inspection = inspected(chain);

        entry(&inspection, "keep_with_next_chain_too_tall", "relaxed", &at(0), 792.0);
    }

    #[test]
    fn orphans_widows() {
        // Three lines fit; four must stay before a cut. Nothing else is on the page, so the rule
        // is relaxed and the three lines stay.
        let inspection = inspected(vec![tall_lines(json!({ "orphans": 4 }))]);
        let relaxed = entry(&inspection, "orphans_widows", "relaxed", &at(0), 792.0);
        let split = entry(&inspection, "text_lines", "split", &at(0), 792.0);

        assert_eq!(relaxed["page"], 1);
        assert_eq!(split["keptLines"], 3);
        assert_eq!(split["orphans"], 4);
    }

    #[test]
    fn no_below_cut_noise() {
        let row = |index: usize| {
            node(
                "view",
                json!({ "style": { "flexDirection": "row", "paddingVertical": 4 } }),
                vec![
                    node(
                        "text",
                        json!({ "style": { "flex": 3, "fontSize": 9 } }),
                        vec![json!(format!("Item {index}"))],
                    ),
                    node(
                        "text",
                        json!({ "style": { "flex": 1, "fontSize": 9 } }),
                        vec![json!(format!("${index}.00"))],
                    ),
                ],
            )
        };
        let table = node("view", json!({}), (0..200).map(row).collect());
        let inspection = inspected_in(json!({ "padding": 32 }), vec![table]);
        let count = pages(&inspection).len();

        assert!(count > 2, "{count} pages");
        for page in 1..=count {
            let on_page = breaks(&inspection).iter().filter(|entry| entry["page"] == page).count();

            assert!(on_page < 5, "page {page}: {on_page} entries in {:#}", inspection["breaks"]);
        }
        assert!(!breaks(&inspection).is_empty());
        assert_eq!(inspection["omittedBreaks"], 0);
    }

    #[test]
    fn repeated_headers() {
        let header = node("view", json!({ "fixed": true, "style": { "height": 20 } }), vec![]);
        let footer = node(
            "text",
            json!({ "fixed": true, "style": { "position": "absolute", "bottom": 10, "left": 30, "fontSize": 8 } }),
            vec![json!("Footer")],
        );
        let body: Vec<Value> = (0..5).map(|_| filler(300.0)).collect();
        let children: Vec<Value> = [header].into_iter().chain(body).chain([footer]).collect();
        let inspection = inspected(children);
        let fixed = [at(0), at(6)];

        assert!(pages(&inspection).len() >= 2);
        for page in pages(&inspection) {
            let repeated = page["repeated"].as_array().expect("repeated");

            for pointer in &fixed {
                assert!(repeated.contains(&json!(pointer)), "{pointer} not in {page:#}");
            }
            assert_eq!(repeated.len(), 2, "{repeated:?}");
        }
        for entry in breaks(&inspection) {
            assert!(!fixed.contains(&entry["pointer"].as_str().unwrap().to_owned()), "{entry}");
        }
    }

    #[test]
    fn forced_break_first_child() {
        // Pagination as it stands moves a first child with `break: true` on and leaves the first
        // page empty; the report explains that page with the break instead of hiding it.
        let first = with(paragraph(3), json!({ "break": true }));
        let second = with(paragraph(3), json!({ "break": true }));
        let inspection = inspected(vec![first, second]);
        let forced: Vec<&Value> =
            breaks(&inspection).iter().filter(|entry| entry["reason"] == "forced_break").collect();
        let mut seen: Vec<(Value, Value, Value)> = breaks(&inspection)
            .iter()
            .map(|entry| (entry["page"].clone(), entry["pointer"].clone(), entry["reason"].clone()))
            .collect();

        seen.sort_by_key(|key| format!("{key:?}"));
        seen.dedup();
        assert_eq!(seen.len(), breaks(&inspection).len(), "{:#}", inspection["breaks"]);
        // Each page but the last ends at a forced break, once.
        assert_eq!(forced.len(), pages(&inspection).len() - 1, "{forced:?}");
        assert_eq!(forced.iter().filter(|entry| entry["pointer"] == at(1)).count(), 1);
        assert_eq!(forced.last().expect("a forced break")["pointer"], at(1));

        // A page with only fixed nodes ends and lists them.
        let header = node("view", json!({ "fixed": true, "style": { "height": 20 } }), vec![]);
        let inspection = inspected(vec![header]);

        assert_eq!(pages(&inspection).len(), 1);
        assert_eq!(pages(&inspection)[0]["repeated"], json!([at(0)]));
        assert_eq!(inspection["breaks"], json!([]));
    }

    #[test]
    fn page_remaining() {
        // A 400-point content area: 792 less 196 points of padding above and below.
        let padded = json!({ "paddingTop": 196, "paddingBottom": 196 });
        let inspection = inspected_in(padded.clone(), vec![filler(100.0)]);
        let left = pages(&inspection)[0]["remaining"].as_f64().expect("remaining");

        assert!((left - 300.0).abs() <= 0.5, "{left}");

        let group = node("view", json!({ "keepTogether": true }), vec![filler(50.0), filler(50.0)]);
        let inspection = inspected_in(padded, vec![filler(350.0), group]);
        let moved = entry(&inspection, "keep_together", "moved", &at(1), 50.0);
        let left = pages(&inspection)[0]["remaining"].as_f64().expect("remaining");

        assert!((left - moved["remaining"].as_f64().unwrap()).abs() <= 0.5, "{left} vs {moved}");
    }

    #[test]
    fn split_three_pages_entries() {
        let inspection = inspected(vec![tall_lines(json!({}))]);

        assert_eq!(pages(&inspection).len(), 3);
        for page in 1..=2 {
            let on_page: Vec<&Value> =
                breaks(&inspection).iter().filter(|entry| entry["page"] == page).collect();

            assert_eq!(on_page.len(), 1, "page {page}: {on_page:?}");
            assert_eq!(on_page[0]["decision"], "split");
            assert_eq!(on_page[0]["reason"], "text_lines");
            assert_eq!(on_page[0]["pointer"], at(0));
        }
        assert!(!breaks(&inspection).iter().any(|entry| entry["page"] == 3));
    }

    #[test]
    fn absolute_child_does_not_hide_the_cut() {
        // A side bar out of the flow, written first and as tall as its column, crosses the cut;
        // the decision to report is the paragraph's, 92 points above the cut.
        let bar = node(
            "view",
            json!({ "style": { "position": "absolute", "top": 0, "bottom": 0, "left": 0, "width": 4 } }),
            vec![],
        );
        let column = node("view", json!({}), vec![bar, filler(700.0), paragraph(60)]);
        let inspection = inspected(vec![column]);
        let inside = |index: usize| format!("{}/children/{index}", at(0));

        entry(&inspection, "text_lines", "split", &inside(2), 92.0);
        assert!(
            !breaks(&inspection).iter().any(|entry| entry["pointer"] == inside(0)),
            "{:#}",
            inspection["breaks"]
        );
    }

    #[test]
    fn breaks_follow_the_page_range() {
        let tall = tall_lines(json!({}));
        let options = InspectOptions { pages: Some((2, 2)), ..InspectOptions::default() };
        let inspection = inspect(&request(json!({}), vec![tall]), &Limits::default(), &options)
            .expect("an inspection")
            .inspection;

        assert_eq!(breaks(&inspection).len(), 1, "{:#}", inspection["breaks"]);
        assert_eq!(breaks(&inspection)[0]["page"], 2);
    }
}

/// Every box of every page of a report, depth first, with its page number.
fn report_boxes(inspection: &serde_json::Value) -> Vec<(usize, serde_json::Value)> {
    fn walk(page: usize, node: &serde_json::Value, out: &mut Vec<(usize, serde_json::Value)>) {
        out.push((page, node.clone()));
        for child in node["children"].as_array().expect("children") {
            walk(page, child, out);
        }
    }

    let mut out = Vec::new();
    for page in inspection["pages"].as_array().expect("pages") {
        let number = page["number"].as_u64().expect("number") as usize;
        for root in page["boxes"].as_array().expect("boxes") {
            walk(number, root, &mut out);
        }
    }
    out
}
