use pressjet::{Accessibility, Error, Html, RedactionError, Renderer};
use serde_json::json;

#[test]
fn renders_edits_merges_and_redacts_in_memory() {
    let renderer = Renderer::default();
    let html = r#"<!doctype html><html lang="en"><title>Intake</title>
        <h1>Intake</h1><label for="name">Full name</label>
        <input name="applicant" id="name" value="Ada Lovelace" required></html>"#;
    let standard = renderer.render_html(Html { html, ..Html::default() }).unwrap().pdf;
    let tagged = renderer
        .render_html(Html { html, accessibility: Accessibility::PdfUa2, ..Html::default() })
        .unwrap()
        .pdf;
    assert!(tagged.starts_with(b"%PDF-2.0"));
    let filled = renderer
        .fill_form(
            &tagged,
            &json!({
                "version": 1, "values": {"applicant": "Grace Hopper"}
            }),
        )
        .unwrap();
    assert_eq!(renderer.form_values(&filled).unwrap()["values"]["applicant"], "Grace Hopper");
    let flat = renderer.flatten_form(&standard).unwrap();
    let merged = renderer.merge(&[&flat, &flat]).unwrap();
    let plan = renderer
        .plan_redaction(
            &merged,
            &json!({
                "version": 1, "selectors":[{"type":"page", "page": 1}]
            }),
        )
        .unwrap();
    assert!(renderer.preview_redaction(&merged, &plan).unwrap().starts_with(b"%PDF-"));
    assert!(renderer.apply_redaction(&merged, &plan).unwrap().starts_with(b"%PDF-"));
    assert!(matches!(
        renderer.apply_redaction(&flat, &plan),
        Err(Error::Redaction(RedactionError::SourceChanged))
    ));
}

#[test]
fn raw_fonts_and_images_are_isolated_by_renderer() {
    // The test face is a shipped engine asset and is kept out of the SDK package.
    let face = include_bytes!("../../pressjet-engine/fonts/LiberationSans-Regular.ttf");
    let mut first = Renderer::default();
    first.add_font(face.to_vec(), Some("SdkFixture"), None, None).unwrap();
    let image = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 80, 8, 0, 0, 0,
        148, 0, 113, 102, 149, 160, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let bad =
        Html { html: "<h1 style='font-family:SdkFixture'>Credits €</h1>", ..Html::default() };
    let second = Renderer::default();
    std::thread::scope(|threads| {
        let with_font =
            threads.spawn(|| first.render_html(Html { html: bad.html, ..Html::default() }));
        let without_font =
            threads.spawn(|| second.render_html(Html { html: bad.html, ..Html::default() }));
        assert!(with_font.join().unwrap().is_ok());
        assert!(matches!(without_font.join().unwrap(), Err(Error::Html(_))));
    });

    first.add_image("logo.png", image.to_vec()).unwrap();
    let request = "<h1>Logo</h1><img src='logo.png' alt='Blue logo'>";
    assert!(first.render_html(Html { html: request, ..Html::default() }).is_ok());
    assert!(matches!(
        second.render_html(Html { html: request, ..Html::default() }),
        Err(Error::Html(_))
    ));
    assert!(matches!(first.add_image("logo.png", image.to_vec()), Err(Error::DuplicateResource)));
}

#[test]
fn the_input_budget_is_shared_across_parts() {
    let renderer = Renderer::default().with_maximum_input_bytes(10);
    let html = Html { html: "<p/>", stylesheets: &["p {color: red}"], ..Html::default() };
    assert!(matches!(renderer.render_html(html), Err(Error::InputBudgetExceeded)));
    assert!(matches!(renderer.merge(&[b"abcdef", b"123456"]), Err(Error::InputBudgetExceeded)));
}

#[test]
fn html_with_more_elements_than_the_node_limit_allows_is_refused_in_process() {
    let limits = pressjet::Limits { maximum_nodes: 1_000, ..pressjet::Limits::default() };
    let renderer = Renderer::new(limits);
    let html = "<p>x".repeat(12_000);
    let Err(Error::Html(diagnostics)) =
        renderer.render_html(Html { html: &html, ..Html::default() })
    else {
        panic!("HTML past the node limit must be refused");
    };

    assert_eq!(diagnostics[0].code, "html_too_large");
    assert!(renderer.render_html(Html { html: "<p>Still working</p>", ..Html::default() }).is_ok());
}

#[test]
fn html_nested_beyond_the_limit_is_refused_in_process() {
    let renderer = Renderer::default();
    let html = format!("<!doctype html>{}x", "<div>".repeat(100_000));
    let Err(Error::Html(diagnostics)) =
        renderer.render_html(Html { html: &html, ..Html::default() })
    else {
        panic!("deeply nested HTML must be refused");
    };

    assert_eq!(diagnostics[0].code, "html_too_deep");
    assert!(renderer.render_html(Html { html: "<p>Still working</p>", ..Html::default() }).is_ok());
}

#[test]
fn html_nested_512_levels_renders_on_a_small_thread_stack() {
    // The HTML compiler grows its own stack, so a caller's small thread is enough for the
    // deepest document it accepts. Plain wrappers leave a shallow layout for the renderer.
    let renderer = Renderer::default();
    let html = format!("<!doctype html>{}x{}", "<div>".repeat(510), "</div>".repeat(510));
    let rendered = std::thread::scope(|threads| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn_scoped(threads, || {
                renderer
                    .render_html(Html { html: &html, ..Html::default() })
                    .map(|output| output.pdf)
            })
            .expect("a thread")
            .join()
            .expect("the renderer survives nested markup")
    });

    assert!(rendered.expect("renders").starts_with(b"%PDF"));
}
