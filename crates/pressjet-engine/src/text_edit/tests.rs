use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use serde_json::{Value, json};

use super::{edit_text, read_text};
use crate::{Limits, generate};

const HELVETICA: &str = "/F1 12 Tf ";

/// A PDF whose pages have this content, with Helvetica as `F1` and Helvetica Bold as `F2`.
struct Pdf {
    document: Document,
    pages: Vec<ObjectId>,
    resources: ObjectId,
}

impl Pdf {
    fn new(contents: &[&str]) -> Pdf {
        let mut document = Document::with_version("1.5");
        let font = |name: &str| {
            dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name,
                "Encoding" => "WinAnsiEncoding",
            }
        };
        let fonts = dictionary! {
            "F1" => document.add_object(font("Helvetica")),
            "F2" => document.add_object(font("Helvetica-Bold")),
        };
        let resources = document.add_object(dictionary! { "Font" => fonts });
        let root = document.new_object_id();
        let pages: Vec<ObjectId> = contents
            .iter()
            .map(|content| {
                let content = content.as_bytes().to_vec();
                let content = document.add_object(Stream::new(Dictionary::new(), content));
                document.add_object(dictionary! {
                    "Type" => "Page", "Parent" => root, "Contents" => content,
                    "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                    "Resources" => resources,
                })
            })
            .collect();
        let kids: Vec<Object> = pages.iter().map(|page| (*page).into()).collect();
        document.set_object(
            root,
            dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids },
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
        document.trailer.set("Root", catalog);
        Pdf { document, pages, resources }
    }

    fn resource(&mut self, kind: &str, name: &str, value: impl Into<Object>) {
        let resources = self.document.get_dictionary_mut(self.resources).unwrap();
        if !resources.has(kind.as_bytes()) {
            resources.set(kind, Dictionary::new());
        }
        resources.get_mut(kind.as_bytes()).unwrap().as_dict_mut().unwrap().set(name, value);
    }

    fn form(&mut self, name: &str, content: &str) -> ObjectId {
        let form = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                "Resources" => self.resources,
            },
            content.as_bytes().to_vec(),
        );
        let id = self.document.add_object(form);
        self.resource("XObject", name, id);
        id
    }

    fn page(&mut self, index: usize) -> &mut Dictionary {
        self.document.get_dictionary_mut(self.pages[index]).unwrap()
    }

    fn save(mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.document.save_to(&mut bytes).unwrap();
        bytes
    }
}

fn page(content: &str) -> Vec<u8> {
    Pdf::new(&[content]).save()
}

fn change(pdf: &[u8], edit: Value) -> Result<Vec<u8>, String> {
    edit_text(pdf, Some(&json!([edit])), None, &Limits::default())
}

fn swap(pdf: &[u8], find: &str, replace: &str) -> Vec<u8> {
    change(pdf, json!({ "page": 1, "find": find, "replace": replace })).unwrap()
}

fn read(pdf: &[u8]) -> Value {
    read_text(pdf, None, &Limits::default()).unwrap()
}

/// Each line of a page as text and its left and right ends.
fn lines(pdf: &[u8], page: usize) -> Vec<(String, f64, f64)> {
    read(pdf)["pages"][page - 1]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|block| block["lines"].as_array().unwrap())
        .map(|line| {
            let x = line["x"].as_f64().unwrap();
            let text = line["text"].as_str().unwrap().to_owned();
            (text, x, x + line["width"].as_f64().unwrap())
        })
        .collect()
}

fn texts(pdf: &[u8], page: usize) -> Vec<String> {
    lines(pdf, page).into_iter().map(|(text, ..)| text).collect()
}

fn blocks(pdf: &[u8]) -> Vec<String> {
    let read = read(pdf);
    let blocks = read["pages"][0]["blocks"].as_array().unwrap();
    blocks.iter().map(|block| block["text"].as_str().unwrap().to_owned()).collect()
}

fn content(pdf: &[u8], page: u32) -> String {
    let document = Document::load_mem(pdf).unwrap();
    let id = document.get_pages()[&page];
    String::from_utf8_lossy(&document.get_page_content(id)).into_owned()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.03
}

#[test]
fn a_word_changes_and_the_rest_of_the_line_follows() {
    let pdf = page(&format!(
        "BT {HELVETICA}72 700 Td (Invoice for Acme Corp, due today) Tj 0 -40 Td (Other) Tj ET"
    ));
    let edited = swap(&pdf, "Acme Corp", "Wonderful Widgets");
    assert_eq!(texts(&edited, 1), ["Invoice for Wonderful Widgets, due today", "Other"]);
    let (before, after) = (lines(&pdf, 1), lines(&edited, 1));
    assert!(near(before[0].1, after[0].1));
    assert!(after[0].2 > before[0].2);
    assert_eq!(before[1], after[1]);
    // The same text set from the start takes the same room.
    let direct =
        page(&format!("BT {HELVETICA}72 700 Td (Invoice for Wonderful Widgets, due today) Tj ET"));
    assert!(near(lines(&direct, 1)[0].2, after[0].2));
}

#[test]
fn everything_but_the_text_object_keeps_its_bytes() {
    let around = "q 1 0 0 rg 10 10 5 5 re f Q % note\nBI /W 1 /H 1 /BPC 8 /CS /G ID ) EI\n";
    let pdf = page(&format!(
        "{around}BT {HELVETICA}72 700 Td (One) Tj ET\nBT {HELVETICA}72 600 Td (Two) Tj ET\n{around}"
    ));
    let edited = content(&swap(&pdf, "Two", "Three"), 1);
    assert!(edited.starts_with(&format!("{around}BT {HELVETICA}72 700 Td (One) Tj ET\nBT ")));
    assert!(edited.trim_end().ends_with(around.trim_end()), "{edited}");
}

#[test]
fn the_old_text_leaves_the_file() {
    let pdf = page(&format!("BT {HELVETICA}72 700 Td (Secret) Tj ET"));
    let edited = Document::load_mem(&swap(&pdf, "Secret", "Public")).unwrap();
    for object in edited.objects.values() {
        if let Ok(stream) = object.as_stream() {
            let data = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
            let data = String::from_utf8_lossy(&data).into_owned();
            assert!(!data.contains("Secret") && !data.contains("536563726574"), "{data}");
        }
    }
}

#[test]
fn amounts_stay_aligned_to_the_right() {
    // 12-point Helvetica digits are 6.672 wide, periods and commas 3.336, the dollar 6.672.
    let amount = |text: &str, y: i32| {
        let width: f64 = text.chars().map(|c| if ".,".contains(c) { 3.336 } else { 6.672 }).sum();
        format!("BT {HELVETICA}{} {y} Td ({text}) Tj ET\n", 500.0 - width)
    };
    let row = |label: &str, y: i32| format!("BT {HELVETICA}72 {y} Td ({label}) Tj ET\n");
    let pdf = page(
        &[
            row("Design", 700),
            amount("$90.00", 700),
            row("Development", 680),
            amount("$1,250.00", 680),
            row("Total", 660),
            amount("$1,340.00", 660),
        ]
        .concat(),
    );
    let edited = swap(&pdf, "$90.00", "$10,090.00");
    let changed = lines(&edited, 1).into_iter().find(|line| line.0 == "$10,090.00").unwrap();
    assert!(near(changed.2, 500.0), "{changed:?}");

    let edit = json!({ "page": 1, "find": "$90.00", "replace": "$1.00", "align": "left" });
    let edited = change(&pdf, edit).unwrap();
    let changed = lines(&edited, 1).into_iter().find(|line| line.0 == "$1.00").unwrap();
    assert!(near(changed.1, 500.0 - 5.0 * 6.672 - 3.336), "{changed:?}");
}

#[test]
fn centered_titles_stay_centered() {
    let direct = "BT /F2 20 Tf 1 0 0 1 250 700 Tm (Agreement) Tj ET\n";
    let pdf = page(direct);
    let [(_, from, to)] = lines(&pdf, 1).try_into().unwrap();
    let pdf = page(&direct.replace("250", &format!("{}", 306.0 - (to - from) / 2.0)));
    assert_eq!(read(&pdf)["pages"][0]["blocks"][0]["align"], "center");
    let [(text, from, to)] =
        lines(&swap(&pdf, "Agreement", "Service Agreement"), 1).try_into().unwrap();
    assert_eq!(text, "Service Agreement");
    assert!(near((from + to) / 2.0, 306.0));
}

const PARAGRAPH: &str = "BT /F1 12 Tf 14 TL 72 700 Td \
    (The supplier will deliver the goods to the address of) Tj T* \
    (the customer within thirty days of the order, and the) Tj T* \
    (customer will pay each invoice within fifteen days of) Tj T* \
    (its date.) Tj ET\n";

#[test]
fn a_page_number_keeps_its_place_at_the_margin() {
    // The number ends as far from the right edge as the text starts from the left one.
    let pdf = page(
        "BT /F2 10 Tf 72 700 Td (Some text) Tj ET BT /F2 10 Tf 489.42 40 Td (PAGE 1 / 2) Tj ET",
    );
    let before = lines(&pdf, 1);
    let after = lines(&swap(&pdf, "PAGE", "SHEET"), 1);
    assert_eq!(after[1].0, "SHEET 1 / 2");
    assert!(near(after[1].2, before[1].2), "{before:?} {after:?}");
    assert!(after[1].1 < before[1].1 - 3.0, "{before:?} {after:?}");
}

#[test]
fn paragraphs_wrap_again() {
    let pdf = page(PARAGRAPH);
    let whole = "The supplier will deliver the goods to the address of the customer within thirty \
                 days of the order, and the customer will pay each invoice within fifteen days of \
                 its date.";
    assert_eq!(blocks(&pdf), [whole]);
    let widest = lines(&pdf, 1).iter().map(|line| line.2).fold(0.0, f64::max);

    let edited = swap(&pdf, "thirty days", "one hundred and twenty calendar days");
    let wanted = whole.replace("thirty days", "one hundred and twenty calendar days");
    assert_eq!(blocks(&edited), [wanted.as_str()]);
    let after = lines(&edited, 1);
    assert_eq!(after[0], lines(&pdf, 1)[0]);
    assert!(after.iter().all(|line| line.2 <= widest + 0.5 && near(line.1, 72.0)), "{after:?}");

    let shorter = swap(&pdf, "within thirty days of the order, and the customer", "and");
    assert_eq!(texts(&shorter, 1).len(), 3);
    assert_eq!(
        blocks(&shorter),
        [whole.replace("within thirty days of the order, and the customer", "and")]
    );
}

#[test]
fn justified_lines_fill_their_column_again() {
    // Word spacing stretches each line, by another amount each, to 300 points.
    let set = |lines: &[&str]| {
        let mut content = String::from("BT /F1 12 Tf 15 TL 72 700 Td\n");
        for (index, line) in lines.iter().enumerate() {
            let probe = page(&format!("BT /F1 12 Tf 72 700 Td ({line}) Tj ET"));
            let [(_, from, to)] = self::lines(&probe, 1).try_into().unwrap();
            let gaps = line.matches(' ').count() as f64;
            let last = index + 1 == lines.len();
            let spacing = if last { 0.0 } else { (300.0 - (to - from)) / gaps };
            content.push_str(&format!("{spacing} Tw ({line}) Tj T*\n"));
        }
        page(&(content + "ET"))
    };
    let pdf = set(&[
        "The supplier will deliver the goods to the address",
        "of the customer within thirty days of the order, and",
        "the customer will pay each invoice within fifteen",
        "days of its date.",
    ]);
    assert_eq!(read(&pdf)["pages"][0]["blocks"][0]["align"], "justify");
    let edited = swap(&pdf, "thirty", "one hundred");
    let after = lines(&edited, 1);
    assert_eq!(blocks(&edited).len(), 1);
    let (last, full) = after.split_last().unwrap();
    assert!(full.iter().all(|line| near(line.1, 72.0) && near(line.2, 372.0)), "{after:?}");
    assert!(last.2 < 360.0);
}

#[test]
fn an_address_is_not_a_paragraph() {
    let pdf = page(
        "BT /F1 12 Tf 14 TL 72 700 Td (Wonderful Widgets Limited) Tj T* (400 Harbor Street) Tj \
         T* (Wilmington) Tj 0 -60 Td (a note that goes on to) Tj T* (the next line) Tj ET",
    );
    assert_eq!(
        blocks(&pdf),
        [
            "Wonderful Widgets Limited",
            "400 Harbor Street",
            "Wilmington",
            "a note that goes on to the next line",
        ]
    );
    let edited = swap(&pdf, "Wonderful Widgets Limited", "Acme");
    assert_eq!(texts(&edited, 1)[..3], ["Acme", "400 Harbor Street", "Wilmington"]);
}

#[test]
fn text_over_other_text_is_read_on_its_own() {
    let pdf = page(&format!(
        "BT {HELVETICA}72 700 Td (Northern) Tj ET BT /F1 8 Tf 74 703 Td (Quarterly) Tj ET \
         BT {HELVETICA}72 600 Td (E = mc) Tj ET BT /F1 7 Tf 111.4 604 Td (2) Tj ET"
    ));
    assert_eq!(texts(&pdf, 1), ["Quarterly", "Northern", "E = mc2"]);
}

#[test]
fn paragraphs_grow_only_where_the_page_is_empty() {
    let long = "its date, by bank transfer and in the currency that the order states";
    let free = swap(&page(PARAGRAPH), "its date", long);
    assert_eq!(texts(&free, 1).len(), 5);

    let full = page(&format!("{PARAGRAPH}BT {HELVETICA}72 644 Td (Signed) Tj ET"));
    let error = change(&full, json!({ "page": 1, "find": "its date", "replace": long }));
    let error = error.unwrap_err();
    assert_eq!(error, "The new text needs 1 more line and there is no room below it at /edits/0");
}

#[test]
fn text_in_a_table_cell_must_fit() {
    let pdf = page(&format!(
        "70 690 100 20 re S 170 690 100 20 re S 70 670 100 20 re S 170 670 100 20 re S\n\
         BT {HELVETICA}74 696 Td (Name) Tj 100 0 Td (City) Tj -100 -20 Td (Ana) Tj \
         100 0 Td (Lima) Tj ET"
    ));
    assert_eq!(texts(&swap(&pdf, "Ana", "Ana Maria"), 1), ["Name", "City", "Ana Maria", "Lima"]);
    let edit = json!({ "page": 1, "find": "Ana", "replace": "Ana Maria Fernandez de la Torre" });
    let error = change(&pdf, edit).unwrap_err();
    assert!(error.contains("room"), "{error}");
}

#[test]
fn repeated_text_needs_a_choice() {
    let pdf = page(&format!("BT {HELVETICA}72 700 Td (red and red) Tj 0 -50 Td (red) Tj ET"));
    let edit = |more: Value| {
        let mut edit = json!({ "page": 1, "find": "red", "replace": "blue" });
        edit.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        change(&pdf, edit).map(|pdf| texts(&pdf, 1))
    };
    assert_eq!(
        edit(json!({})).unwrap_err(),
        "The text is on page 1 3 times: send \"occurrence\", \"all\" or a longer \"find\" at \
         /edits/0"
    );
    assert_eq!(edit(json!({ "occurrence": 2 })).unwrap(), ["red and blue", "red"]);
    assert_eq!(edit(json!({ "all": true })).unwrap(), ["blue and blue", "blue"]);
    assert_eq!(edit(json!({ "block": 1 })).unwrap(), ["red and red", "blue"]);
    assert!(edit(json!({ "occurrence": 4 })).unwrap_err().contains("3 times"));
    assert!(edit(json!({ "block": 9 })).unwrap_err().contains("no text block 9"));
}

#[test]
fn style_and_spacing_come_from_the_replaced_text() {
    let pdf = page(
        "BT /F1 12 Tf 72 700 Td (Pay ) Tj /F2 12 Tf 1 0 0 rg 0.5 Tc (now) Tj 0 g 0 Tc \
         /F1 12 Tf ( or later) Tj 0 -40 TD (Next) Tj T* (Last) Tj ET",
    );
    let edited = swap(&pdf, "now", "today");
    assert_eq!(texts(&edited, 1), ["Pay today or later", "Next", "Last"]);
    let stream = content(&edited, 1);
    let bold = stream.split("/F2 12 Tf").nth(1).unwrap().split("0 g").next().unwrap();
    assert!(bold.contains("<746F646179>"), "{stream}");
    // The leading that TD set still moves the next line.
    let (before, after) = (lines(&pdf, 1), lines(&edited, 1));
    assert_eq!(before[1..], after[1..]);
}

#[test]
fn quote_operators_keep_what_they_set() {
    let pdf = page("BT /F1 12 Tf 30 TL 72 700 Td (First) Tj 2 1 (one two) \" (three four) ' ET");
    let edited = swap(&pdf, "First", "Changed");
    assert_eq!(texts(&edited, 1), ["Changed", "one two", "three four"]);
    assert_eq!(lines(&pdf, 1)[1..], lines(&edited, 1)[1..]);
    let edited = swap(&pdf, "one", "seven");
    assert_eq!(texts(&edited, 1), ["First", "seven two", "three four"]);
    assert_eq!(lines(&pdf, 1)[2], lines(&edited, 1)[2]);
}

#[test]
fn positioned_letters_are_one_text() {
    let pdf = page(
        "BT /F1 12 Tf 72 700 Td [(In)-20(vo)30(ice)-600(No.)-278(7)] TJ \
         1 0 0 1 72 660 Tm (T) Tj 1 0 0 1 79.3 660 Tm (otal) Tj ET",
    );
    assert_eq!(texts(&pdf, 1), ["Invoice No. 7", "Total"]);
    let edited = swap(&pdf, "Invoice No. 7", "Receipt No. 19");
    assert_eq!(texts(&edited, 1), ["Receipt No. 19", "Total"]);
    assert_eq!(texts(&swap(&pdf, "Total", "Sum"), 1), ["Invoice No. 7", "Sum"]);
}

#[test]
fn a_form_two_pages_share_changes_only_on_one() {
    let mut pdf = Pdf::new(&["q /Head Do Q", "q /Head Do Q"]);
    pdf.form("Inner", &format!("BT {HELVETICA}72 750 Td (Draft copy) Tj ET"));
    pdf.form("Head", "q /Inner Do Q");
    let edited = swap(&pdf.save(), "Draft copy", "Final version");
    assert_eq!(texts(&edited, 1), ["Final version"]);
    assert_eq!(texts(&edited, 2), ["Draft copy"]);
}

#[test]
fn turned_pages_and_turned_text_are_read_as_shown() {
    let mut pdf = Pdf::new(&["BT /F1 12 Tf 0 1 -1 0 300 100 Tm (Side note) Tj ET"]);
    pdf.page(0).set("Rotate", 90);
    let pdf = pdf.save();
    let block = read(&pdf)["pages"][0]["blocks"][0].clone();
    assert_eq!(read(&pdf)["pages"][0]["width"], 792.0);
    assert!(block["width"].as_f64().unwrap() > block["height"].as_f64().unwrap());
    let edited = swap(&pdf, "Side", "Margin");
    let after = read(&edited)["pages"][0]["blocks"][0].clone();
    assert_eq!(after["text"], "Margin note");
    assert_eq!((&after["x"], &after["y"]), (&block["x"], &block["y"]));
}

#[test]
fn doubled_text_changes_in_every_layer() {
    let layer = |x: f64| format!("BT {HELVETICA}{x} 700 Td (Heavy) Tj ET\n");
    let pdf = page(&(layer(72.0) + &layer(72.4)));
    assert_eq!(texts(&pdf, 1), ["Heavy"]);
    let edited = swap(&pdf, "Heavy", "Strong");
    assert_eq!(texts(&edited, 1), ["Strong"]);
    assert!(!content(&edited, 1).contains("Heavy"));
}

#[test]
fn hidden_text_is_not_edited() {
    let scan = page(&format!("BT 3 Tr {HELVETICA}72 700 Td (Scanned) Tj ET"));
    let block = read(&scan)["pages"][0]["blocks"][0].clone();
    assert_eq!((&block["editable"], &block["reason"]), (&json!(false), &json!("hidden")));
    let error = change(&scan, json!({ "page": 1, "find": "Scanned", "replace": "x" }));
    assert!(error.unwrap_err().contains("invisible text over an image"));

    let clipped = page(&format!("0 0 50 50 re W n BT {HELVETICA}72 700 Td (Cut) Tj ET"));
    assert_eq!(read(&clipped)["pages"][0]["blocks"][0]["reason"], "clipped");
}

#[test]
fn stated_text_that_no_longer_holds_is_dropped() {
    let mut pdf =
        Pdf::new(&["/P <</MCID 0/ActualText(Old)>> BDC BT /F1 12 Tf 72 700 Td (Old) Tj ET EMC"]);
    let element = pdf.document.add_object(dictionary! {
        "Type" => "StructElem", "S" => "P", "ActualText" => Object::string_literal("Old"),
        "Alt" => Object::string_literal("kept"), "K" => 0,
    });
    let tree = dictionary! {
        "Type" => "StructTreeRoot", "K" => element,
        "ParentTree" => dictionary! { "Nums" => vec![0.into(), vec![element.into()].into()] },
    };
    pdf.page(0).set("StructParents", 0);
    pdf.document.catalog_mut().unwrap().set("StructTreeRoot", tree);
    let edited = swap(&pdf.save(), "Old", "New");
    assert!(content(&edited, 1).contains("/P <</MCID 0>> BDC"));
    let document = Document::load_mem(&edited).unwrap();
    let elements: Vec<&Dictionary> = document
        .objects
        .values()
        .filter_map(|object| object.as_dict().ok())
        .filter(|object| object.has(b"Alt"))
        .collect();
    assert_eq!(elements.len(), 1);
    assert!(!elements[0].has(b"ActualText"));
}

/// A document of the engine's own, whose fonts are subsets.
fn generated(text: &str) -> Vec<u8> {
    let layout = json!({
        "type": "document",
        "properties": {},
        "children": [{ "type": "page", "properties": { "style": { "padding": 40 } }, "children": [
            { "type": "text",
              "properties": { "style": { "fontFamily": "Archivo", "fontSize": 14 } },
              "children": [text] }
        ] }],
    });
    generate(Some(&layout), None, &Limits::default()).unwrap()
}

#[test]
fn a_subset_font_is_asked_for_its_glyphs() {
    let pdf = generated("Total due: 120 euros");
    assert_eq!(texts(&swap(&pdf, "120", "201"), 1), ["Total due: 201 euros"]);

    let edit = json!([{ "page": 1, "find": "120", "replace": "345" }]);
    let error = edit_text(&pdf, Some(&edit), None, &Limits::default()).unwrap_err();
    assert_eq!(
        error,
        "The PDF's font has no \"3\" (U+0033); send \"onMissingGlyph\": \"substitute\" to use a \
         similar font at /edits/0"
    );
    let substitute = json!("substitute");
    let edited = edit_text(&pdf, Some(&edit), Some(&substitute), &Limits::default()).unwrap();
    assert_eq!(texts(&edited, 1), ["Total due: 345 euros"]);
    // The same family as the PDF's, so the line is as wide as if it had been set at once.
    let direct = generated("Total due: 345 euros");
    assert!(near(lines(&edited, 1)[0].2, lines(&direct, 1)[0].2));
    let again = edit_text(&pdf, Some(&edit), Some(&substitute), &Limits::default()).unwrap();
    assert_eq!(edited, again);
}

#[test]
fn a_substituted_letter_takes_its_whole_word_along() {
    let pdf = generated("Total due");
    let edits = json!([
        { "page": 1, "find": "Total", "replace": "Totál" },
        { "page": 1, "find": "due", "replace": "düe" },
    ]);
    let edited =
        edit_text(&pdf, Some(&edits), Some(&json!("substitute")), &Limits::default()).unwrap();
    assert_eq!(texts(&edited, 1), ["Totál düe"]);
}

#[test]
fn matches_that_touch_change_together() {
    let pdf = page(&format!("BT {HELVETICA}72 700 Td (a-a offline) Tj ET"));
    let edits = json!([{ "page": 1, "find": "a", "replace": "\u{151}", "all": true }]);
    let edited =
        edit_text(&pdf, Some(&edits), Some(&json!("substitute")), &Limits::default()).unwrap();
    assert_eq!(texts(&edited, 1), ["\u{151}-\u{151} offline"]);

    let mut pdf = Pdf::new(&["BT /F3 12 Tf 72 700 Td (o\u{1}ice) Tj ET"]);
    let font = dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        "Encoding" => dictionary! {
            "BaseEncoding" => "WinAnsiEncoding",
            "Differences" => vec![1.into(), "ff".into()],
        },
        "ToUnicode" => pdf.document.add_object(Stream::new(Dictionary::new(), b"\
            /CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
            1 begincodespacerange <00> <FF> endcodespacerange\n\
            4 beginbfchar <01> <00660066> <6F> <006F> <69> <0069> <63> <0063> endbfchar\n\
            1 beginbfchar <65> <0065> endbfchar endcmap end end".to_vec())),
        "FirstChar" => 1,
        "Widths" => (1..=255).map(|_| Object::from(600)).collect::<Vec<_>>(),
    };
    let font = pdf.document.add_object(font);
    pdf.document
        .get_dictionary_mut(pdf.resources)
        .unwrap()
        .get_mut(b"Font")
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("F3", font);
    let pdf = pdf.save();
    assert_eq!(texts(&pdf, 1), ["office"]);
    let edits = json!([{ "page": 1, "find": "f", "replace": "c", "all": true }]);
    let edited = edit_text(&pdf, Some(&edits), None, &Limits::default()).unwrap();
    assert_eq!(texts(&edited, 1), ["occice"]);
}

#[test]
fn text_the_engine_cannot_shape_is_refused() {
    let pdf = page(&format!("BT {HELVETICA}72 700 Td (Hello) Tj ET"));
    for text in ["שלום", "مرحبا", "नमस्ते"] {
        let edits = json!([{ "page": 1, "find": "Hello", "replace": text }]);
        let error = edit_text(&pdf, Some(&edits), Some(&json!("substitute")), &Limits::default());
        assert!(error.unwrap_err().contains("needs shaping"));
    }
}

#[test]
fn requests_are_checked() {
    let pdf = page(&format!("BT {HELVETICA}72 700 Td (Hello) Tj ET"));
    for (edit, reason) in [
        (json!({ "page": 1, "find": "Hello" }), "\"replace\" must be text"),
        (json!({ "page": 0, "find": "a", "replace": "b" }), "\"page\" must be"),
        (json!({ "page": 1, "find": " ", "replace": "b" }), "\"find\" must be"),
        (json!({ "page": 1, "find": "a", "replace": "b\nc" }), "without line breaks"),
        (json!({ "page": 1, "find": "a", "replace": "b", "x": 1 }), "unknown field \"x\""),
        (json!({ "page": 1, "find": "a", "replace": "b", "align": "top" }), "\"align\" must"),
        (
            json!({ "page": 1, "find": "a", "replace": "b", "all": true, "occurrence": 1 }),
            "not both",
        ),
        (json!({ "page": 9, "find": "a", "replace": "b" }), "no page 9 at /edits/0/page"),
        (json!({ "page": 1, "find": "Bye", "replace": "b" }), "not found on page 1"),
    ] {
        let error = change(&pdf, edit).unwrap_err();
        assert!(error.contains(reason) && error.contains("/edits/0"), "{error}");
    }
    for edits in [json!(null), json!([]), json!({})] {
        assert!(edit_text(&pdf, Some(&edits), None, &Limits::default()).is_err());
    }
    let edits = json!([{ "page": 1, "find": "Hello", "replace": "Bye" }]);
    assert!(edit_text(&pdf, Some(&edits), Some(&json!("x")), &Limits::default()).is_err());
    assert!(edit_text(b"no", Some(&edits), None, &Limits::default()).is_err());
    assert!(read_text(&pdf, Some(&json!({ "pages": [2] })), &Limits::default()).is_err());
    assert!(read_text(&pdf, Some(&json!({ "page": 1 })), &Limits::default()).is_err());
}

#[test]
fn edits_apply_in_order_and_may_empty_a_text() {
    let pdf = page(&format!("BT {HELVETICA}72 700 Td (One two) Tj 0 -40 Td (Three) Tj ET"));
    let edits = json!([
        { "page": 1, "find": "two", "replace": "four" },
        { "page": 1, "find": "One four", "replace": "Five" },
        { "page": 1, "find": "Three", "replace": "" },
    ]);
    let edited = edit_text(&pdf, Some(&edits), None, &Limits::default()).unwrap();
    assert_eq!(texts(&edited, 1), ["Five"]);
}

#[test]
fn named_actual_text_is_read_only_even_inside_a_nested_mark() {
    for (open, close) in [("", ""), ("/P BMC", "EMC")] {
        let stream =
            format!("/Span /Tag1 BDC {open} BT /F1 12 Tf 72 700 Td (Old) Tj ET {close} EMC");
        let mut pdf = Pdf::new(&[&stream]);
        let properties = dictionary! {"ActualText" => Object::string_literal("Old")};
        pdf.resource("Properties", "Tag1", properties);
        let pdf = pdf.save();
        let info = read(&pdf);
        let block = &info["pages"][0]["blocks"][0];
        assert_eq!(block["editable"], false);
        assert_eq!(block["reason"], "shared-actual-text");
        let error = change(&pdf, json!({"page": 1, "find": "Old", "replace": "New"})).unwrap_err();
        assert!(error.contains("shared ActualText"), "{error}");
    }
}

#[test]
fn editing_keeps_other_marked_content_properties() {
    let pdf = page(
        "/P <</MCID 0/Lang(en-US)/ActualText(Old)/Alt(kept)>> BDC BT /F1 12 Tf 72 700 Td (Old) Tj ET EMC",
    );
    assert_eq!(read(&pdf)["pages"][0]["blocks"][0]["editable"], true);
    let edited = swap(&pdf, "Old", "New");
    let written = content(&edited, 1);
    assert!(written.contains("/MCID 0/Lang(en-US)/Alt(kept)"), "{written}");
    assert!(!written.contains("/ActualText"), "{written}");
}

// A caller's smaller response budget also bounds expansion before layout work.
#[test]
fn replacement_expansion_is_checked_before_layout() {
    let pdf = page("BT /F1 12 Tf 72 700 Td (Old) Tj ET");
    let edits = json!([{ "page": 1, "find": "Old", "replace": "Long replacement" }]);
    let limits = Limits { maximum_response_bytes: 8, ..Limits::default() };
    let error = edit_text(&pdf, Some(&edits), None, &limits).unwrap_err();
    assert!(error.contains("expansion budget"), "{error}");
}
