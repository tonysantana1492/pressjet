//! Times document generation in one process, without a server, to catch layout or pagination
//! changes that slow rendering down.
//!
//! ```text
//! cargo run --release -p pressjet-engine --example speed -- [--runs 15] [--only name] [--json]
//!     [--inspect [--save dir]] [--html file.html ...] [request.json ...]
//! ```
//!
//! Without files it times the built-in cases: native invoices (30 to 6 600 rows, a header repeated
//! on each page), reports of headings and justified paragraphs, a float after every paragraph and
//! its float-free twin (the same boxes in the flow), HTML invoices compiled through
//! `pressjet_html` (1 to 8 000 rows, compile and render together) and an invoice with a PNG logo.
//! Each line printed is `name pages median_ms min_ms ms_per_page`; with `--json` it is one object
//! `{name, pages, median_ms, min_ms, cpu_ms, peak_kib, peak_anon_kib}`. `cpu_ms` is the mean
//! on-CPU time of the timed thread per run (the kernel counts it in coarse steps, so it is
//! averaged, not a median) and `peak_kib` is the process's `VmHWM` read after the timed runs and
//! before the one page count, so it covers the case input, compile, render and warm-up runs.
//! `peak_anon_kib` is that `VmHWM` minus `RssFile` and `RssShmem`: the memory the program
//! allocated, without the pages of the mapped binary, which move whenever it is relinked. Both are
//! per case only when `--only` selects one case (the process high-water mark accumulates).
//! `--runs 0` does the setup and two warm-up renders but times nothing: the difference in retired
//! instructions between `--runs N` and `--runs 0` is the cost of N renders (see bench/perf).
//! `--inspect` times `pressjet_engine::inspect` instead of generating, and each line also reports
//! the inspection JSON size and the PDF size in bytes (`inspection_bytes`, `pdf_bytes` with
//! `--json`, two more columns otherwise). HTML cases are then compiled with their source map, which
//! the report includes. `--save dir` writes the last report and PDF of each case there, as
//! `name.inspection.json` and `name.pdf`.
//! Built with `--features dhat-heap`, dhat is the global allocator and the run writes
//! `dhat-heap.json` (heap bytes at peak by call site) in the working directory.

use std::time::Instant;

use base64::Engine as _;
use serde_json::Map;

use pressjet_engine::{HtmlSources, InspectOptions, Limits, Operation, inspect, run};
use serde_json::{Value, json};

#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOCATOR: dhat::Alloc = dhat::Alloc;

const LIMITS: Limits = Limits {
    maximum_pages: 2_000,
    maximum_pixels: 24_000_000,
    maximum_nodes: 1_000_000,
    maximum_response_bytes: 1 << 30,
};

fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
    json!({ "type": kind, "properties": properties, "children": children })
}

fn text(style: Value, content: &str) -> Value {
    node("text", json!({ "style": style }), vec![json!(content)])
}

fn page(children: Vec<Value>) -> Value {
    let footer = node(
        "text",
        json!({ "fixed": true, "pageNumberText": "Page {pageNumber} of {totalPages}",
                "style": { "position": "absolute", "bottom": 24, "left": 48, "right": 48,
                           "textAlign": "right", "fontSize": 8 } }),
        vec![],
    );
    let mut all = vec![footer];
    all.extend(children);
    let page = node(
        "page",
        json!({ "size": "A4", "style": { "fontFamily": "Archivo", "fontSize": 10, "lineHeight": 1.4,
                                         "padding": 48, "paddingBottom": 60 } }),
        all,
    );

    json!({ "version": 1, "layout": node("document", json!({ "title": "Speed" }), vec![page]) })
}

fn invoice(rows: usize) -> Value {
    let cell = |value: String, width: Option<f32>| {
        let size = width.map_or(json!({ "flex": 1 }), |width| json!({ "width": width }));
        text(size, &value)
    };
    let row = |values: [String; 3], fixed: bool| {
        node(
            "view",
            json!({ "fixed": fixed, "wrap": false,
                    "style": { "flexDirection": "row", "gap": 8, "paddingVertical": 4,
                               "borderBottomWidth": 0.5, "borderBottomColor": "#dddddd" } }),
            vec![
                cell(values[0].clone(), None),
                cell(values[1].clone(), Some(40.0)),
                cell(values[2].clone(), Some(70.0)),
            ],
        )
    };
    let mut table = vec![row(["Item".into(), "Qty".into(), "Price".into()], true)];
    table.extend((0..rows).map(|index| {
        row(
            [
                format!("Freight charge {index}, pallet and handling"),
                "2".into(),
                format!("{index}.50"),
            ],
            false,
        )
    }));

    page(vec![node("view", json!({}), table)])
}

fn report(sections: usize) -> Value {
    let paragraph = "The carrier shall deliver the goods in the condition received, and any claim for \
        loss or damage must be made in writing within nine months of delivery, with the bill of lading \
        and the invoice attached. Charges not paid within thirty days carry interest at the rate stated.";
    let body = (0..sections)
        .flat_map(|index| {
            [
                text(
                    json!({ "fontSize": 12, "fontWeight": "bold", "marginTop": 10 }),
                    &format!("{index}. Terms"),
                ),
                text(
                    json!({ "textAlign": "justify", "marginBottom": 6 }),
                    &format!("{paragraph} {paragraph}"),
                ),
                text(json!({ "textAlign": "justify", "marginBottom": 6 }), paragraph),
            ]
        })
        .collect();

    page(body)
}

/// Paragraphs of one to three sentences in a block column, each followed by a float 60 points
/// tall that the next paragraphs wrap; with `floating` false, the same boxes in the flow.
fn floats(paragraphs: usize, floating: bool) -> Value {
    let sentence = "The carrier shall deliver the goods in the condition received, and any claim for \
        loss or damage must be made in writing within nine months of delivery.";
    let body = (0..paragraphs)
        .flat_map(|index| {
            let side = if index % 2 == 0 { "right" } else { "left" };
            let float = if floating { json!(side) } else { json!("none") };
            [
                text(
                    json!({ "textAlign": "justify", "marginBottom": 6 }),
                    &vec![sentence; 1 + index % 3].join(" "),
                ),
                node(
                    "view",
                    json!({ "style": { "float": float, "width": 120, "height": 60, "margin": 4,
                                       "backgroundColor": "#eeeeee" } }),
                    vec![],
                ),
            ]
        })
        .collect();

    page(vec![node("view", json!({ "style": { "display": "block" } }), body)])
}

/// `count` floats of staggered heights side by side in a block column, then 300 short texts
/// beside them: each text's bands come from many floats at once, as in a page of untrusted input
/// holding many floats.
fn many_floats(count: usize) -> Value {
    let floats = (0..count).map(|index| {
        let height = 20.0 + (index % 97) as f64 * 0.5 + index as f64 * 650.0 / count as f64;
        node(
            "view",
            json!({ "style": { "float": "left", "width": 0.05, "height": height } }),
            vec![],
        )
    });
    let texts = (0..300).map(|_| text(json!({ "fontSize": 10 }), "Short words beside the floats."));

    page(vec![node(
        "view",
        json!({ "style": { "display": "block" } }),
        floats.chain(texts).collect(),
    )])
}

fn pages(pdf: &[u8]) -> usize {
    pdf.windows(10).filter(|window| window == b"/Type /Page" || window == b"/Type/Page\n").count()
}

fn html_invoice(rows: usize, logo: Option<&str>) -> String {
    let logo = logo.map_or_else(String::new, |data| {
        format!("<img src='data:image/png;base64,{data}' width='200' height='80' alt='Logo'>")
    });
    let body: String = (0..rows)
        .map(|index| {
            format!(
                "<tr><td>Freight charge {index}, pallet and handling</td><td>2</td><td>{index}.50</td></tr>"
            )
        })
        .collect();

    format!(
        "<meta charset='utf-8'><style>@page {{ size: A4; margin: 36pt }}
         body {{ font-family: Archivo; font-size: 10pt }}
         table {{ width: 100%; border-collapse: collapse }}
         td, th {{ padding: 4pt; text-align: left; border-bottom: 0.5pt solid #dddddd }}
         tr {{ break-inside: avoid }}</style>{logo}
         <table><thead><tr><th>Item</th><th>Qty</th><th>Price</th></tr></thead>
         <tbody>{body}</tbody></table>"
    )
}

fn logo_png() -> String {
    let image = image::RgbaImage::from_fn(200, 80, |x, y| {
        image::Rgba([(x * 255 / 199) as u8, (y * 255 / 79) as u8, ((x + y) % 256) as u8, 255])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());

    image.write_to(&mut bytes, image::ImageFormat::Png).expect("a PNG");
    base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
}

/// What a case renders: a native request body, or HTML compiled on every run.
enum Input {
    Native(Vec<u8>),
    Html(String),
}

/// The result of one render: the PDF and, with `--inspect`, the inspection JSON.
struct Rendered {
    pdf: Vec<u8>,
    inspection: Option<String>,
}

impl Input {
    fn render(&self, inspecting: bool) -> Rendered {
        if inspecting {
            let (body, html) = self.inspected_body();
            let request: Value = serde_json::from_slice(&body).expect("a JSON request");
            let options = InspectOptions { pages: None, html };
            let inspected = inspect(&request, &LIMITS, &options).expect("an inspection");

            return Rendered { pdf: inspected.pdf, inspection: Some(inspected.inspection) };
        }

        Rendered {
            pdf: run(Operation::Generate, &self.body(), &LIMITS, None).expect("a PDF"),
            inspection: None,
        }
    }

    /// The request body as [`Input::body`] makes it, and for HTML what an inspection adds: the
    /// source map, the compiler's phases and its diagnostics.
    fn inspected_body(&self) -> (std::borrow::Cow<'_, [u8]>, Option<HtmlSources>) {
        let Self::Html(html) = self else {
            return (self.body(), None);
        };
        let mut request = Map::new();
        request.insert("version".into(), json!(1));
        request.insert("html".into(), json!(html));
        let (compiled, map) = pressjet_html::compile_with_sources(
            &request,
            &pressjet_engine::font_families(),
            &std::collections::HashMap::new(),
            None,
        )
        .unwrap_or_else(|_| panic!("the HTML compiles"));
        let sources =
            HtmlSources::from_compiler(map.nodes, map.phases, compiled.diagnostics.to_json());

        (compiled.body.to_string().into_bytes().into(), Some(sources))
    }

    /// The request body: the native input as is, HTML compiled.
    fn body(&self) -> std::borrow::Cow<'_, [u8]> {
        match self {
            Self::Native(body) => body.into(),
            Self::Html(html) => {
                let mut request = Map::new();
                request.insert("version".into(), json!(1));
                request.insert("html".into(), json!(html));
                let compiled = pressjet_html::compile(&request, &pressjet_engine::font_families())
                    .unwrap_or_else(|_| panic!("the HTML compiles"));

                compiled.body.to_string().into_bytes().into()
            }
        }
    }
}

/// On-CPU nanoseconds of the calling thread (`/proc/thread-self/schedstat`), or 0 when absent.
fn thread_cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// Memory of this process from `/proc/self/status`, in KiB.
struct Memory {
    /// Peak resident set (`VmHWM`), file-backed pages included.
    peak: u64,
    /// `VmHWM` minus the file-backed (`RssFile`) and shared-memory (`RssShmem`) pages resident now:
    /// what the program allocated. Relinking moves `peak`, not this.
    peak_anon: u64,
}

/// Reads `VmHWM`, `RssFile` and `RssShmem`; every field is 0 when `/proc/self/status` lacks them.
fn memory() -> Memory {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |key: &str| -> u64 {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
            .unwrap_or(0)
    };
    let peak = field("VmHWM");
    Memory { peak, peak_anon: peak.saturating_sub(field("RssFile") + field("RssShmem")) }
}

fn time(
    name: &str,
    input: &Input,
    runs: usize,
    json_output: bool,
    inspecting: bool,
    save: Option<&str>,
) {
    let mut samples = Vec::with_capacity(runs);
    let mut cpu = Vec::with_capacity(runs);
    let mut last = Rendered { pdf: Vec::new(), inspection: None };

    // A fixed warm-up (not time-based) keeps the instruction count of a run exactly
    // `runs` renders above that of `--runs 0`, which does everything but the timed renders.
    for _ in 0..2 {
        last = input.render(inspecting);
    }

    for _ in 0..runs {
        let cpu_start = thread_cpu_ns();
        let start = Instant::now();
        last = input.render(inspecting);
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
        cpu.push((thread_cpu_ns() - cpu_start) as f64 / 1e6);
    }

    // Read before the page count below: counting loads the PDF and must not enter the peak.
    let Memory { peak, peak_anon } = memory();
    let Rendered { pdf: last, inspection } = last;
    let inspection_bytes = inspection.as_ref().map(String::len);

    if let (Some(directory), Some(inspection)) = (save, &inspection) {
        let directory = std::path::Path::new(directory);

        std::fs::create_dir_all(directory).expect("the --save directory");
        std::fs::write(directory.join(format!("{name}.inspection.json")), inspection)
            .expect("the report");
        std::fs::write(directory.join(format!("{name}.pdf")), &last).expect("the PDF");
    }
    let count =
        lopdf::Document::load_mem(&last).map_or_else(|_| pages(&last), |doc| doc.get_pages().len());
    let median_of = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values.first().map_or((0.0, 0.0), |&min| (values[values.len() / 2], min))
    };
    let (median, min) = median_of(samples);
    let cpu_mean = cpu.iter().sum::<f64>() / cpu.len().max(1) as f64;

    if json_output {
        let mut line = json!({ "name": name, "pages": count, "median_ms": median, "min_ms": min,
                               "cpu_ms": cpu_mean, "peak_kib": peak, "peak_anon_kib": peak_anon });

        if let Some(bytes) = inspection_bytes {
            line["inspection_bytes"] = json!(bytes);
            line["pdf_bytes"] = json!(last.len());
        }
        println!("{line}");
    } else {
        let sizes =
            inspection_bytes.map_or_else(String::new, |bytes| format!(" {bytes} {}", last.len()));

        println!("{name} {count} {median:.2} {min:.2} {:.3}{sizes}", median / count.max(1) as f64);
    }
}

/// A case's name and the function that builds its input. Inputs are built only for the cases that
/// run, so `--only` does not put the other cases' documents in the peak memory.
type Case = (String, Box<dyn Fn() -> Input>);

fn builtin() -> Vec<Case> {
    let native = |value: Value| Input::Native(serde_json::to_vec(&value).expect("JSON"));
    let mut cases: Vec<Case> = Vec::new();

    for rows in [30, 330, 1_650, 6_600] {
        cases.push((format!("invoice-{rows}"), Box::new(move || native(invoice(rows)))));
    }
    for sections in [12, 240] {
        cases.push((format!("report-{sections}"), Box::new(move || native(report(sections)))));
    }
    // A float after every paragraph, over about twenty pages, and the same boxes in the flow.
    cases.push(("floats-200".into(), Box::new(move || native(floats(200, true)))));
    cases.push(("float-free-200".into(), Box::new(move || native(floats(200, false)))));
    // A thousand floats of staggered heights beside the same texts.
    cases.push(("many-floats-1000".into(), Box::new(move || native(many_floats(1000)))));
    for rows in [1, 100, 500, 8_000] {
        cases.push((
            format!("html-invoice-{rows}"),
            Box::new(move || Input::Html(html_invoice(rows, None))),
        ));
    }
    cases.push((
        "invoice-logo-png".into(),
        Box::new(|| Input::Html(html_invoice(30, Some(&logo_png())))),
    ));

    cases
}

fn main() {
    #[cfg(feature = "dhat-heap")]
    // Deep enough to reach the engine function behind each allocation.
    let _profiler = dhat::Profiler::builder().trim_backtraces(Some(64)).build();
    let mut arguments = std::env::args().skip(1).peekable();
    let mut runs = 15;
    let mut only = None;
    let mut json_output = false;
    let mut inspecting = false;
    let mut save = None;
    let mut files = Vec::new();
    let mut html_files = Vec::new();

    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--runs" => {
                runs =
                    arguments.next().and_then(|value| value.parse().ok()).expect("--runs <count>");
            }
            "--only" => only = Some(arguments.next().expect("--only <name>")),
            "--json" => json_output = true,
            "--inspect" => inspecting = true,
            "--save" => save = Some(arguments.next().expect("--save <dir>")),
            "--html" => html_files.push(arguments.next().expect("--html <file>")),
            _ => files.push(argument),
        }
    }

    let named = |file: &str| {
        std::path::Path::new(file)
            .file_name()
            .map_or(file.to_owned(), |n| n.to_string_lossy().into())
    };
    let mut cases: Vec<Case> =
        if files.is_empty() && html_files.is_empty() { builtin() } else { Vec::new() };

    for file in html_files {
        cases.push((
            named(&file),
            Box::new(move || {
                Input::Html(std::fs::read_to_string(&file).expect("a readable HTML file"))
            }),
        ));
    }
    for file in files {
        cases.push((
            named(&file),
            Box::new(move || Input::Native(std::fs::read(&file).expect("a readable request"))),
        ));
    }
    if let Some(only) = &only {
        cases.retain(|(name, _)| name == only);
        assert!(!cases.is_empty(), "no case named {only}");
    }

    for (name, build) in &cases {
        time(name, &build(), runs, json_output, inspecting, save.as_deref());
    }
}
