use lopdf::{Document, Object, Stream, dictionary};

use super::*;

const LIMITS: Limits = Limits {
    maximum_pages: 8,
    maximum_pixels: 24_000_000,
    maximum_nodes: 10_000,
    maximum_response_bytes: 32 << 20,
};

pub(crate) fn build(
    rotation: i32,
    unit: f64,
    change: impl FnOnce(&mut Document, lopdf::ObjectId),
) -> Vec<u8> {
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

pub(crate) fn fixture(rotation: i32, unit: f64) -> Vec<u8> {
    build(rotation, unit, |_, _| {})
}

pub(crate) fn signed_fixture() -> Vec<u8> {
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

pub(crate) fn form_fixture() -> Vec<u8> {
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

pub(crate) fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let image = ::image::RgbaImage::from_pixel(width, height, ::image::Rgba(rgba));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), ::image::ImageFormat::Png).unwrap();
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

const MAGENTA: [u8; 4] = [255, 0, 255, 255];

fn image_mark(x: f32, y: f32, width: f32, height: f32, index: usize) -> StampMark {
    StampMark { page: 1, x, y, width, height, content: StampContent::Image(index) }
}

fn stamp_images(pdf: &[u8], images: &[&[u8]], marks: &[StampMark]) -> Vec<u8> {
    stamp(pdf, &StampRequest { images, marks, watermark: None }, &LIMITS).unwrap()
}

/// Page 1 as `rasterize` draws it at `scale`.
pub(crate) fn shown(pdf: &[u8], scale: f32) -> ::image::RgbaImage {
    let preview =
        crate::raster::rasterize(pdf, Some(&serde_json::json!({"scale": scale})), &LIMITS).unwrap();
    ::image::load_from_memory(&preview.pages[0].png).unwrap().to_rgba8()
}

pub(crate) fn near(pixel: [u8; 4], colour: [u8; 4]) -> bool {
    pixel.iter().zip(colour).all(|(&got, want)| got.abs_diff(want) <= 6)
}

fn pixel_at(image: &::image::RgbaImage, scale: f32, (x, y): (f32, f32)) -> [u8; 4] {
    image.get_pixel((x * scale) as u32, (y * scale) as u32).0
}

/// The box's centre shows `colour` and the points 3 points outside each edge's midpoint do not.
#[track_caller]
fn assert_box(
    image: &::image::RgbaImage,
    scale: f32,
    (x, y, width, height): (f32, f32, f32, f32),
    colour: [u8; 4],
) {
    let centre = (x + width / 2.0, y + height / 2.0);
    let pixel = pixel_at(image, scale, centre);
    assert!(near(pixel, colour), "centre {centre:?} is {pixel:?}, not {colour:?}");
    for outside in [
        (x - 3.0, centre.1),
        (x + width + 3.0, centre.1),
        (centre.0, y - 3.0),
        (centre.0, y + height + 3.0),
    ] {
        let pixel = pixel_at(image, scale, outside);
        assert!(!near(pixel, colour), "{outside:?} outside the box is {colour:?}");
    }
}

fn page_id(doc: &Document) -> lopdf::ObjectId {
    doc.get_pages()[&1]
}

fn with_content(doc: &mut Document, content: &[u8]) {
    let contents = doc.add_object(Stream::new(dictionary! {}, content.to_vec()));
    let page = page_id(doc);
    doc.get_dictionary_mut(page).unwrap().set("Contents", contents);
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A PNG written chunk by chunk, for the colour types the `image` encoder cannot write.
/// `header` is the IHDR's bit depth, colour type and interlace method; `rows` the unfiltered
/// scanlines, each led by its filter byte.
fn handmade_png(
    width: u32,
    height: u32,
    header: [u8; 3],
    palette: Option<&[u8]>,
    rows: Vec<u8>,
) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        png.extend((data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(kind);
        png.extend(data);
        let crc = crc32(&png[start..]);
        png.extend(crc.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend(width.to_be_bytes());
    ihdr.extend(height.to_be_bytes());
    ihdr.extend([header[0], header[1], 0, 0, header[2]]);
    chunk(b"IHDR", &ihdr);
    if let Some(palette) = palette {
        chunk(b"PLTE", palette);
    }
    let mut zlib = Stream::new(dictionary! {}, rows);
    zlib.compress().unwrap();
    assert!(zlib.dict.has(b"Filter"), "the scanlines must compress");
    chunk(b"IDAT", &zlib.content);
    chunk(b"IEND", &[]);
    png
}

#[test]
fn image_marks_land_where_rasterize_shows_them() {
    let image = png(8, 8, MAGENTA);
    for (rotation, unit) in [(0, 1.0), (90, 1.0), (180, 1.0), (270, 1.0), (0, 2.0), (90, 2.0)] {
        let marks = [StampMark {
            page: 1,
            x: 40.0,
            y: 30.0,
            width: 60.0,
            height: 60.0,
            content: StampContent::Image(0),
        }];
        let out = stamp(
            &fixture(rotation, unit),
            &StampRequest { images: &[&image], marks: &marks, watermark: None },
            &LIMITS,
        )
        .unwrap();
        assert_box(&shown(&out, 2.0), 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
    }
}

#[test]
fn an_image_keeps_its_proportions_and_transparency() {
    // 40×10 image in a 60×60 box: drawn 60×15, centred, so the box's top and bottom stay
    // page-coloured.
    let wide = png(40, 10, MAGENTA);
    // Top half magenta, bottom half cyan: the image is drawn upright, not mirrored.
    let mut halves = ::image::RgbaImage::from_pixel(8, 8, ::image::Rgba(MAGENTA));
    for (_, y, pixel) in halves.enumerate_pixels_mut() {
        if y >= 4 {
            *pixel = ::image::Rgba([0, 255, 255, 255]);
        }
    }
    let mut upright = Vec::new();
    halves.write_to(&mut std::io::Cursor::new(&mut upright), ::image::ImageFormat::Png).unwrap();
    for rotation in [0, 90, 180, 270] {
        let out = stamp_images(
            &fixture(rotation, 1.0),
            &[&wide],
            &[image_mark(40.0, 30.0, 60.0, 60.0, 0)],
        );
        let image = shown(&out, 2.0);
        assert!(near(pixel_at(&image, 2.0, (70.0, 60.0)), MAGENTA));
        assert!(!near(pixel_at(&image, 2.0, (70.0, 35.0)), MAGENTA));
        assert!(!near(pixel_at(&image, 2.0, (70.0, 85.0)), MAGENTA));
        assert_box(&image, 2.0, (40.0, 52.5, 60.0, 15.0), MAGENTA);

        let out = stamp_images(
            &fixture(rotation, 1.0),
            &[&upright],
            &[image_mark(40.0, 30.0, 60.0, 60.0, 0)],
        );
        let image = shown(&out, 2.0);
        assert!(near(pixel_at(&image, 2.0, (55.0, 45.0)), MAGENTA), "rotation {rotation}");
        assert!(
            near(pixel_at(&image, 2.0, (55.0, 75.0)), [0, 255, 255, 255]),
            "rotation {rotation}"
        );
    }

    let clear = png(8, 8, [255, 0, 255, 0]);
    let out = stamp_images(&fixture(0, 1.0), &[&clear], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
    assert!(shown(&out, 2.0) == shown(&fixture(0, 1.0), 2.0), "a clear image changed pixels");
}

#[test]
fn marks_ignore_the_page_graphics_state() {
    let pdf =
        build(0, 1.0, |doc, _| with_content(doc, b"q 3 0 0 3 50 50 cm 0 0 1 rg 0 0 5 5 re f"));
    let image = png(8, 8, MAGENTA);
    let out = stamp_images(&pdf, &[&image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
    assert_box(&shown(&out, 2.0), 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
}

#[test]
fn marks_ignore_content_that_leaves_a_save_open() {
    let image = png(8, 8, MAGENTA);
    let split = |doc: &mut Document| {
        let first = doc.add_object(Stream::new(dictionary! {}, b"3 0 0 3 0 0 cm q".to_vec()));
        let second = doc.add_object(Stream::new(dictionary! {}, b"q 0 0 1 rg".to_vec()));
        let page = page_id(doc);
        doc.get_dictionary_mut(page)
            .unwrap()
            .set("Contents", vec![Object::Reference(first), Object::Reference(second)]);
    };
    let pdfs = [
        build(0, 1.0, |doc, _| with_content(doc, b"3 0 0 3 0 0 cm q")),
        build(0, 1.0, |doc, _| with_content(doc, b"3 0 0 3 0 0 cm q q 2 0 0 2 0 0 cm")),
        build(0, 1.0, |doc, _| with_content(doc, b"q Q 3 0 0 3 0 0 cm q")),
        build(90, 1.0, |doc, _| split(doc)),
    ];
    for pdf in pdfs {
        let out = stamp_images(&pdf, &[&image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
        assert_box(&shown(&out, 2.0), 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
    }
}

#[test]
fn refuses_page_content_it_cannot_read() {
    let image = png(8, 8, MAGENTA);
    let garbled = Stream::new(dictionary! { "Filter" => "NoSuchDecode" }, b"q".to_vec());
    let pdfs = [
        build(0, 1.0, |doc, _| with_content(doc, b"0 0 1 rg ] 10 10 5 5 re f")),
        // A `Q` with nothing of the page's to restore would restore the stamp's own save, and
        // the page would no longer draw as its preview.
        build(0, 1.0, |doc, _| with_content(doc, b"q Q Q 3 0 0 3 0 0 cm q")),
        build(0, 1.0, move |doc, _| {
            let contents = doc.add_object(garbled);
            let page = page_id(doc);
            doc.get_dictionary_mut(page).unwrap().set("Contents", contents);
        }),
        build(0, 1.0, |doc, _| {
            with_content(doc, &b"n\n".repeat(crate::page_paint::MAX_CONTENT_OPERATORS + 1))
        }),
    ];
    for pdf in pdfs {
        assert_eq!(
            stamp(
                &pdf,
                &StampRequest {
                    images: &[&image],
                    marks: &[image_mark(40.0, 30.0, 60.0, 60.0, 0)],
                    watermark: None
                },
                &LIMITS
            ),
            Err(StampError::UnsupportedPage)
        );
    }
}

#[test]
fn marks_follow_inherited_page_attributes() {
    let pdf = build(0, 1.0, |doc, _| {
        let page = page_id(doc);
        let parent = doc.get_dictionary(page).unwrap().get(b"Parent").unwrap().as_reference();
        let parent = parent.unwrap();
        let green = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 260.into(), 200.into()],
            },
            b"0 0.6 0 rg 150 10 40 40 re f".to_vec(),
        ));
        let pages = doc.get_dictionary_mut(parent).unwrap();
        pages.set("MediaBox", vec![0.into(), 0.into(), 260.into(), 200.into()]);
        pages.set("Rotate", 90);
        pages.set("Resources", dictionary! { "XObject" => dictionary! { "Fm0" => green } });
        let page_dict = doc.get_dictionary_mut(page).unwrap();
        for key in [b"MediaBox".as_slice(), b"CropBox", b"Rotate", b"UserUnit", b"Resources"] {
            page_dict.remove(key);
        }
        with_content(doc, b"/Fm0 Do");
    });
    let image = png(8, 8, MAGENTA);
    let out = stamp_images(&pdf, &[&image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
    let shown = shown(&out, 2.0);
    assert_eq!(shown.dimensions(), (400, 520), "the page is drawn turned");
    assert_box(&shown, 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
    // The page's own content still finds its inherited resources.
    assert_box(&shown, 2.0, (10.0, 150.0, 40.0, 40.0), [0, 153, 0, 255]);
}

#[test]
fn marks_follow_a_shifted_media_box() {
    let pdf = build(0, 1.0, |doc, _| {
        let page = page_id(doc);
        let page = doc.get_dictionary_mut(page).unwrap();
        page.set("MediaBox", vec![100.into(), 50.into(), 360.into(), 250.into()]);
        page.remove(b"CropBox");
    });
    let image = png(8, 8, MAGENTA);
    let out = stamp_images(&pdf, &[&image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
    let shown = shown(&out, 2.0);
    assert_eq!(shown.dimensions(), (520, 400));
    assert_box(&shown, 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
}

#[test]
fn stamping_twice_keeps_both_marks() {
    let image = png(8, 8, MAGENTA);
    let once = stamp_images(&fixture(0, 1.0), &[&image], &[image_mark(20.0, 20.0, 60.0, 60.0, 0)]);
    let twice = stamp_images(&once, &[&image], &[image_mark(120.0, 20.0, 60.0, 60.0, 0)]);
    let shown = shown(&twice, 2.0);
    assert_box(&shown, 2.0, (20.0, 20.0, 60.0, 60.0), MAGENTA);
    assert_box(&shown, 2.0, (120.0, 20.0, 60.0, 60.0), MAGENTA);
}

#[test]
fn embeds_every_png_colour_type() {
    let (width, height) = (16, 16);
    // Palette: index 1 is the colour shown, index 0 is never used.
    let rows = (0..height).flat_map(|_| std::iter::once(0).chain([1; 16])).collect();
    let palette = handmade_png(width, height, [8, 3, 0], Some(&[255, 255, 0, 0, 160, 0]), rows);

    let deep = ::image::ImageBuffer::<::image::Rgb<u16>, _>::from_pixel(
        width,
        height,
        ::image::Rgb([0, 128 * 257, 255 * 257]),
    );
    let mut deep_rgb = Vec::new();
    deep.write_to(&mut std::io::Cursor::new(&mut deep_rgb), ::image::ImageFormat::Png).unwrap();

    let grey = ::image::ImageBuffer::<::image::LumaA<u8>, _>::from_pixel(
        width,
        height,
        ::image::LumaA([0, 128]),
    );
    let mut grey_alpha = Vec::new();
    grey.write_to(&mut std::io::Cursor::new(&mut grey_alpha), ::image::ImageFormat::Png).unwrap();

    // Adam7: the seven passes as (x start, y start, x step, y step).
    let mut rows = Vec::new();
    for (x0, y0, dx, dy) in [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ] {
        let columns = (width - x0).div_ceil(dx);
        let lines = (height - y0).div_ceil(dy);
        let scanline = std::iter::once(0).chain([200, 100, 0].repeat(columns as usize));
        rows.extend(scanline.cycle().take(lines as usize * (1 + 3 * columns as usize)));
    }
    let interlaced = handmade_png(width, height, [8, 2, 1], None, rows);

    for (png, colour) in [
        (palette, [0, 160, 0, 255]),
        (deep_rgb, [0, 128, 255, 255]),
        (grey_alpha, [127, 127, 127, 255]),
        (interlaced, [200, 100, 0, 255]),
    ] {
        assert!(::image::load_from_memory(&png).is_ok(), "the fixture must be a valid PNG");
        let out = stamp_images(&fixture(0, 1.0), &[&png], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
        assert_box(&shown(&out, 2.0), 2.0, (40.0, 30.0, 60.0, 60.0), colour);
    }
}

#[test]
fn refuses_images_outside_the_limits() {
    let with = |images: &[&[u8]], limits: &Limits| {
        stamp(
            &fixture(0, 1.0),
            &StampRequest {
                images,
                marks: &[image_mark(40.0, 30.0, 60.0, 60.0, 0)],
                watermark: None,
            },
            limits,
        )
    };

    let mut jpeg = Vec::new();
    ::image::RgbImage::from_pixel(8, 8, ::image::Rgb([255, 0, 255]))
        .write_to(&mut std::io::Cursor::new(&mut jpeg), ::image::ImageFormat::Jpeg)
        .unwrap();
    assert_eq!(with(&[&jpeg], &LIMITS), Err(StampError::InvalidImage));

    // A valid PNG followed by enough bytes to pass 128 KiB.
    let mut heavy = png(8, 8, MAGENTA);
    heavy.resize(129 * 1024, 0);
    assert_eq!(with(&[&heavy], &LIMITS), Err(StampError::InvalidImage));
    let mut at_limit = png(8, 8, MAGENTA);
    at_limit.resize(MAX_STAMP_IMAGE_BYTES, 0);
    assert!(with(&[&at_limit], &LIMITS).is_ok());

    assert_eq!(with(&[&png(1001, 1000, MAGENTA)], &LIMITS), Err(StampError::InvalidImage));
    let square = png(1000, 1000, MAGENTA);
    assert!(with(&[&square], &LIMITS).is_ok());
    let few_pixels = Limits { maximum_pixels: 1_500_000, ..LIMITS };
    assert_eq!(with(&[&square, &square], &few_pixels), Err(StampError::LimitExceeded));
    // An image no mark uses still counts.
    assert_eq!(with(&[&square, &jpeg], &LIMITS), Err(StampError::InvalidImage));

    let small = png(8, 8, MAGENTA);
    let many = vec![small.as_slice(); MAX_STAMP_IMAGES + 1];
    assert_eq!(with(&many, &LIMITS), Err(StampError::LimitExceeded));
    assert!(with(&many[..MAX_STAMP_IMAGES], &LIMITS).is_ok());
}

#[test]
fn the_stamped_pdf_is_still_stampable_and_mergeable() {
    let image = png(8, 8, MAGENTA);
    for rotation in [0, 90] {
        let pdf = fixture(rotation, 1.0);
        let out = stamp_images(&pdf, &[&image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
        let document = crate::merge::load(&out).unwrap();
        assert_eq!(document.get_pages().len(), crate::merge::load(&pdf).unwrap().get_pages().len());
        assert!(crate::merge::merge_pdf_slices(&[&out, &out], &LIMITS).is_ok());
        assert!(
            stamp(
                &out,
                &StampRequest {
                    images: &[&image],
                    marks: &[image_mark(1.0, 1.0, 9.0, 9.0, 0)],
                    watermark: None
                },
                &LIMITS
            )
            .is_ok()
        );
    }
}

/// Every string shown by the document's form XObjects, in object order.
fn page_text(pdf: &[u8]) -> String {
    let document = Document::load_mem(pdf).unwrap();
    let mut text = String::new();
    for object in document.objects.values() {
        let Object::Stream(stream) = object else { continue };
        if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form".as_slice()) {
            continue;
        }
        let data = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
        for operation in lopdf::content::Content::decode(&data).unwrap().operations {
            if operation.operator == "Tj"
                && let Some(Object::String(bytes, _)) = operation.operands.first()
            {
                text.extend(bytes.iter().map(|&byte| byte as char));
            }
        }
    }
    text
}

fn text_mark(x: f32, y: f32, width: f32, height: f32, text: &str) -> StampMark {
    StampMark { page: 1, x, y, width, height, content: StampContent::Text(text.into()) }
}

#[test]
fn text_marks_follow_the_rules_seal_uses() {
    let text = |value: &str, width, height| {
        stamp(
            &fixture(0, 1.0),
            &StampRequest {
                images: &[],
                watermark: None,
                marks: &[text_mark(20.0, 20.0, width, height, value)],
            },
            &LIMITS,
        )
    };

    let out = text("Ana Ruiz", 180.0, 40.0).unwrap();
    assert!(page_text(&out).contains("Ana Ruiz"));
    assert!(text("Ana", 44.0, 20.0).is_ok());
    assert!(text(&"a".repeat(25), 200.0, 40.0).is_ok());
    assert_eq!(text("Ana Ruiz", 43.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text("Ana Ruiz", 180.0, 19.0), Err(StampError::InvalidMark));
    assert_eq!(text("", 180.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text(" Ana", 180.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text("安娜", 180.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text(&"a".repeat(65), 500.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text("A long legal name", 60.0, 40.0), Err(StampError::InvalidMark));
}

/// The bounding box (min x, min y, max x, max y), in points, of the dark text pixels inside
/// the box.
fn dark_extent(
    image: &::image::RgbaImage,
    scale: f32,
    (x, y, width, height): (f32, f32, f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    let mut extent: Option<(f32, f32, f32, f32)> = None;
    for py in (y * scale) as u32..((y + height) * scale) as u32 {
        for px in (x * scale) as u32..((x + width) * scale) as u32 {
            let [r, g, b, _] = image.get_pixel(px, py).0;
            if r < 120 && g < 130 && b < 160 && b > r {
                let (fx, fy) = (px as f32 / scale, py as f32 / scale);
                extent = Some(match extent {
                    None => (fx, fy, fx, fy),
                    Some((a, b, c, d)) => (a.min(fx), b.min(fy), c.max(fx), d.max(fy)),
                });
            }
        }
    }
    extent
}

#[test]
fn text_reads_upright_on_a_rotated_page() {
    let bounds = (10.0, 20.0, 150.0, 40.0);
    for rotation in [0, 90, 180, 270] {
        let out = stamp(
            &fixture(rotation, 1.0),
            &StampRequest {
                images: &[],
                watermark: None,
                marks: &[text_mark(bounds.0, bounds.1, bounds.2, bounds.3, "Ana Ruiz")],
            },
            &LIMITS,
        )
        .unwrap();
        let (left, top, right, bottom) =
            dark_extent(&shown(&out, 4.0), 4.0, bounds).expect("text drawn");
        assert!(right - left > 2.0 * (bottom - top), "rotation {rotation}: text is not upright");
        assert!(left >= bounds.0 && right <= bounds.0 + bounds.2, "rotation {rotation}");
        assert!(top >= bounds.1 && bottom <= bounds.1 + bounds.3, "rotation {rotation}");
    }
}

fn two_pages_with_a_black_square() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let parent = doc.new_object_id();
    let mut kids = Vec::new();
    for _ in 0..2 {
        let contents =
            doc.add_object(Stream::new(dictionary! {}, b"0 0 0 rg 100 70 60 60 re f".to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => parent, "Contents" => contents,
            "MediaBox" => vec![0.into(), 0.into(), 260.into(), 200.into()],
        });
        kids.push(Object::Reference(page));
    }
    doc.set_object(parent, dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 2 });
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn shown_page(pdf: &[u8], page: usize, scale: f32) -> ::image::RgbaImage {
    let preview =
        crate::raster::rasterize(pdf, Some(&serde_json::json!({"scale": scale})), &LIMITS).unwrap();
    ::image::load_from_memory(&preview.pages[page].png).unwrap().to_rgba8()
}

#[test]
fn a_watermark_crosses_every_page_and_stays_see_through() {
    let pdf = two_pages_with_a_black_square();
    let out =
        stamp(&pdf, &StampRequest { images: &[], marks: &[], watermark: Some("VOIDED") }, &LIMITS)
            .unwrap();
    let plain = stamp(
        &fixture(0, 1.0),
        &StampRequest { images: &[], marks: &[], watermark: Some("VOIDED") },
        &LIMITS,
    )
    .unwrap();
    let plain = shown(&plain, 2.0);
    let (width, height) = (260.0 * 2.0, 200.0 * 2.0);
    let reddish = |pixel: &::image::Rgba<u8>| pixel[0] as i32 > pixel[1] as i32 + 40;

    for page in 0..2 {
        let image = shown_page(&out, page, 2.0);
        assert_eq!(image.dimensions(), (width as u32, height as u32));
        let centre = (
            width as u32 / 2 - 80..width as u32 / 2 + 80,
            height as u32 / 2 - 60..height as u32 / 2 + 60,
        );
        let near_centre = centre
            .1
            .clone()
            .flat_map(|y| centre.0.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| reddish(image.get_pixel(x, y)))
            .count();
        assert!(near_centre > 40, "page {page}: no label near the centre");
        let (corner_x, corner_y) = ((width * 0.1) as u32, (height * 0.1) as u32);
        for (x0, y0) in [(0, 0), (width as u32 - corner_x, height as u32 - corner_y)] {
            for y in y0..y0 + corner_y {
                for x in x0..x0 + corner_x {
                    assert!(!reddish(image.get_pixel(x, y)), "page {page}: label in a corner");
                }
            }
        }
        // Over the black square the label is darker than over white: it is translucent.
        let mut compared = 0;
        for y in 140..260 {
            for x in 200..320 {
                let over_black = image.get_pixel(x, y).0;
                let over_white = plain.get_pixel(x, y).0;
                if over_black[0] > 25 && over_black[0] > over_black[1] + 20 {
                    assert!(over_black[0] < over_white[0] - 100, "page {page}: label is opaque");
                    compared += 1;
                }
            }
        }
        assert!(compared > 20, "page {page}: no label pixels over the square");
    }

    let document = crate::merge::load(&out).unwrap();
    assert_eq!(document.get_pages().len(), 2);
    assert!(crate::merge::merge_pdf_slices(&[&out, &out], &LIMITS).is_ok());
}

#[test]
fn stamps_pdfs_other_tools_made() {
    for (name, bytes) in [
        ("chrome", &include_bytes!("../../../../spec/fixtures/stamp/chrome.pdf")[..]),
        ("reportlab", &include_bytes!("../../../../spec/fixtures/stamp/reportlab.pdf")[..]),
    ] {
        let image = png(60, 60, MAGENTA);
        let marks = [StampMark {
            page: 1,
            x: 40.0,
            y: 30.0,
            width: 60.0,
            height: 60.0,
            content: StampContent::Image(0),
        }];
        let out = stamp(
            bytes,
            &StampRequest { images: &[&image], marks: &marks, watermark: Some("VOIDED") },
            &LIMITS,
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_box(&shown(&out, 2.0), 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
        assert_eq!(
            lopdf::Document::load_mem(&out).unwrap().get_pages().len(),
            lopdf::Document::load_mem(bytes).unwrap().get_pages().len(),
            "{name}"
        );
    }
}

#[test]
fn refuses_a_watermark_label_outside_the_rules() {
    for label in ["", &"A".repeat(25), "作废", " VOID", "VOID "] {
        assert_eq!(
            stamp(
                &fixture(0, 1.0),
                &StampRequest { images: &[], marks: &[], watermark: Some(label) },
                &LIMITS
            ),
            Err(StampError::InvalidWatermark),
            "{label:?}"
        );
    }
    let longest = "A".repeat(MAX_WATERMARK_CHARS);
    assert!(
        stamp(
            &fixture(0, 1.0),
            &StampRequest { images: &[], marks: &[], watermark: Some(&longest) },
            &LIMITS
        )
        .is_ok()
    );
}

#[test]
fn the_stamp_drawing_is_marked_as_an_artifact() {
    let image = png(8, 8, MAGENTA);
    let out = stamp_images(&fixture(0, 1.0), &[&image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
    let document = Document::load_mem(&out).unwrap();
    let content = String::from_utf8(document.get_page_content(page_id(&document))).unwrap();
    let begin = content.find("/Artifact BMC").expect("marked content begins");
    let draw = content.find(" Do Q").expect("a form is drawn");
    let end = content.rfind("EMC").expect("marked content ends");
    assert!(begin < draw && draw < end);
}

#[test]
fn only_translucent_images_get_a_soft_mask() {
    let masks = |image: &[u8]| {
        let out =
            stamp_images(&fixture(0, 1.0), &[image], &[image_mark(40.0, 30.0, 60.0, 60.0, 0)]);
        let document = Document::load_mem(&out).unwrap();
        document
            .objects
            .values()
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| stream.dict.has(b"SMask"))
            .count()
    };
    assert_eq!(masks(&png(8, 8, MAGENTA)), 0);
    assert_eq!(masks(&png(8, 8, [255, 0, 255, 254])), 1);
}

#[test]
fn runs_stamp_from_a_json_request() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use crate::error::ErrorKind;
    use crate::job::run;
    use crate::operation::Operation;

    let body = json!({"version": 1, "pdf": STANDARD.encode(fixture(0, 1.0)), "images": [STANDARD.encode(png(8, 8, MAGENTA))],
        "marks": [{"page": 1, "x": 40, "y": 30, "width": 60, "height": 60, "image": 0}], "watermark": {"label": "VOIDED"}});
    let out = run(Operation::Stamp, body.to_string().as_bytes(), &LIMITS, None).unwrap();
    assert!(out.starts_with(b"%PDF-"));

    let refused = |body: Value| {
        run(Operation::Stamp, body.to_string().as_bytes(), &LIMITS, None).unwrap_err()
    };
    let pdf = STANDARD.encode(fixture(0, 1.0));
    for bad in [
        json!({"version": 1, "pdf": pdf}),
        json!({"version": 1, "pdf": pdf, "marks": [{"page": 1, "x": 1, "y": 1, "width": 50, "height": 20}]}),
        json!({"version": 1, "pdf": pdf, "marks": [{"page": 1, "x": 1, "y": 1, "width": 50, "height": 20, "image": 0, "text": "a"}]}),
        json!({"version": 1, "pdf": pdf, "marks": [{"page": 1, "x": 1, "y": 1, "width": 50, "height": 20, "text": "a", "color": "red"}]}),
        json!({"version": 1, "pdf": pdf, "watermark": {"label": "VOIDED", "angle": 10}}),
        json!({"version": 1, "pdf": pdf, "marks": "none"}),
    ] {
        assert_eq!(refused(bad).kind, ErrorKind::Request);
    }
    let signed = refused(
        json!({"version": 1, "pdf": STANDARD.encode(signed_fixture()), "watermark": {"label": "VOIDED"}}),
    );
    assert_eq!((signed.kind, signed.code), (ErrorKind::Document, Some("pdf_already_signed")));
    let form = refused(
        json!({"version": 1, "pdf": STANDARD.encode(form_fixture()), "watermark": {"label": "VOIDED"}}),
    );
    assert_eq!(form.code, Some("pdf_has_form_fields"));
}

#[test]
fn stamp_has_a_path_and_a_name() {
    use crate::operation::Operation;

    assert_eq!(Operation::from_path("/v1/stamp"), Some(Operation::Stamp));
    assert_eq!(Operation::from_code(13), Some(Operation::Stamp));
    assert_eq!(Operation::Stamp.content_type(), "application/pdf");
    assert!(Operation::ALL.contains(&Operation::Stamp));
}
