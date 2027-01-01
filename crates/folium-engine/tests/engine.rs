#![cfg(target_os = "macos")]
use folium_engine::{Hit, Kind, Leak, Method, Pdf};
use folium_layout::Line;
use std::slice::from_ref;

/// A PDF with one Helvetica text layer per page. `page` adds entries to the page dictionary.
fn pdf(pages: &[(&str, &str)], extra: &[&str], info: &str) -> Vec<u8> {
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 4 + 2 * i))
        .collect();
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        format!("<</Type/Pages/Count {}/Kids[{kids}]>>", pages.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".to_owned(),
    ];
    for (i, (page, content)) in pages.iter().enumerate() {
        objects.push(format!(
            "<</Type/Page/Parent 2 0 R/Resources<</Font<</F 3 0 R>>>>/Contents {} 0 R {page}>>",
            5 + 2 * i
        ));
        objects.push(format!(
            "<</Length {}>>stream\n{content}\nendstream",
            content.len()
        ));
    }
    objects.extend(extra.iter().map(|s| s.to_string()));
    objects.push(format!("<<{info}>>"));
    let mut out = String::from("%PDF-1.7\n");
    let mut offsets = vec![];
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let xref = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for offset in &offsets {
        out += &format!("{offset:010} 00000 n \n");
    }
    out += &format!(
        "trailer<</Size {}/Root 1 0 R/Info {} 0 R>>\nstartxref\n{xref}\n%%EOF",
        offsets.len() + 1,
        offsets.len()
    );
    out.into_bytes()
}

const A4: &str = "/MediaBox[0 0 595 842]";

fn text(x: i32, y: i32, text: &str) -> String {
    format!("BT /F 20 Tf {x} {y} Td ({text}) Tj ET\n")
}

fn contains(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn rotated_and_cropped_pages_share_the_coordinates_a_viewer_shows() {
    // The word starts 50 points right of and 100 above the crop box's corner.
    let content = text(150, 300, "secret@example.com");
    let crop = "/MediaBox[0 0 600 800]/CropBox[100 200 500 700]";
    let rotations: Vec<_> = [0, 90, 180, 270]
        .map(|r| format!("{crop}/Rotate {r}"))
        .into();
    let pages: Vec<_> = rotations
        .iter()
        .map(|p| (p.as_str(), content.as_str()))
        .collect();
    let doc = Pdf::open(pdf(&pages, &[], "")).unwrap();
    let index = doc.index().unwrap();
    assert_eq!(
        index.sizes,
        [[400., 500.], [500., 400.], [400., 500.], [500., 400.]]
    );
    // The baseline's start, seen from the lower left of the page as shown.
    let origins = [[50., 100.], [100., 350.], [350., 400.], [400., 50.]];
    for (page, [x, y]) in origins.into_iter().enumerate() {
        let hit = &index.hits[page];
        assert_eq!((hit.page, hit.text.as_str()), (page, "secret@example.com"));
        let [[left, bottom], [width, height]] = hit.bounds;
        assert!(
            (left - 9. ..=left + width + 9.).contains(&x)
                && (bottom - 9. ..=bottom + height + 9.).contains(&y),
            "page {page} {hit:?}"
        );
        assert_eq!(width > height, page % 2 == 0, "page {page} {hit:?}");
    }
    for done in [doc.redact(&index.hits), doc.redact_as_images(&index.hits)] {
        let copy = Pdf::open(done.unwrap().bytes).unwrap();
        assert_eq!(copy.sizes(), doc.sizes());
        copy.verify_redaction(&index.hits).unwrap();
    }
}

#[test]
fn verification_rejects_a_mask_in_the_wrong_place() {
    let doc = Pdf::open(pdf(&[(A4, &text(60, 700, "a@example.com"))], &[], "")).unwrap();
    let hits = doc.index().unwrap().hits;
    assert!(doc.verify_redaction(&hits).is_err());
    let copy = Pdf::open(doc.redact(&hits).unwrap().bytes).unwrap();
    let mut moved = hits.clone();
    moved[0].bounds[0][1] -= 5.;
    assert!(copy.verify_redaction(&moved).is_err());
    moved[0].bounds[0][1] = -5.;
    assert!(doc.redact(&moved).is_err());
    assert!(doc.redact(&[]).is_err());
}

fn area(page: usize, x: f32, y: f32, w: f32, h: f32) -> Hit {
    Hit {
        page,
        text: String::new(),
        bounds: [[x, y], [w, h]],
    }
}

/// The bytes of every stream and string that a reader could find in the file.
fn unpacked(bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.pdf");
    std::fs::write(&path, bytes).unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/unpack.py");
    let output = std::process::Command::new("python3")
        .args(["-I", script])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn only_the_selected_words_leave_the_page() {
    let content = [
        text(60, 700, "Buyer Tanaka Ltd pays"),
        text(60, 660, "Seller stays readable"),
    ]
    .concat();
    let doc = Pdf::open(pdf(
        &[(A4, &content), (A4, &text(60, 700, "Next page"))],
        &[],
        "",
    ))
    .unwrap();
    let found = doc.find("ＴＡＮＡＫＡ ltd").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].page, found[0].text.as_str()), (0, "Tanaka Ltd"));
    let hit = Hit {
        page: 0,
        text: String::new(),
        bounds: found[0].areas[0],
    };
    let done = doc.redact(from_ref(&hit)).unwrap();
    assert_eq!(
        (done.method, done.reason.as_deref()),
        (Method::Removed, None)
    );
    assert!(done.elsewhere.is_empty() && done.unseen.is_empty());
    assert!(!unpacked(&done.bytes).contains("Tanaka"));
    let copy = Pdf::open(done.bytes).unwrap();
    copy.verify_redaction(&[hit]).unwrap();
    let texts = copy.index().unwrap().texts;
    assert!(
        texts[0].contains("Buyer") && texts[0].contains("pays\nSeller stays readable"),
        "{texts:?}"
    );
    assert_eq!(texts[1], "Next page");

    // The rest of the line does not tell how wide the word was, and no other line moves.
    let left = |pdf: &Pdf, word| pdf.find(word).unwrap()[0].areas[0][0][0];
    let by = left(&copy, "pays") - left(&doc, "pays");
    assert!((0. ..=6.).contains(&by), "{by}");
    assert_eq!(left(&copy, "readable"), left(&doc, "readable"));
}

#[test]
fn a_page_size_that_is_rounded_when_saved_is_the_same_size() {
    // A4 as LibreOffice writes it.
    let a4 = "/MediaBox[0 0 595.303937007874 841.889763779528]";
    let doc = Pdf::open(pdf(&[(a4, &text(60, 700, "Buyer Tanaka"))], &[], "")).unwrap();
    let hit = area(0, 110., 690., 100., 30.);
    assert_eq!(doc.redact(from_ref(&hit)).unwrap().method, Method::Removed);
    doc.redact_as_images(&[hit]).unwrap();
}

#[test]
fn a_word_cut_by_an_area_goes_whole() {
    let doc = Pdf::open(pdf(&[(A4, &text(60, 700, "A WWWW B"))], &[], "")).unwrap();
    let word = doc.find("WWWW").unwrap()[0].areas[0];
    // Starts in the middle of the first W and ends in the middle of the last.
    let part = area(0, word[0][0] + 8., word[0][1] + 6., word[1][0] - 16., 8.);
    let done = doc.redact(&[part]).unwrap();
    assert_eq!(done.method, Method::Removed);
    assert!(done.areas[0].bounds[0][0] <= word[0][0]);
    let text = Pdf::open(done.bytes)
        .unwrap()
        .index()
        .unwrap()
        .texts
        .remove(0);
    assert_eq!(text.split_whitespace().collect::<Vec<_>>(), ["A", "B"]);
}

#[test]
fn words_also_leave_what_the_pages_do_not_show() {
    let page = format!("{A4}/Annots[8 0 R 9 0 R 10 0 R 11 0 R]");
    let content = [
        text(60, 700, "Name Yamada Hanako"),
        text(60, 500, "Yamada Hanako again"),
    ]
    .concat();
    let doc = Pdf::open(pdf(
        &[(&page, &content), (A4, &text(60, 700, "Plain"))],
        &[
            "<</Type/Annot/Subtype/Text/Rect[300 300 320 320]/Contents(Ask Yamada Hanako)>>",
            "<</Type/Annot/Subtype/Link/Rect[60 400 90 420]/A<</S/URI/URI(https://example.com/Yamada%20Hanako)>>>>",
            "<</Type/Annot/Subtype/Link/Rect[60 360 90 380]/A<</S/URI/URI(https://example.com/)>>>>",
            "<</Type/Annot/Subtype/Link/Rect[60 320 90 340]/A<</S/JavaScript/JS(app.alert\\(1\\))>>>>",
        ],
        "/Author(Yamada Hanako)/Custom(Yamada Hanako)",
    ))
    .unwrap();
    let hit = Hit {
        page: 0,
        text: String::new(),
        bounds: doc.find("Yamada Hanako").unwrap()[0].areas[0],
    };
    let done = doc.redact(&[hit]).unwrap();
    assert_eq!(
        (done.method, done.reason.as_deref()),
        (Method::Removed, None)
    );
    // The other place on the page was not selected, so it is reported and kept.
    assert_eq!(done.elsewhere, [0]);
    let all = unpacked(&done.bytes);
    assert_eq!(all.matches("Yamada").count(), 1, "{all}");
    assert!(all.contains("https://example.com/") && !all.contains("alert"));
}

fn scan(width: usize, height: usize) -> String {
    // Hexadecimal gray samples that are never black or white.
    let data: String = (0..width * height)
        .map(|i| format!("{:02x}", 60 + i % 90))
        .collect();
    format!(
        "<</Type/XObject/Subtype/Image/Width {width}/Height {height}/ColorSpace/DeviceGray/BitsPerComponent 8/Filter/ASCIIHexDecode/Length {}>>stream\n{data}>\nendstream",
        data.len() + 1
    )
}

#[test]
fn an_image_loses_its_pixels_wherever_it_is_drawn() {
    let page = format!("{A4}/Resources<</Font<</F 3 0 R>>/XObject<</I 6 0 R>>>>");
    let page = page.as_str();
    let once = "q 400 0 0 400 100 300 cm /I Do Q\n";
    let doc = Pdf::open(pdf(&[(page, once)], &[&scan(80, 80)], "")).unwrap();
    let hit = area(0, 200., 400., 100., 50.);
    let done = doc.redact(from_ref(&hit)).unwrap();
    assert_eq!(
        (done.method, done.reason.as_deref()),
        (Method::Removed, None)
    );
    Pdf::open(done.bytes)
        .unwrap()
        .verify_redaction(from_ref(&hit))
        .unwrap();
    // Drawn twice, the pixels under the box of one are shown by the other.
    let twice = format!("{once}q 100 0 0 100 100 100 cm /I Do Q\n");
    let doc = Pdf::open(pdf(&[(page, &twice)], &[&scan(80, 80)], "")).unwrap();
    let done = doc.redact(&[hit]).unwrap();
    assert_eq!(done.method, Method::Flattened);
    assert!(done.reason.is_some());
}

/// The mask's 0 is opaque. It stays so when the picture under an area is painted.
#[test]
fn a_picture_with_a_reversed_mask_keeps_its_looks() {
    let content = "q 200 0 0 200 100 500 cm /I Do Q\n".to_owned() + &text(100, 300, "stays");
    let gray = "<</Type/XObject/Subtype/Image/Width 20/Height 20/BitsPerComponent 8\
                /ColorSpace/DeviceGray/Filter/ASCIIHexDecode/Length 801";
    let image = format!(
        "{gray}/SMask 7 0 R>>stream\n{}>\nendstream",
        "40".repeat(400)
    );
    let half = "00".repeat(200) + &"FF".repeat(200);
    let mask = format!("{gray}/Decode[1 0]>>stream\n{half}>\nendstream");
    let page = format!("{A4}/Resources<</Font<</F 3 0 R>>/XObject<</I 6 0 R>>>>");
    let bytes = pdf(&[(&page, &content)], &[&image, &mask], "");
    let bytes = String::from_utf8(bytes).unwrap();
    let bytes = bytes.replacen("/Resources<</Font<</F 3 0 R>>>>/Contents", "/Contents", 1);
    let done = Pdf::open(bytes.into_bytes()).unwrap();
    let done = done.redact(&[area(0, 110., 510., 40., 40.)]).unwrap();
    assert_eq!((done.method, done.reason), (Method::Removed, None));
}

/// Every line is drawn in a clip of its own as large as the page.
#[test]
fn a_word_on_every_line_is_removed_without_delay() {
    let lines: String = (0..30)
        .map(|i| {
            let line = text(20 + i % 2 * 200, 820 - i * 20, "keep secret keep");
            format!(
                "q 0 0 595 842 re W n\n{} Q\n",
                line.replace("20 Tf", "7 Tf")
            )
        })
        .collect();
    let doc = Pdf::open(pdf(&[(A4, &lines)], &[], "")).unwrap();
    let found = doc.find("secret").unwrap();
    assert_eq!(found.len(), 30);
    let hits: Vec<_> = found
        .iter()
        .map(|f| Hit {
            page: 0,
            text: String::new(),
            bounds: f.areas[0],
        })
        .collect();
    let start = std::time::Instant::now();
    let done = doc.redact(&hits).unwrap();
    assert_eq!((done.method, done.reason), (Method::Removed, None));
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    let text = Pdf::open(done.bytes)
        .unwrap()
        .index()
        .unwrap()
        .texts
        .remove(0);
    assert_eq!(text.matches("keep").count(), 60);
}

#[test]
fn hidden_text_outside_the_areas_is_reported() {
    let content = [
        text(60, 700, "Visible"),
        "3 Tr ".into(),
        text(60, 400, "Layer"),
    ]
    .concat();
    let doc = Pdf::open(pdf(&[(A4, &content)], &[], "")).unwrap();
    let hit = Hit {
        page: 0,
        text: String::new(),
        bounds: doc.find("Visible").unwrap()[0].areas[0],
    };
    let done = doc.redact(&[hit]).unwrap();
    assert_eq!(done.method, Method::Removed);
    assert_eq!(done.unseen, [(0, "Layer".to_owned())]);
}

#[test]
fn candidates_are_words_and_not_lines() {
    let content = [
        text(
            60,
            700,
            "Contact a.b@example.com or 03-1234-5678 by 2026-04-01",
        ),
        text(60, 600, "Sold by Aoba Trading Co., Ltd. for USD"),
    ]
    .concat();
    let doc = Pdf::open(pdf(&[(A4, &content)], &[], "")).unwrap();
    let found = doc.candidates().unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|c| (c.kind.unwrap(), c.text.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (Kind::Email, "a.b@example.com"),
            (Kind::Phone, "03-1234-5678"),
            (Kind::Date, "2026-04-01"),
            (Kind::Company, "Aoba Trading Co., Ltd."),
        ]
    );
}

#[test]
fn audit_finds_what_a_black_box_leaves_behind() {
    let content = [
        text(60, 700, "Visible"),
        text(20, 600, "To:Hidden no"),
        "0 g 50 590 120 30 re f\n".into(),
        "1 g\n".into(),
        text(60, 500, "White"),
        "0 g\n".into(),
        format!("3 Tr {}", text(60, 400, "Layer")),
    ]
    .concat();
    let page = format!("{A4}/Annots[6 0 R]");
    let note = "<</Type/Annot/Subtype/Text/Rect[300 300 320 320]/Contents(Ask Aoba)>>";
    let doc = Pdf::open(pdf(&[(&page, &content)], &[note], "/Author(Aoki)")).unwrap();
    let audit = doc.audit().unwrap();
    let found: Vec<_> = audit
        .findings
        .iter()
        .map(|f| (f.kind, f.text.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (Leak::CoveredText, "Hidden no"),
            (Leak::InvisibleText, "White"),
            (Leak::InvisibleText, "Layer"),
            (Leak::Annotation, "Text: Ask Aoba"),
            (Leak::Property, "Author: Aoki"),
        ]
    );
    let hit = Hit {
        page: 0,
        text: String::new(),
        bounds: [[50., 590.], [120., 30.]],
    };
    let bytes = doc.redact_as_images(&[hit]).unwrap().bytes;
    assert!(!contains(&bytes, "Aoki") && !contains(&bytes, "Ask"));
    let audit = Pdf::open(bytes).unwrap().audit().unwrap();
    assert!(audit.findings.is_empty(), "{:?}", audit.findings);
    assert_eq!(audit.image_only_pages, [0]);
}

#[test]
fn audit_tells_text_under_a_picture_from_text_on_it() {
    // Four gray squares, as a coarse mosaic.
    let mosaic = "q 160 0 0 30 50 590 cm BI /W 4 /H 2 /CS /G /BPC 8 /F /AHx ID \
                  40A060C0B050D070> EI Q\n";
    let found = |content: String, page: &str| -> Vec<(Leak, String, bool)> {
        let doc = Pdf::open(pdf(&[(page, &content)], &[], "")).unwrap();
        let findings = doc.audit().unwrap().findings.into_iter();
        findings
            .map(|f| (f.kind, f.text, f.bounds.is_some()))
            .collect()
    };
    let name = text(60, 600, "Hanako");
    assert_eq!(
        found(format!("{name}{mosaic}"), A4),
        [(Leak::CoveredText, "Hanako".to_owned(), true)]
    );
    assert_eq!(found(format!("{mosaic}{name}"), A4), []);
    // Cropping a page leaves what it cuts off in the file.
    let cropped = format!("{A4}/CropBox[0 700 595 842]");
    let both = format!("{}{name}", text(60, 760, "Agreement"));
    assert_eq!(
        found(both, &cropped),
        [(Leak::InvisibleText, "Hanako".to_owned(), false)]
    );
}

#[test]
fn recognized_lines_become_searchable_without_changing_the_page() {
    let drawn = "0.5 g 60 700 200 20 re f 500 400 20 200 re f";
    let doc = Pdf::open(pdf(&[(A4, drawn), (A4, drawn)], &[], "")).unwrap();
    let lines = [
        Line {
            text: "契約金額：120,000円".into(),
            bounds: [[60., 700.], [200., 20.]],
        },
        Line {
            text: "株式会社青葉".into(),
            bounds: [[500., 400.], [20., 200.]],
        },
    ];
    let bytes = doc.searchable(&[Some(&lines), None]).unwrap();
    let copy = Pdf::open(bytes).unwrap();
    assert_eq!(copy.page_image(0).unwrap(), doc.page_image(0).unwrap());
    let index = copy.index().unwrap();
    assert!(index.lines[1].is_empty());
    for line in &lines {
        let found = index.lines[0]
            .iter()
            .find(|l| l.text == line.text)
            .unwrap_or_else(|| panic!("{:?}", index.lines[0]));
        for (a, b) in found
            .bounds
            .iter()
            .flatten()
            .zip(line.bounds.iter().flatten())
        {
            assert!((a - b).abs() < 6., "{found:?}");
        }
    }
}

#[test]
fn replaced_text_leaves_no_trace_of_the_original() {
    let content = [text(60, 700, "Total 120,000"), text(60, 600, "Due 2027")].concat();
    let doc = Pdf::open(pdf(&[(A4, &content), (A4, &content)], &[], "")).unwrap();
    let runs = doc.text_runs(0).unwrap();
    assert_eq!(runs[0].text, "Total 120,000");
    let (bytes, fonts) = doc.replace_text(0, runs[0].index, "Total 150,000").unwrap();
    assert!(fonts.is_empty());
    let index = Pdf::open(bytes).unwrap().index().unwrap();
    assert_eq!(index.texts[0], "Total 150,000\nDue 2027");
    assert_eq!(index.texts[1], "Total 120,000\nDue 2027");
    assert!(doc.replace_text(0, 99, "x").is_err());
}

#[test]
fn arranged_pages_keep_their_text_and_drop_the_rest() {
    let pages = ["One", "Two", "Three"].map(|t| text(60, 700, t));
    let pages: Vec<_> = pages.iter().map(|t| (A4, t.as_str())).collect();
    let doc = Pdf::open(pdf(&pages, &[], "")).unwrap();
    let copy = Pdf::open(doc.arrange(&[2, 0, 0]).unwrap()).unwrap();
    let texts = copy.index().unwrap().texts;
    assert_eq!(texts, ["Three", "One", "One"]);
    assert!(doc.arrange(&[]).is_err());
    assert!(doc.arrange(&[3]).is_err());
}

#[test]
fn damaged_and_empty_files_are_errors() {
    for bytes in [&b""[..], b"broken", b"%PDF-1.7\n%%EOF"] {
        assert!(Pdf::open(bytes.to_vec()).is_err());
    }
}

/// Japanese text drawn by macOS, and results read back with PDFKit instead of this engine.
#[cfg(target_os = "macos")]
mod pdfkit {
    use super::*;
    use serde_json::Value;
    use std::{path::Path, process::Command};

    fn sample(dir: &Path) -> Pdf {
        let path = dir.join("sample.pdf");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/sample.swift");
        let status = Command::new("swift").arg(script).arg(&path).status();
        assert!(status.unwrap().success());
        Pdf::open(std::fs::read(path).unwrap()).unwrap()
    }

    fn read(bytes: &[u8], areas: &[Hit]) -> Value {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("in.pdf");
        std::fs::write(&path, bytes).unwrap();
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/pdfkit.swift");
        let mut command = Command::new("swift");
        command.arg(script).arg(path);
        for area in areas {
            command.arg(area.page.to_string());
            command.args(area.bounds.iter().flatten().map(f32::to_string));
        }
        let output = command.output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn compact(text: &str) -> String {
        text.split_whitespace().collect()
    }

    #[test]
    fn japanese_text_and_redaction_agree() {
        let dir = tempfile::tempdir().unwrap();
        let doc = sample(dir.path());
        assert!(doc.audit().unwrap().findings.is_empty());
        let index = doc.index().unwrap();
        assert_eq!(index.lines[0][1].text, "会社名：株式会社青葉");
        let line = Hit {
            page: 0,
            text: String::new(),
            bounds: index.lines[0][1].bounds,
        };
        let original = read(&std::fs::read(dir.path().join("sample.pdf")).unwrap(), &[]);
        for (page, text) in index.texts.iter().enumerate() {
            let expected = original["texts"][page].as_str().unwrap();
            assert_eq!(compact(text), compact(expected));
        }
        let hits = [line, index.hits[1].clone()];
        let copy = read(&doc.redact_as_images(&hits).unwrap().bytes, &hits);
        assert_eq!(copy["sizes"], original["sizes"]);
        assert_eq!(copy["texts"], serde_json::json!(["", ""]));
        assert_eq!(copy["annotations"], serde_json::json!([0, 0]));
        for range in copy["ranges"].as_array().unwrap() {
            assert!(range[1].as_u64().unwrap() <= 8, "{range}");
        }
        // The next line is still drawn.
        let next = Hit {
            page: 0,
            text: String::new(),
            bounds: index.lines[0][2].bounds,
        };
        let copy = read(&doc.redact_as_images(&hits).unwrap().bytes, &[next]);
        assert!(copy["ranges"][0][0].as_u64().unwrap() < 100);
        assert!(copy["ranges"][0][1].as_u64().unwrap() > 200);
    }

    #[test]
    fn japanese_words_are_cut_out_and_the_rest_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let doc = sample(dir.path());
        let hits: Vec<Hit> = doc
            .find("株式会社青葉")
            .unwrap()
            .into_iter()
            .flat_map(|c| c.areas.into_iter().map(move |bounds| (c.page, bounds)))
            .map(|(page, bounds)| Hit {
                page,
                text: String::new(),
                bounds,
            })
            .collect();
        assert!(!hits.is_empty());
        let done = doc.redact(&hits).unwrap();
        assert_eq!(
            (done.method, done.reason.as_deref()),
            (Method::Removed, None)
        );
        assert!(done.elsewhere.is_empty());
        let copy = read(&done.bytes, &done.areas);
        let first = compact(copy["texts"][0].as_str().unwrap());
        assert!(
            first.contains("会社名：") && !first.contains("青葉"),
            "{first}"
        );
        for range in copy["ranges"].as_array().unwrap() {
            assert!(range[1].as_u64().unwrap() <= 8, "{range}");
        }
    }

    #[test]
    fn edited_and_translated_japanese_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let doc = sample(dir.path());
        let runs = doc.text_runs(0).unwrap();
        let run = runs.iter().find(|r| r.text.contains("青葉")).unwrap();
        // 鷹 and 橋 are absent from the original's embedded subset.
        let text = run.text.replace("青葉", "鷹橋");
        let (bytes, _) = doc.replace_text(0, run.index, &text).unwrap();
        let texts = &read(&bytes, &[])["texts"];
        let first = compact(texts[0].as_str().unwrap());
        assert!(
            first.contains("株式会社鷹橋") && !first.contains("青葉"),
            "{first}"
        );
        assert!(first.contains("120,000円"));

        let index = doc.index().unwrap();
        let mut lines = index.lines[0].clone();
        lines[0].text = "Service agreement".into();
        lines[1].text = "会社名：株式会社鷹橋".into();
        let bytes = doc.translate(&[&lines, &index.lines[1]]).unwrap();
        let texts = &read(&bytes, &[])["texts"];
        let first = compact(texts[0].as_str().unwrap());
        assert!(
            first.contains("Serviceagreement") && first.contains("鷹橋"),
            "{first}"
        );
        assert!(!first.contains("業務委託"));
    }

    #[test]
    fn vertical_columns_read_as_lines_from_the_right() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vertical.pdf");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vertical.swift");
        let status = Command::new("swift").arg(script).arg(&path).status();
        assert!(status.unwrap().success());
        let bytes = std::fs::read(path).unwrap();
        let lines = &Pdf::open(bytes.clone()).unwrap().index().unwrap().lines[0];
        let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
        let expected = [
            "業務委託契約書",
            "甲は乙に対し、金120，000円を支払う。",
            "期限は「令和九年」一月三十一日とする。",
        ];
        assert_eq!(texts, expected, "{lines:?} {}", read(&bytes, &[]));
    }
}

/// What the parts of a PDF that viewers do not show can still tell.
#[test]
fn pages_that_hide_content_from_the_checks_become_images() {
    let content = text(60, 700, "Buyer Tanaka");
    let hit = area(0, 110., 690., 100., 30.);
    let reason = |page: &str, content: &str, extra: &[&str]| {
        let doc = Pdf::open(pdf(&[(page, content)], extra, "")).unwrap();
        doc.redact(from_ref(&hit)).unwrap().reason
    };
    assert_eq!(reason(A4, &content, &[]), None);
    let mask = format!(
        "{A4}/Resources<</Font<</F 3 0 R>>/ExtGState<</G<</SMask<</S/Luminosity/G 7 0 R>>>>>>>>"
    );
    let group = "<</Type/XObject/Subtype/Form/BBox[0 0 595 842]/Resources<</XObject<</I 6 0 R>>>>/Length 5>>stream\n/I Do\nendstream";
    let masked = format!("{content}/G gs 50 50 300 700 re f\n");
    let found = reason(&mask, &masked, &[&scan(8, 8), group]).unwrap();
    assert!(found.contains("透明"), "{found}");
    let page = format!("{A4}/Resources<</Font<</F 3 0 R>>/XObject<</I 6 0 R>>>>");
    let figure = format!(
        "{content}/Figure <</MCID 0/Alt(Signature of Tanaka)>> BDC q 200 0 0 200 100 600 cm /I Do Q EMC\n"
    );
    assert!(reason(&page, &figure, &[&scan(8, 8)]).is_some());
}

#[test]
fn a_name_inside_a_removed_line_is_looked_for_too() {
    let doc = Pdf::open(pdf(
        &[
            (A4, &text(60, 700, "Name: Yamada Hanako")),
            (A4, &text(60, 700, "Signed by Yamada Hanako")),
            (A4, &text(60, 700, "Nothing here")),
        ],
        &[],
        "",
    ))
    .unwrap();
    let done = doc.redact(&[area(0, 50., 690., 400., 30.)]).unwrap();
    assert_eq!((done.method, done.elsewhere), (Method::Removed, vec![1]));
}

#[test]
fn letters_that_reach_into_an_area_from_the_next_line_do_not_make_images() {
    let content = [
        text(60, 718, "gypsy gypsy gypsy"),
        text(60, 700, "keep secret keep"),
        text(60, 682, "HIGH HIGH HIGH"),
    ]
    .concat();
    let doc = Pdf::open(pdf(&[(A4, &content)], &[], "")).unwrap();
    let bounds = doc.find("secret").unwrap()[0].areas[0];
    let hit = Hit {
        page: 0,
        text: String::new(),
        bounds,
    };
    let done = doc.redact(&[hit]).unwrap();
    assert_eq!((done.method, done.reason), (Method::Removed, None));
    let text = Pdf::open(done.bytes).unwrap().index().unwrap().texts;
    assert_eq!(text[0].matches("gypsy").count(), 3);
    assert_eq!(text[0].matches("HIGH").count(), 3);
    assert!(!text[0].contains("secret"));
}

/// Each removed word moves what follows it in its string a little.
#[test]
fn the_boxes_stay_on_the_gaps_of_a_line_that_loses_many_words() {
    let line = "(the) i the l the i the l (the) i the";
    let content = text(60, 700, &line.replace('(', "\\(").replace(')', "\\)"));
    let doc = Pdf::open(pdf(&[(A4, &content)], &[], "")).unwrap();
    let hits: Vec<_> = doc
        .find("the")
        .unwrap()
        .iter()
        .map(|found| Hit {
            page: 0,
            text: String::new(),
            bounds: found.areas[0],
        })
        .collect();
    assert_eq!(hits.len(), 6);
    let done = doc.redact(&hits).unwrap();
    assert_eq!((done.method, done.reason), (Method::Removed, None));
    let text = Pdf::open(done.bytes).unwrap().index().unwrap().texts;
    let rest: String = text[0].split_whitespace().collect();
    assert_eq!(rest, line.replace("the", "").replace(' ', ""));
}

#[test]
fn layers_go_and_what_they_hide_is_not_brought_out() {
    let content = format!(
        "{}/OC /L BDC {}EMC\n",
        text(60, 700, "Buyer Tanaka"),
        text(60, 400, "Draft price")
    );
    let page = format!("{A4}/Resources<</Font<</F 3 0 R>>/Properties<</L 6 0 R>>>>");
    let redacted = |config: &str| {
        let layer = "<</Type/OCG/Name(Secret plan)>>";
        let mut bytes = pdf(&[(&page, &content)], &[layer], "");
        let before = String::from_utf8_lossy(&bytes);
        let prev = before.split("startxref\n").nth(1).unwrap();
        let prev = prev.lines().next().unwrap().to_owned();
        let at = bytes.len() + 1;
        let catalog = format!(
            "\n1 0 obj\n<</Type/Catalog/Pages 2 0 R/OCProperties<</OCGs[6 0 R]/D<<{config}>>>>>>\nendobj\n"
        );
        bytes.extend(catalog.as_bytes());
        let xref = bytes.len();
        let end = format!(
            "xref\n1 1\n{at:010} 00000 n \ntrailer<</Size 8/Root 1 0 R/Info 7 0 R/Prev {prev}>>\nstartxref\n{xref}\n%%EOF"
        );
        bytes.extend(end.as_bytes());
        let doc = Pdf::open(bytes).unwrap();
        doc.redact(&[area(0, 110., 690., 100., 30.)]).unwrap()
    };
    let shown = redacted("/Order[6 0 R]");
    assert_eq!((shown.method, shown.reason), (Method::Removed, None));
    let all = unpacked(&shown.bytes);
    assert!(
        all.contains("Draft price") && !all.contains("Secret plan"),
        "{all}"
    );
    let hidden = redacted("/OFF[6 0 R]");
    assert_eq!(hidden.method, Method::Flattened);
    let all = unpacked(&hidden.bytes);
    assert!(!all.contains("Draft") && !all.contains("Secret plan"));
}

/// The same image, an object of its own, lies on one page's text and under another's.
#[test]
fn audit_finds_text_under_an_image_that_pages_share() {
    let page = format!("{A4}/Resources<</Font<</F 3 0 R>>/XObject<</I 10 0 R/G 11 0 R>>>>");
    let image = "q 160 0 0 30 50 590 cm /I Do Q\n";
    let inline = "q 160 0 0 30 50 390 cm BI /W 4 /H 2 /CS /G /BPC 8 /F /AHx ID \
                  40A060C0B050D070> EI Q\n";
    let [over, under, form] = [
        format!(
            "{}{image}{}{inline}",
            text(60, 600, "Hanako"),
            text(60, 400, "Yamada")
        ),
        format!("{image}{}", text(60, 600, "Caption")),
        format!("{}/G Do\n", text(60, 600, "Tanaka")),
    ];
    let group = format!(
        "<</Type/XObject/Subtype/Form/BBox[0 0 595 842]/Resources<</XObject<</I 10 0 R>>>>/Length {}>>stream\n{image}\nendstream",
        image.len()
    );
    let doc = Pdf::open(pdf(
        &[(&page, &over), (&page, &under), (&page, &form)],
        &[&scan(8, 8), &group],
        "",
    ))
    .unwrap();
    let mut found: Vec<_> = doc
        .audit()
        .unwrap()
        .findings
        .into_iter()
        .map(|f| (f.page, f.kind, f.text))
        .collect();
    found.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
    let covered = |page, text: &str| (Some(page), Leak::CoveredText, text.to_owned());
    assert_eq!(
        found,
        [
            covered(0, "Hanako"),
            covered(0, "Yamada"),
            covered(2, "Tanaka")
        ]
    );
}
