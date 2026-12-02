use pressjet::{
    Accessibility, Error, Html, Identity, RedactionError, Renderer, Signature, Signer, StampError,
    StampRequest,
};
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
fn a_stamped_pdf_can_then_be_signed() {
    let renderer = Renderer::default();
    let html = r#"<!doctype html><html lang="en"><title>Memo</title><h1>Memo</h1></html>"#;
    let pdf = renderer.render_html(Html { html, ..Html::default() }).unwrap().pdf;
    let request = StampRequest { watermark: Some("VOIDED"), ..Default::default() };
    let stamped = renderer.stamp(&pdf, &request).unwrap();
    let archive =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/test-signer.p12"))
            .unwrap();
    let signer = Signer {
        identity: Identity::from_pkcs12(&archive, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    };
    let signed = renderer
        .sign(
            &stamped,
            Signature {
                name: "Author",
                reason: "Approval",
                signing_time: "2026-01-02T03:04:05Z",
                certify: false,
            },
            &signer,
        )
        .unwrap();
    assert!(signed.starts_with(b"%PDF-"));
}

#[test]
fn stamps_a_rendered_pdf_and_refuses_a_signed_one() {
    let renderer = Renderer::default();
    let html = r#"<!doctype html><html lang="en"><title>Memo</title><h1>Memo</h1></html>"#;
    let pdf = renderer.render_html(Html { html, ..Html::default() }).unwrap().pdf;
    let request = StampRequest { watermark: Some("VOIDED"), ..Default::default() };
    let stamped = renderer.stamp(&pdf, &request).unwrap();
    assert!(stamped.starts_with(b"%PDF-"));

    let archive =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/test-signer.p12"))
            .unwrap();
    let signer = Signer {
        identity: Identity::from_pkcs12(&archive, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    };
    let signed = renderer
        .sign(
            &pdf,
            Signature {
                name: "Author",
                reason: "Approval",
                signing_time: "2026-01-02T03:04:05Z",
                certify: false,
            },
            &signer,
        )
        .unwrap();
    assert!(matches!(renderer.stamp(&signed, &request), Err(Error::Stamp(StampError::SignedPdf))));
}
