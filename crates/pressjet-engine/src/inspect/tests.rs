use std::time::Duration;

use super::*;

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

    use crate::inspect::InspectOptions;
    use crate::limits::Limits;
    use crate::{check_and_generate, generate_request, inspect};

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
            fonts.contains(&json!({ "family": "Brand", "weight": 400.0, "style": "normal", "source": "request" })),
            "{fonts:?}"
        );
        assert!(
            fonts.contains(&json!({ "family": "Helvetica", "weight": 400.0, "style": "normal", "source": "builtIn" })),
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
}
