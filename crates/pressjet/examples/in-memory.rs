use std::{env, error::Error, fs, path::PathBuf};

use pressjet::{Accessibility, Html, Identity, Renderer, Signature, Signer};
use serde_json::json;

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args_os().skip(1);
    let output = PathBuf::from(arguments.next().ok_or("Pass a folder for the example output")?);
    let renderer = Renderer::default();
    let html = r#"<!doctype html><html lang="en"><head><title>Intake</title></head>
        <body><h1>Intake</h1><label for="name">Full name</label>
        <input name="applicant" id="name" value="Ada Lovelace" required>
        <pressjet-signature name="author" aria-label="Author approval"></pressjet-signature>
        <pressjet-signature name="reviewer" aria-label="Reviewer approval"></pressjet-signature>
        </body></html>"#;
    let source = renderer
        .render_html(Html { html, accessibility: Accessibility::PdfUa2, ..Html::default() })?
        .pdf;
    let filled = renderer.fill_form(
        &source,
        &json!({
            "version": 1, "values": {"applicant": "Grace Hopper"}
        }),
    )?;
    let plan = renderer.plan_redaction(&filled, &json!({
        "version": 1, "selectors": [{"type": "rectangle", "page": 1, "x": 32, "y": 34, "width": 120, "height": 55}]
    }))?;

    fs::create_dir_all(&output)?;
    fs::write(output.join("intake.pdf"), &filled)?;
    fs::write(output.join("redaction-preview.pdf"), renderer.preview_redaction(&filled, &plan)?)?;
    fs::write(output.join("redacted.pdf"), renderer.apply_redaction(&filled, &plan)?)?;

    if let Some(archive) = arguments.next() {
        let identity =
            Identity::from_pkcs12(&fs::read(archive)?, &env::var("PRESSJET_TEST_P12_PASSWORD")?)?;
        let signer = Signer { identity, location: String::new(), contact: String::new() };
        let signing_time = env::var("PRESSJET_TEST_SIGNING_TIME")?;
        let signed = renderer.sign(
            &filled,
            Signature {
                name: "Pressjet fixture",
                reason: "Fixture approval",
                signing_time: &signing_time,
                certify: false,
            },
            &signer,
        )?;
        fs::write(output.join("signed.pdf"), signed)?;

        let mut approvals = renderer.start_approvals(filled)?;
        renderer.approve(
            &mut approvals,
            "author",
            Signature {
                name: "Author",
                reason: "Draft approval",
                signing_time: &signing_time,
                certify: false,
            },
            &signer,
        )?;
        let reviewer = if let Some(archive) = arguments.next() {
            Some(Signer {
                identity: Identity::from_pkcs12(
                    &fs::read(archive)?,
                    &env::var("PRESSJET_TEST_P12_PASSWORD")?,
                )?,
                location: String::new(),
                contact: String::new(),
            })
        } else {
            None
        };
        renderer.approve(
            &mut approvals,
            "reviewer",
            Signature {
                name: "Reviewer",
                reason: "Final approval",
                signing_time: &signing_time,
                certify: false,
            },
            reviewer.as_ref().unwrap_or(&signer),
        )?;
        fs::write(output.join("approved.pdf"), approvals.into_bytes())?;
    }
    Ok(())
}
