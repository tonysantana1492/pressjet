//! Sealing whole agreements: marks, certification and the evidence.

use serde_json::{Value, json};

use super::support::{self, keys, t};
use crate::envelope::canonical::sha256_hex;
use crate::envelope::rules::{DecisionImages, decide, open};
use crate::envelope::{
    EffectKind, Envelope, EnvelopeError, Event, FieldInput, Instant, Revision, SigningMark, Status,
    TemplateInput, Transition, prepare_pdf, prepare_template, seal, verify, void, void_copy,
};
use crate::limits::Limits;
use crate::sign::{Identity, Signer};
use crate::stamp::StampError;
use crate::stamp::tests::{near, png, shown};

const TEMPLATE: &[u8] = include_bytes!("../../../../../examples/signing/servicio.template.json");
const REPORTLAB: &[u8] = include_bytes!("../../../../../spec/fixtures/stamp/reportlab.pdf");
const SIGNER_P12: &[u8] = include_bytes!("../../../../../spec/fixtures/test-signer.p12");
const SEALED_AT: &str = "2026-12-02T11:00:00.750Z";
const RED: [u8; 4] = [255, 0, 0, 255];

fn signer() -> Signer {
    Signer {
        identity: Identity::from_pkcs12(SIGNER_P12, "pressjet-test").unwrap(),
        location: String::new(),
        contact: String::new(),
    }
}

fn sealed_at() -> Instant {
    t(SEALED_AT)
}

fn limits() -> Limits {
    Limits::default()
}

/// What one signer sends.
#[derive(Default)]
struct Sends<'a> {
    name: &'a str,
    initials: Option<&'a str>,
    signature: Option<&'a [u8]>,
    initials_image: Option<&'a [u8]>,
}

/// The signer at `position` accepts with the real `decide`, one minute after the previous one.
fn accept_as(envelope: &mut Envelope, events: &mut Vec<Event>, position: usize, sends: &Sends<'_>) {
    let mut input = support::acceptance(envelope, position);
    input.name = Some(sends.name.into());
    input.initials = sends.initials.map(str::to_owned);
    let token = support::token_of(envelope, position);
    let at = Instant::from_unix_millis(
        t("2026-12-02T10:00:00.123Z").unix_millis() + 60_000 * (position as i64 + 1),
    )
    .unwrap();
    let images = DecisionImages { signature: sends.signature, initials: sends.initials_image };
    let decided =
        decide(envelope, &token, &input, &support::client(), images, at, &keys()).unwrap();
    let transition = decided.transition.unwrap();
    *envelope = transition.envelope;
    events.extend(transition.events);
}

fn opened(revision: &Revision, signers: usize) -> (Envelope, Vec<Event>) {
    let emails: Vec<String> = (0..signers).map(|n| format!("s{n}@example.test")).collect();
    let opened = open(revision, &emails, None, t("2026-12-02T10:00:00.123Z"), &keys()).unwrap();
    (opened.envelope, opened.events)
}

fn servicio() -> (Vec<u8>, Revision) {
    let data = json!({"clausulas": "Pay on time."});
    let input = TemplateInput {
        template_id: "servicio",
        template: TEMPLATE,
        expected_sha256: None,
        data: &data,
        revision_id: [7; 24],
    };
    let prepared = prepare_template(&input, &keys(), &limits()).unwrap();
    (prepared.pdf, prepared.revision)
}

/// The JSON the evidence signature carries, read from the CMS bytes.
fn evidence_json(cms: &[u8]) -> Value {
    let needle = br#"{"format":"pressjet-signing-evidence-v2""#;
    let start = cms.windows(needle.len()).position(|window| window == needle).unwrap();
    serde_json::Deserializer::from_slice(&cms[start..])
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap()
}

fn certified(pdf: &[u8]) -> bool {
    let document = lopdf::Document::load_mem(pdf).unwrap();
    document
        .catalog()
        .unwrap()
        .get(b"Perms")
        .ok()
        .and_then(|perms| perms.as_dict().ok())
        .is_some_and(|perms| perms.has(b"DocMDP"))
}

fn code<T: std::fmt::Debug>(result: Result<T, EnvelopeError>) -> &'static str {
    result.unwrap_err().code()
}

fn do_seal(
    envelope: &Envelope,
    pdf: &[u8],
    images: &[&[u8]],
) -> Result<crate::envelope::Sealed, EnvelopeError> {
    seal(envelope, pdf, images, &signer(), sealed_at(), &keys(), &limits())
}

/// Dark pixels (all channels under 110) inside `field`, and whether anything outside the boxes
/// (2 points of margin) changed between `before` and `after`.
pub(super) fn dark_pixels(
    image: &::image::RgbaImage,
    field: &crate::envelope::SigningField,
) -> usize {
    let (x0, y0) = (field.x as u32, field.y as u32);
    let (x1, y1) = ((field.x + field.width) as u32, (field.y + field.height) as u32);
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if image.get_pixel(x, y).0[..3].iter().all(|&c| c < 110) {
                count += 1;
            }
        }
    }
    count
}

fn outside_unchanged(
    before: &::image::RgbaImage,
    after: &::image::RgbaImage,
    fields: &[crate::envelope::SigningField],
) -> bool {
    assert_eq!(before.dimensions(), after.dimensions());
    let inside = |x: u32, y: u32| {
        fields.iter().any(|f| {
            (x as f32) >= f.x - 2.0
                && (x as f32) <= f.x + f.width + 2.0
                && (y as f32) >= f.y - 2.0
                && (y as f32) <= f.y + f.height + 2.0
        })
    };
    before.enumerate_pixels().all(|(x, y, pixel)| inside(x, y) || pixel == after.get_pixel(x, y))
}

#[test]
fn a_sealed_template_agreement_shows_the_names_and_is_certified() {
    let (pdf, revision) = servicio();
    let (mut envelope, mut events) = opened(&revision, 2);
    accept_as(&mut envelope, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    assert_eq!(envelope.status, Status::Finalizing);
    let head = envelope.head_hash.clone();

    let sealed = do_seal(&envelope, &pdf, &[]).unwrap();
    let Transition { envelope: after, events: new, effects: _ } = &sealed.transition;
    assert_eq!(after.status, Status::Available);
    events.extend(new.clone());
    assert_eq!(events.len(), 4);
    verify(after, Some(&events), &keys()).unwrap();
    let fin = after.final_.as_ref().unwrap();
    assert_eq!(fin.pdf_sha256, sha256_hex(&sealed.pdf));
    assert_eq!(fin.evidence_sha256, sha256_hex(&sealed.evidence));
    assert_eq!(fin.sealed_at, sealed_at());

    let before = shown(&pdf, 1.0);
    let result = shown(&sealed.pdf, 1.0);
    for field in &revision.fields {
        assert!(dark_pixels(&result, field) > dark_pixels(&before, field), "{}", field.anchor_id);
    }
    assert!(outside_unchanged(&before, &result, &revision.fields));
    assert!(certified(&sealed.pdf));

    let evidence = evidence_json(&sealed.evidence);
    let keys_in_order: Vec<&str> =
        evidence.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys_in_order,
        [
            "format",
            "custody",
            "envelopeId",
            "revisionId",
            "source",
            "templateId",
            "templateSha256",
            "originalPdfSha256",
            "sealedAt",
            "chainHead",
            "fields",
            "acceptances",
            "finalPdfSha256"
        ]
    );
    assert_eq!(evidence["format"], "pressjet-signing-evidence-v2");
    assert_eq!(evidence["custody"], "integrator");
    assert_eq!(evidence["chainHead"], head);
    assert_eq!(evidence["sealedAt"], SEALED_AT);
    assert_eq!(evidence["originalPdfSha256"], revision.pdf_sha256);
    assert_eq!(evidence["templateId"], "servicio");
    assert_eq!(evidence["finalPdfSha256"], sha256_hex(&sealed.pdf));
    assert_eq!(evidence["acceptances"][0]["ipAddressSource"], "integrator");
    assert_eq!(evidence["acceptances"][0]["name"], "Ana Ruiz");
    assert_eq!(evidence["acceptances"][1]["name"], "Luis Prado");
    assert_eq!(evidence["fields"].as_array().unwrap().len(), revision.fields.len());
    // The evidence names each coordinate the way the envelope does, not widened to an f64.
    let text = String::from_utf8_lossy(&sealed.evidence);
    let mut field = revision.fields[0].clone();
    field.y = 134.59999;
    let written = serde_json::to_string(&field).unwrap();
    assert!(written.contains(r#""y":134.59999,"#), "{written}");
    assert!(!written.contains("134.5999908"), "{written}");
    assert!(!text.contains("99908"), "{text}");
    assert_eq!(
        serde_json::to_string(&evidence["fields"]).unwrap(),
        serde_json::to_string(&revision.fields).unwrap()
    );
}

#[test]
fn a_drawn_signature_is_painted() {
    let (pdf, revision) = servicio();
    let first = &revision.fields[0];
    let drawn = png(first.width as u32, first.height as u32, RED);
    let (mut envelope, mut events) = opened(&revision, 2);
    let sends = Sends { name: "Ana Ruiz", signature: Some(&drawn), ..Sends::default() };
    accept_as(&mut envelope, &mut events, 0, &sends);
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });

    let sealed = do_seal(&envelope, &pdf, &[&drawn]).unwrap();
    let result = shown(&sealed.pdf, 1.0);
    let (x0, y0) = (first.x as u32 + 2, first.y as u32 + 2);
    let (x1, y1) = ((first.x + first.width) as u32 - 2, (first.y + first.height) as u32 - 2);
    let (mut red, mut total) = (0, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            total += 1;
            red += usize::from(near(result.get_pixel(x, y).0, RED));
        }
    }
    assert!(red * 10 > total * 8, "{red} of {total} pixels are red");
    let evidence = evidence_json(&sealed.evidence);
    assert_eq!(evidence["acceptances"][0]["signatureImageSha256"], sha256_hex(&drawn));
    assert!(evidence["acceptances"][1].get("signatureImageSha256").is_none());
    assert!(dark_pixels(&result, &revision.fields[1]) > 0);
}

#[test]
fn missing_or_wrong_images_and_pdfs_are_refused() {
    let (pdf, revision) = servicio();
    let drawn = png(90, 20, RED);
    let other = png(90, 20, [0, 0, 255, 255]);
    let (mut envelope, mut events) = opened(&revision, 2);
    assert_eq!(code(do_seal(&envelope, &pdf, &[])), "envelope_closed");
    let sends = Sends { name: "Ana Ruiz", signature: Some(&drawn), ..Sends::default() };
    accept_as(&mut envelope, &mut events, 0, &sends);
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });

    assert_eq!(code(do_seal(&envelope, &pdf, &[])), "signature_image_missing");
    assert_eq!(code(do_seal(&envelope, &pdf, &[&other])), "signature_image_missing");
    assert_eq!(code(do_seal(&envelope, &support::letter(), &[&drawn])), "revision_hash_mismatch");
    let unused = [&other[..], &drawn[..]];
    assert!(do_seal(&envelope, &pdf, &unused).is_ok());
}

#[test]
fn seal_can_be_repeated_until_saved() {
    let (pdf, revision) = servicio();
    let (mut envelope, mut events) = opened(&revision, 2);
    accept_as(&mut envelope, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    let first = do_seal(&envelope, &pdf, &[]).unwrap();
    let second = do_seal(&envelope, &pdf, &[]).unwrap();
    assert_eq!(first.transition.envelope.version, second.transition.envelope.version);
    assert_eq!(first.transition.envelope.version, envelope.version + 1);
    assert_eq!(envelope.status, Status::Finalizing);
}

#[test]
fn an_own_pdf_goes_through_the_whole_flow() {
    let fields = [
        FieldInput {
            role: "cliente".into(),
            mark: SigningMark::Signature,
            page: 1,
            x: 40.0,
            y: 30.0,
            width: 200.0,
            height: 30.0,
        },
        FieldInput {
            role: "empresa".into(),
            mark: SigningMark::Signature,
            page: 1,
            x: 40.0,
            y: 100.0,
            width: 200.0,
            height: 30.0,
        },
    ];
    let revision = prepare_pdf(REPORTLAB, &fields, [9; 24], &keys(), &limits()).unwrap();
    let drawn = png(200, 30, RED);
    let (mut envelope, mut events) = opened(&revision, 2);
    let sends = Sends { name: "Ana Ruiz", signature: Some(&drawn), ..Sends::default() };
    accept_as(&mut envelope, &mut events, 0, &sends);
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });

    let sealed = do_seal(&envelope, REPORTLAB, &[&drawn]).unwrap();
    events.extend(sealed.transition.events.clone());
    verify(&sealed.transition.envelope, Some(&events), &keys()).unwrap();
    let evidence = evidence_json(&sealed.evidence);
    assert_eq!(evidence["originalPdfSha256"], sha256_hex(REPORTLAB));
    assert_eq!(evidence["source"], "pdf");
    assert!(evidence["templateId"].is_null());
    assert!(evidence["templateSha256"].is_null());
    assert_eq!(evidence["acceptances"][0]["signatureImageSha256"], sha256_hex(&drawn));
    assert!(certified(&sealed.pdf));
}

#[test]
fn thirty_two_signers_with_drawn_signatures_and_initials_seal() {
    thirty_two_signers(20, 4);
}

#[test]
fn sixty_four_full_size_drawings_seal_under_default_limits() {
    thirty_two_signers(1000, 1000);
}

fn thirty_two_signers(width: u32, height: u32) {
    let mut inputs = Vec::new();
    for n in 0..32 {
        let y = 10.0 + 24.0 * n as f32;
        for (mark, x, width) in
            [(SigningMark::Signature, 50.0, 200.0), (SigningMark::Initials, 300.0, 60.0)]
        {
            inputs.push(FieldInput {
                role: support::role_of(n),
                mark,
                page: 1,
                x,
                y,
                width,
                height: 20.0,
            });
        }
    }
    let pdf = support::letter();
    let revision = prepare_pdf(&pdf, &inputs, [3; 24], &keys(), &limits()).unwrap();
    let signatures: Vec<Vec<u8>> =
        (0..32).map(|n| png(width, height, [n as u8 * 4, 10, 10, 255])).collect();
    let initials: Vec<Vec<u8>> =
        (0..32).map(|n| png(width, height, [n as u8 * 4, 200, 10, 255])).collect();
    let (mut envelope, mut events) = opened(&revision, 32);
    for n in 0..32 {
        let sends = Sends {
            name: "Signer",
            signature: Some(&signatures[n]),
            initials_image: Some(&initials[n]),
            ..Sends::default()
        };
        accept_as(&mut envelope, &mut events, n, &sends);
    }
    let images: Vec<&[u8]> = signatures.iter().chain(&initials).map(Vec::as_slice).collect();
    assert_eq!(images.len(), 64);
    let sealed = do_seal(&envelope, &pdf, &images).unwrap();
    events.extend(sealed.transition.events.clone());
    verify(&sealed.transition.envelope, Some(&events), &keys()).unwrap();
    assert_eq!(evidence_json(&sealed.evidence)["acceptances"].as_array().unwrap().len(), 32);
}

#[test]
fn the_signing_painter_respects_the_supplied_image_limit() {
    let image = png(4, 4, RED);
    let images: Vec<&[u8]> = vec![&image; 33];
    let marks = [crate::stamp::StampMark {
        page: 1,
        x: 20.0,
        y: 20.0,
        width: 60.0,
        height: 20.0,
        content: crate::stamp::StampContent::Image(0),
    }];
    let request = crate::stamp::StampRequest { images: &images, marks: &marks, watermark: None };
    let pdf = support::letter();
    let limits = limits();
    let max_pdf_bytes = crate::stamp::MAX_STAMP_PDF_BYTES;
    assert_eq!(
        crate::stamp::stamp_with(&pdf, &request, &limits, max_pdf_bytes, 32, limits.maximum_pixels),
        Err(StampError::LimitExceeded)
    );
    assert!(
        crate::stamp::stamp_with(&pdf, &request, &limits, max_pdf_bytes, 64, 64_000_000).is_ok()
    );
}

/// A letter page with a signature and an initials box for the client and a signature for the
/// company.
fn own_revision() -> (Vec<u8>, Revision) {
    let field = |role: &str, mark, y| FieldInput {
        role: role.into(),
        mark,
        page: 1,
        x: 50.0,
        y,
        width: 200.0,
        height: 40.0,
    };
    let fields = [
        field("cliente", SigningMark::Signature, 40.0),
        field("cliente", SigningMark::Initials, 100.0),
        field("empresa", SigningMark::Signature, 160.0),
    ];
    let pdf = support::letter();
    let revision = prepare_pdf(&pdf, &fields, [5; 24], &keys(), &limits()).unwrap();
    (pdf, revision)
}

fn reddish(image: &::image::RgbaImage, field: &crate::envelope::SigningField) -> bool {
    let (x, y) = ((field.x + field.width / 2.0) as u32, (field.y + field.height / 2.0) as u32);
    near(image.get_pixel(x, y).0, RED)
}

#[test]
fn typed_initials_and_mixed_receipts_are_painted() {
    let (pdf, revision) = own_revision();
    let before = shown(&pdf, 1.0);
    let drawn = png(200, 40, RED);

    // Typed signature and typed initials.
    let (mut envelope, mut events) = opened(&revision, 2);
    let typed = Sends { name: "Ana Ruiz", initials: Some("AR"), ..Sends::default() };
    accept_as(&mut envelope, &mut events, 0, &typed);
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    let sealed = do_seal(&envelope, &pdf, &[]).unwrap();
    let result = shown(&sealed.pdf, 1.0);
    for field in &revision.fields {
        assert!(dark_pixels(&result, field) > dark_pixels(&before, field), "{}", field.anchor_id);
    }
    assert_eq!(evidence_json(&sealed.evidence)["acceptances"][0]["initials"], "AR");

    // Typed signature, drawn initials.
    let (mut envelope, mut events) = opened(&revision, 2);
    let mixed = Sends {
        name: "Ana Ruiz",
        initials: Some("AR"),
        initials_image: Some(&drawn),
        ..Sends::default()
    };
    accept_as(&mut envelope, &mut events, 0, &mixed);
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    let sealed = do_seal(&envelope, &pdf, &[&drawn]).unwrap();
    let result = shown(&sealed.pdf, 1.0);
    assert!(reddish(&result, &revision.fields[1]));
    assert!(!reddish(&result, &revision.fields[0]));
    assert!(dark_pixels(&result, &revision.fields[0]) > dark_pixels(&before, &revision.fields[0]));
    let evidence = evidence_json(&sealed.evidence);
    assert_eq!(evidence["acceptances"][0]["initialsImageSha256"], sha256_hex(&drawn));
    assert_eq!(evidence["acceptances"][0]["initials"], "AR");
}

#[test]
fn an_available_envelope_cannot_be_sealed_again_and_owes_completion_notices() {
    let (pdf, revision) = servicio();
    let (mut envelope, mut events) = opened(&revision, 2);
    accept_as(&mut envelope, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    let sealed = do_seal(&envelope, &pdf, &[]).unwrap();
    let kinds: Vec<_> = sealed.transition.effects.iter().map(|e| &e.kind).collect();
    assert_eq!(kinds.len(), 2);
    assert!(kinds.iter().all(|kind| matches!(kind, EffectKind::NotifyCompletion { .. })));
    assert_eq!(code(do_seal(&sealed.transition.envelope, &sealed.pdf, &[])), "envelope_closed");
}

/// An agreement of two signers, sealed with the real `seal`: the original PDF, the revision, the
/// available envelope and the sealed PDF.
fn available() -> (Vec<u8>, Revision, Envelope, Vec<u8>) {
    let (pdf, revision) = servicio();
    let (mut envelope, mut events) = opened(&revision, 2);
    accept_as(&mut envelope, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    let sealed = do_seal(&envelope, &pdf, &[]).unwrap();
    (pdf, revision, sealed.transition.envelope, sealed.pdf)
}

fn voided_at() -> Instant {
    t("2026-12-03T09:00:00.000Z")
}

fn voided(envelope: &Envelope) -> Envelope {
    void(envelope, "Signed by mistake", voided_at(), &keys()).unwrap().envelope
}

fn do_void_copy(
    envelope: &Envelope,
    pdf: &[u8],
    label: Option<&str>,
) -> Result<Vec<u8>, EnvelopeError> {
    void_copy(envelope, pdf, label, &signer(), voided_at(), &keys(), &limits())
}

/// The `/Reason` of every signature dictionary in `pdf`.
fn reasons(pdf: &[u8]) -> Vec<String> {
    let document = lopdf::Document::load_mem(pdf).unwrap();
    document
        .objects
        .values()
        .filter_map(|object| object.as_dict().ok())
        .filter(|dict| {
            dict.get(b"Type").and_then(lopdf::Object::as_name).is_ok_and(|n| n == b"Sig")
        })
        .map(|dict| {
            String::from_utf8(dict.get(b"Reason").unwrap().as_str().unwrap().to_vec()).unwrap()
        })
        .collect()
}

/// Pixels the red watermark tints (it is 25% opaque over the page).
fn tinted(image: &::image::RgbaImage) -> usize {
    image
        .pixels()
        .filter(|p| p.0[0] > 225 && p.0[1] < 215 && p.0[2] < 215 && p.0[0] - p.0[1] > 25)
        .count()
}

#[test]
fn only_a_completed_agreement_can_be_voided() {
    let (_, revision, envelope, _) = available();
    let transition = void(&envelope, "Signed by mistake", voided_at(), &keys()).unwrap();
    assert_eq!(transition.envelope.status, Status::Voided);
    let record = transition.envelope.voided.as_ref().unwrap();
    assert_eq!((record.at, record.reason.as_str()), (voided_at(), "Signed by mistake"));
    assert!(transition.effects.is_empty());
    assert_eq!(transition.events.len(), 1);
    assert!(matches!(
        &transition.events[0].kind,
        crate::envelope::EventKind::Voided { reason } if reason == "Signed by mistake"
    ));
    assert_eq!(code(void(&transition.envelope, "again", voided_at(), &keys())), "envelope_closed");

    let (open_envelope, _) = opened(&revision, 2);
    assert_eq!(code(void(&open_envelope, "x", voided_at(), &keys())), "envelope_closed");
    let (mut finalizing, mut events) = opened(&revision, 2);
    accept_as(&mut finalizing, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut finalizing, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    assert_eq!(finalizing.status, Status::Finalizing);
    assert_eq!(code(void(&finalizing, "x", voided_at(), &keys())), "envelope_closed");

    let longest = "é".repeat(256);
    assert!(void(&envelope, &longest, voided_at(), &keys()).is_ok());
    for bad in
        ["".to_owned(), " x".into(), "x ".into(), "a".repeat(257), "a\nb".into(), "a\u{85}b".into()]
            .into_iter()
            .chain(
                ["by mistake\u{202e}kcab", "by mistake\u{200b}", "\u{2067}x", "x\u{e007f}"]
                    .map(String::from),
            )
    {
        assert_eq!(
            code(void(&envelope, &bad, voided_at(), &keys())),
            "void_reason_invalid",
            "{bad:?}"
        );
    }
}

#[test]
fn void_copies_are_refused_while_the_agreement_can_still_complete() {
    let (pdf, revision, envelope, sealed) = available();
    let (open_envelope, _) = opened(&revision, 2);
    assert_eq!(code(do_void_copy(&open_envelope, &pdf, None)), "envelope_closed");
    let (mut finalizing, mut events) = opened(&revision, 2);
    accept_as(&mut finalizing, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut finalizing, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    assert_eq!(code(do_void_copy(&finalizing, &pdf, None)), "envelope_closed");
    assert_eq!(code(do_void_copy(&envelope, &sealed, None)), "envelope_closed");

    let just_before =
        Instant::from_unix_millis(open_envelope.expires_at.unix_millis() - 1).unwrap();
    let go = |at| void_copy(&open_envelope, &pdf, None, &signer(), at, &keys(), &limits());
    assert_eq!(code(go(just_before)), "envelope_closed");
    assert!(go(open_envelope.expires_at).is_ok());
}

#[test]
fn a_declined_agreement_gets_a_watermarked_certified_copy() {
    let (pdf, revision) = servicio();
    let (mut envelope, _) = opened(&revision, 2);
    support::decline(&mut envelope, 0);
    assert_eq!(envelope.status, Status::Declined);

    let copy = do_void_copy(&envelope, &pdf, None).unwrap();
    assert_eq!(tinted(&shown(&pdf, 1.0)), 0);
    assert!(tinted(&shown(&copy, 1.0)) > 500);
    assert!(certified(&copy));
    assert_eq!(
        reasons(&copy),
        [format!(
            "Voided copy of envelope {} made from PDF {}",
            envelope.envelope_id,
            sha256_hex(&pdf)
        )]
    );
    let copy_again = do_void_copy(&envelope, &pdf, Some("ANULADO")).unwrap();
    assert!(tinted(&shown(&copy_again, 1.0)) > 500);
    let long = "A".repeat(25);
    let refused = do_void_copy(&envelope, &pdf, Some(&long)).unwrap_err();
    assert_eq!(refused, EnvelopeError::Document(StampError::InvalidWatermark));
    assert_eq!(code(do_void_copy(&envelope, b"%PDF-1.4 other", None)), "revision_hash_mismatch");
    assert_eq!(do_void_copy(&envelope, &pdf, None).unwrap().len(), copy.len());
}

#[test]
fn a_revoked_agreement_gets_a_copy_too() {
    let (pdf, revision) = servicio();
    let (envelope, _) = opened(&revision, 2);
    let revoked =
        crate::envelope::revoke(&envelope, t("2026-12-02T10:30:00.000Z"), &keys()).unwrap();
    let copy = do_void_copy(&revoked.envelope, &pdf, None).unwrap();
    assert!(tinted(&shown(&copy, 1.0)) > 500);
}

#[test]
fn a_voided_sealed_agreement_loses_its_old_certification() {
    let (pdf, _, envelope, sealed) = available();
    let envelope = voided(&envelope);
    let kept = sealed.clone();
    let copy = do_void_copy(&envelope, &sealed, None).unwrap();
    assert_eq!(sealed, kept);
    assert_eq!(
        reasons(&copy),
        [format!(
            "Voided copy of envelope {} made from PDF {}",
            envelope.envelope_id,
            sha256_hex(&sealed)
        )]
    );
    assert!(certified(&copy));
    assert!(tinted(&shown(&copy, 1.0)) > 500);
    assert_eq!(code(do_void_copy(&envelope, &pdf, None)), "revision_hash_mismatch");
}

fn mutated(pdf: &[u8], change: impl FnOnce(&mut lopdf::Document)) -> Vec<u8> {
    let mut document = lopdf::Document::load_mem(pdf).unwrap();
    change(&mut document);
    let mut out = Vec::new();
    document.save_to(&mut out).unwrap();
    out
}

fn widget_id(document: &lopdf::Document) -> lopdf::ObjectId {
    document
        .objects
        .iter()
        .find(|(_, o)| {
            o.as_dict().is_ok_and(|d| {
                d.get(b"Subtype").and_then(lopdf::Object::as_name).is_ok_and(|n| n == b"Widget")
            })
        })
        .map(|(id, _)| *id)
        .unwrap()
}

#[test]
fn only_pressjet_certifications_are_stripped() {
    use crate::envelope::documents::strip_pressjet_certification as strip;
    let (_, _, _, sealed) = available();
    let plain = strip(&sealed).unwrap();
    let document = lopdf::Document::load_mem(&plain).unwrap();
    assert!(!crate::pdf_signature::protected_by_signature(&document));
    assert!(document.catalog().unwrap().get(b"AcroForm").is_err());

    let refused = |bytes: Vec<u8>| strip(&bytes).unwrap_err();
    let signed = EnvelopeError::Document(StampError::SignedPdf);
    let extra = mutated(&sealed, |d| {
        d.add_object(lopdf::dictionary! { "Type" => "Sig", "Filter" => "Other" });
    });
    assert_eq!(refused(extra), signed);
    let renamed = mutated(&sealed, |d| {
        let id = widget_id(d);
        d.get_dictionary_mut(id).unwrap().set("T", lopdf::Object::string_literal("Signature2"));
    });
    assert_eq!(refused(renamed), signed);
    let second = mutated(&sealed, |d| {
        let id = widget_id(d);
        let copy = d.get_dictionary(id).unwrap().clone();
        d.add_object(copy);
    });
    assert_eq!(refused(second), signed);
    let author = mutated(&sealed, |d| {
        let sig = d
            .objects
            .values_mut()
            .filter_map(|o| o.as_dict_mut().ok())
            .find(|dict| dict.has(b"ByteRange"))
            .unwrap();
        sig.set("Name", lopdf::Object::string_literal("Someone Else"));
    });
    assert_eq!(refused(author), signed);
    assert_eq!(refused(plain.clone()), signed);
}

#[test]
fn seal_names_clock_behind() {
    let (pdf, revision) = servicio();
    let (mut envelope, mut events) = opened(&revision, 2);
    accept_as(&mut envelope, &mut events, 0, &Sends { name: "Ana Ruiz", ..Sends::default() });
    accept_as(&mut envelope, &mut events, 1, &Sends { name: "Luis Prado", ..Sends::default() });
    let last = envelope.participants[1].decision.as_ref().unwrap().accepted_at;
    let at = |instant| seal(&envelope, &pdf, &[], &signer(), instant, &keys(), &limits());
    let before = Instant::from_unix_millis(last.unix_millis() - 1).unwrap();
    assert_eq!(code(at(before)), "clock_behind");
    assert!(at(last).is_ok());
}

#[test]
fn void_names_clock_behind() {
    let (_, _, envelope, _) = available();
    let sealed_at = envelope.final_.as_ref().unwrap().sealed_at;
    let before = Instant::from_unix_millis(sealed_at.unix_millis() - 1).unwrap();
    assert_eq!(code(void(&envelope, "Signed by mistake", before, &keys())), "clock_behind");
    assert!(void(&envelope, "Signed by mistake", sealed_at, &keys()).is_ok());
    assert_eq!(
        EnvelopeError::ClockBehind.http_status(),
        409,
        "a clock behind the envelope is a conflict"
    );
}

const FROZEN_PDF: &[u8] =
    include_bytes!("../../../../../spec/fixtures/envelope/sealed-agreement.pdf");
const FROZEN_ENVELOPE: &[u8] =
    include_bytes!("../../../../../spec/fixtures/envelope/sealed-agreement.json");

/// An agreement sealed by this module and frozen, so a later change to `sign.rs` cannot leave
/// older sealed agreements unable to be voided.
#[test]
fn a_frozen_sealed_agreement_can_still_be_voided() {
    use crate::envelope::documents::strip_pressjet_certification as strip;
    let envelope = Envelope::parse(FROZEN_ENVELOPE).unwrap();
    assert_eq!(envelope.status, Status::Available);
    verify(&envelope, None, &keys()).unwrap();
    assert_eq!(envelope.final_.as_ref().unwrap().pdf_sha256, sha256_hex(FROZEN_PDF));
    assert!(certified(FROZEN_PDF));

    let plain = strip(FROZEN_PDF).unwrap();
    let document = lopdf::Document::load_mem(&plain).unwrap();
    assert!(!crate::pdf_signature::protected_by_signature(&document));

    let voided = voided(&envelope);
    let copy = do_void_copy(&voided, FROZEN_PDF, None).unwrap();
    assert!(certified(&copy));
    assert!(tinted(&shown(&copy, 1.0)) > 500);
    assert_eq!(
        reasons(&copy),
        [format!(
            "Voided copy of envelope {} made from PDF {}",
            voided.envelope_id,
            sha256_hex(FROZEN_PDF)
        )]
    );
}
