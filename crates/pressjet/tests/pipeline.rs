use pressjet::{
    Accessibility, Error, Html, Identity, Operation, RedactionError, Renderer, Signature, Signer,
    signing::Envelope,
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

#[test]
fn an_overlaid_pdf_can_be_signed_and_then_refuses_more_overlays() {
    let renderer = Renderer::default();
    let html = r#"<!doctype html><html lang="en"><title>Memo</title><h1>Memo</h1></html>"#;
    let pdf = renderer.render_html(Html { html, ..Html::default() }).unwrap().pdf;
    let marks = json!([{
        "pages": "all", "width": 300, "height": 80,
        "content": { "type": "text", "properties": {}, "children": ["VOIDED"] }
    }]);
    let overlaid = renderer.overlay(&pdf, &marks).unwrap();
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
            &overlaid,
            Signature {
                name: "Author",
                reason: "Approval",
                signing_time: "2026-01-02T03:04:05Z",
                certify: true,
            },
            &signer,
        )
        .unwrap();
    assert!(signed.starts_with(b"%PDF-"));
    assert!(matches!(
        renderer.overlay(&signed, &marks),
        Err(Error::Engine { operation: Operation::Overlay, error })
            if error.message == "Overlays require unsigned PDFs"
    ));
}

#[test]
fn text_of_a_pdf_is_read_and_changed() {
    let renderer = Renderer::default();
    let html = r#"<!doctype html><html lang="en"><title>Memo</title><p>Draft 12</p></html>"#;
    let pdf = renderer.render_html(Html { html, ..Html::default() }).unwrap().pdf;
    let text = |pdf: &[u8]| {
        renderer.read_text(pdf, &[1]).unwrap()["pages"][0]["blocks"][0]["text"].clone()
    };
    let edits = json!([{ "page": 1, "find": "12", "replace": "34" }]);
    assert_eq!(text(&pdf), "Draft 12");
    assert!(matches!(
        renderer.edit_text(&pdf, &edits, false),
        Err(Error::Engine { operation: Operation::Text, .. })
    ));
    assert_eq!(text(&renderer.edit_text(&pdf, &edits, true).unwrap()), "Draft 34");
}

#[test]
fn a_whole_agreement_runs_in_process() {
    use pressjet::signing::{
        self, Action, ClientFacts, DecisionImages, DecisionInput, EffectKind, FieldInput, Instant,
        KeyRing, SigningMark, Status,
    };

    let renderer = Renderer::default();
    let archive =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/test-signer.p12"))
            .unwrap();
    let signer = Signer {
        identity: Identity::from_pkcs12(&archive, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    };
    let keys = KeyRing::from_json(
        &std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../spec/fixtures/envelope/keys.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let pdf =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/stamp/chrome.pdf"))
            .unwrap();
    // The caller owns the clock and the randomness.
    let at = |minute: i64| Instant::from_unix_millis(1_796_205_600_000 + minute * 60_000).unwrap();
    let field = |role: &str, y: f32| FieldInput {
        role: role.to_owned(),
        mark: SigningMark::Signature,
        page: 1,
        x: 72.0,
        y,
        width: 200.0,
        height: 50.0,
    };

    let revision = renderer
        .prepare_signing_pdf(
            &pdf,
            &[field("cliente", 100.0), field("empresa", 200.0)],
            [7; 24],
            &keys,
        )
        .unwrap();
    let emails = ["ana@example.test".to_owned(), "bob@example.test".to_owned()];
    let opened = signing::open(&revision, &emails, None, at(0), &keys).unwrap();
    let mut envelope = opened.envelope;
    let mut events = opened.events;
    let mut invited = opened.effects;

    for (position, wanted) in emails.iter().enumerate() {
        let token = invited
            .iter()
            .find_map(|effect| match &effect.kind {
                EffectKind::Invite { email, token, .. } if email == wanted => Some(token.clone()),
                _ => None,
            })
            .unwrap();
        let view = signing::view(&envelope, &token, at(1), &keys).unwrap();
        let input = DecisionInput {
            action: Action::Accept,
            name: Some(if position == 0 { "Ana Ruiz" } else { "Bob Soto" }.into()),
            initials: None,
            revision_id: view.revision_id,
            pdf_sha256: view.pdf_sha256,
            prior_acceptance_id: view.prior_acceptance.map(|prior| prior.receipt_id),
            consent_version: Some(view.consent_version.into()),
            consent: true,
        };
        let client = ClientFacts { ip_address: "203.0.113.9".parse().ok(), user_agent: None };
        let decided = signing::decide(
            &envelope,
            &token,
            &input,
            &client,
            DecisionImages::default(),
            at(2 + position as i64),
            &keys,
        )
        .unwrap();
        let transition = decided.transition.unwrap();
        envelope = transition.envelope;
        events.extend(transition.events);
        invited = transition.effects;
    }
    assert_eq!(envelope.status, Status::Finalizing);
    signing::verify(&envelope, Some(&events), &keys).unwrap();

    let sealed = renderer.seal_envelope(&envelope, &pdf, &[], &signer, at(10), &keys).unwrap();
    assert!(sealed.pdf.starts_with(b"%PDF-"));
    let stored = Envelope::parse(&sealed.transition.envelope.to_json()).unwrap();
    assert_eq!(stored.status, Status::Available);
    events.extend(sealed.transition.events);
    signing::verify(&stored, Some(&events), &keys).unwrap();

    let voided = signing::void(&stored, "Signed in error", at(11), &keys).unwrap();
    events.extend(voided.events);
    signing::verify(&voided.envelope, Some(&events), &keys).unwrap();
    let copy = renderer
        .void_copy(&voided.envelope, &sealed.pdf, Some("VOID"), &signer, at(12), &keys)
        .unwrap();
    assert!(copy.starts_with(b"%PDF-"));
    assert!(matches!(
        Renderer::default().prepare_signing_pdf(&[0; 4], &[], [0; 24], &keys),
        Err(Error::Signing(_))
    ));
}

#[test]
fn the_signing_wrappers_apply_the_input_budget() {
    use pressjet::signing::{self, FieldInput, Instant, KeyRing, SigningMark, TemplateInput};

    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures");
    let archive = std::fs::read(format!("{fixtures}/test-signer.p12")).unwrap();
    let signer = Signer {
        identity: Identity::from_pkcs12(&archive, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    };
    let keys =
        KeyRing::from_json(&std::fs::read(format!("{fixtures}/envelope/keys.json")).unwrap())
            .unwrap();
    let pdf = std::fs::read(format!("{fixtures}/stamp/chrome.pdf")).unwrap();
    let now = Instant::from_unix_millis(1_796_205_600_000).unwrap();
    let field = |role: &str, y: f32| FieldInput {
        role: role.to_owned(),
        mark: SigningMark::Signature,
        page: 1,
        x: 72.0,
        y,
        width: 200.0,
        height: 50.0,
    };
    let fields = [field("cliente", 100.0), field("empresa", 200.0)];
    let revision = Renderer::default().prepare_signing_pdf(&pdf, &fields, [7; 24], &keys).unwrap();
    let emails = ["ana@example.test".to_owned(), "bob@example.test".to_owned()];
    let envelope = signing::open(&revision, &emails, None, now, &keys).unwrap().envelope;

    let tiny = Renderer::default().with_maximum_input_bytes(pdf.len() - 1);
    assert!(matches!(
        tiny.prepare_signing_pdf(&pdf, &[], [7; 24], &keys),
        Err(Error::InputBudgetExceeded)
    ));
    assert!(matches!(
        tiny.void_copy(&envelope, &pdf, None, &signer, now, &keys),
        Err(Error::InputBudgetExceeded)
    ));

    // The PDF fits; the oversized image does not.
    let snug = Renderer::default().with_maximum_input_bytes(pdf.len() + 10);
    let image = vec![0_u8; 100];
    assert!(matches!(
        snug.seal_envelope(&envelope, &pdf, &[image.as_slice()], &signer, now, &keys),
        Err(Error::InputBudgetExceeded)
    ));

    let template = br#"{"pages":[]}"#;
    let data = json!({"name": "x".repeat(100)});
    let input = TemplateInput {
        template_id: "t",
        template,
        expected_sha256: None,
        data: &data,
        revision_id: [7; 24],
    };
    let small = Renderer::default().with_maximum_input_bytes(template.len() + 10);
    assert!(matches!(
        small.prepare_signing_template(&input, &keys),
        Err(Error::InputBudgetExceeded)
    ));
}

#[test]
fn overlays_marks_with_registered_images() {
    let image = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 80, 8, 0, 0, 0,
        148, 0, 113, 102, 149, 160, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let mut renderer = Renderer::default();
    let signature = renderer.add_image("signature.png", image.to_vec()).unwrap();
    let lease = renderer.render_html(Html { html: "<p>Lease</p>", ..Html::default() }).unwrap().pdf;
    let marks = json!([
        { "pages": [1], "x": 72, "y": 600, "width": 160, "height": 40,
          "content": { "type": "image", "properties": { "src": signature, "style": { "width": 160, "height": 40 } }, "children": [] } },
        { "pages": "all", "width": 300, "height": 80,
          "content": { "type": "text", "properties": { "style": { "fontSize": 48 } }, "children": ["VOIDED"] } }
    ]);
    let marked = renderer.overlay(&lease, &marks).unwrap();
    assert!(marked.starts_with(b"%PDF-"));
    assert!(matches!(
        Renderer::default().overlay(&lease, &marks),
        Err(Error::Engine { operation: Operation::Overlay, .. })
    ));
}
