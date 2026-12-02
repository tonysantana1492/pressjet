use lopdf::{Document, Object, Stream, dictionary};

use super::*;

const LIMITS: Limits = Limits {
    maximum_pages: 8,
    maximum_pixels: 24_000_000,
    maximum_nodes: 10_000,
    maximum_response_bytes: 32 << 20,
};

fn build(rotation: i32, unit: f64, change: impl FnOnce(&mut Document, lopdf::ObjectId)) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let parent = doc.new_object_id();
    let contents =
        doc.add_object(Stream::new(dictionary! {}, b"0 0 1 rg 10 10 50 50 re f".to_vec()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => parent, "Contents" => contents,
        "MediaBox" => vec![0.into(), 0.into(), 260.into(), 200.into()],
        "CropBox" => vec![10.into(), 12.into(), 250.25.into(), 191.25.into()],
        "Rotate" => rotation, "UserUnit" => unit,
    });
    doc.set_object(
        parent,
        dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 },
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    change(&mut doc, root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn fixture(rotation: i32, unit: f64) -> Vec<u8> {
    build(rotation, unit, |_, _| {})
}

fn signed_fixture() -> Vec<u8> {
    build(0, 1.0, |doc, _| {
        doc.add_object(dictionary! {
            "Type" => "Sig", "ByteRange" => vec![0.into(), 0.into(), 0.into(), 0.into()]
        });
    })
}

fn permissions_fixture() -> Vec<u8> {
    build(0, 1.0, |doc, root| {
        doc.get_dictionary_mut(root).unwrap().set("Perms", dictionary! {});
    })
}

fn form_fixture() -> Vec<u8> {
    build(0, 1.0, |doc, root| {
        let field =
            doc.add_object(dictionary! { "FT" => "Tx", "T" => Object::string_literal("a") });
        doc.get_dictionary_mut(root)
            .unwrap()
            .set("AcroForm", dictionary! { "Fields" => vec![Object::Reference(field)] });
    })
}

fn xfa_fixture() -> Vec<u8> {
    build(0, 1.0, |doc, root| {
        let xfa = doc.add_object(Stream::new(dictionary! {}, b"<xdp/>".to_vec()));
        doc.get_dictionary_mut(root)
            .unwrap()
            .set("AcroForm", dictionary! { "Fields" => Vec::<Object>::new(), "XFA" => xfa });
    })
}

fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

#[test]
fn refuses_inputs_that_cannot_be_stamped() {
    let mark = |page| StampMark {
        page,
        x: 20.0,
        y: 20.0,
        width: 60.0,
        height: 20.0,
        content: StampContent::Image(0),
    };
    let image = png(8, 8, [255, 0, 255, 255]);
    let request = |marks: &[StampMark]| {
        stamp(
            &fixture(0, 1.0),
            &StampRequest { images: &[&image], marks, watermark: None },
            &LIMITS,
        )
    };
    let with = |pdf: &[u8]| {
        stamp(pdf, &StampRequest { images: &[&image], marks: &[mark(1)], watermark: None }, &LIMITS)
    };

    assert_eq!(with(b"not a pdf"), Err(StampError::InvalidPdf));
    assert_eq!(with(&signed_fixture()), Err(StampError::SignedPdf));
    assert_eq!(with(&permissions_fixture()), Err(StampError::SignedPdf));
    assert_eq!(with(&form_fixture()), Err(StampError::FormFields));
    assert_eq!(with(&xfa_fixture()), Err(StampError::FormFields));
    assert_eq!(with(&vec![b'%'; MAX_STAMP_PDF_BYTES + 1]), Err(StampError::LimitExceeded));
    assert_eq!(
        stamp(&fixture(0, 1.0), &StampRequest::default(), &LIMITS),
        Err(StampError::InvalidRequest)
    );
    assert_eq!(request(&vec![mark(1); MAX_STAMP_MARKS + 1]), Err(StampError::LimitExceeded));
    let few_pages = Limits { maximum_pages: 0, ..LIMITS };
    assert_eq!(
        stamp(
            &fixture(0, 1.0),
            &StampRequest { images: &[&image], marks: &[mark(1)], watermark: None },
            &few_pages
        ),
        Err(StampError::LimitExceeded)
    );
}

#[test]
fn refuses_boxes_that_are_not_on_a_page() {
    // The fixture's visible page is 240.25 × 179.25 points.
    let image = png(8, 8, [255, 0, 255, 255]);
    for (page, x, y, width, height) in [
        (0, 20.0, 20.0, 60.0, 20.0),
        (2, 20.0, 20.0, 60.0, 20.0),
        (1, -1.0, 20.0, 60.0, 20.0),
        (1, 200.0, 20.0, 60.0, 20.0),
        (1, 20.0, 170.0, 60.0, 20.0),
        (1, 20.0, 20.0, 0.0, 20.0),
        (1, 20.0, 20.0, 60.0, -5.0),
        (1, f32::NAN, 20.0, 60.0, 20.0),
        (1, 20.0, 20.0, f32::INFINITY, 20.0),
    ] {
        let marks = [StampMark { page, x, y, width, height, content: StampContent::Image(0) }];
        assert_eq!(
            stamp(
                &fixture(0, 1.0),
                &StampRequest { images: &[&image], marks: &marks, watermark: None },
                &LIMITS
            ),
            Err(StampError::InvalidMark)
        );
    }
    let missing = [StampMark {
        page: 1,
        x: 20.0,
        y: 20.0,
        width: 60.0,
        height: 20.0,
        content: StampContent::Image(1),
    }];
    assert_eq!(
        stamp(
            &fixture(0, 1.0),
            &StampRequest { images: &[&image], marks: &missing, watermark: None },
            &LIMITS
        ),
        Err(StampError::InvalidMark)
    );
}

#[test]
fn refuses_pdfs_that_are_encrypted_or_need_repair() {
    let image = png(8, 8, [255, 0, 255, 255]);
    let mark = StampMark {
        page: 1,
        x: 20.0,
        y: 20.0,
        width: 60.0,
        height: 20.0,
        content: StampContent::Image(0),
    };
    let with = |pdf: &[u8]| {
        stamp(
            pdf,
            &StampRequest {
                images: &[&image],
                marks: std::slice::from_ref(&mark),
                watermark: None,
            },
            &LIMITS,
        )
    };

    // Encrypted with an empty user password and a well-formed cross-reference table, so lopdf
    // opens it by decrypting; only the encryption state tells it apart.
    let encrypted = include_bytes!("../../../../spec/fixtures/stamp/empty-password.pdf");
    let document = Document::load_mem(encrypted).unwrap();
    assert!(document.xref_recovery.is_none(), "the fixture must not need repair");
    assert!(document.encryption_state.is_some());
    assert_eq!(with(encrypted), Err(StampError::InvalidPdf));

    // No startxref: lopdf rebuilds the table, which a stamp refuses.
    let broken = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
        2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
        3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj\n\
        trailer << /Root 1 0 R >>\n%%EOF\n";
    assert!(Document::load_mem(broken).unwrap().xref_recovery.is_some());
    assert_eq!(with(broken), Err(StampError::InvalidPdf));
}
