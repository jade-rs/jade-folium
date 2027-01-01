#![cfg(target_os = "macos")]
use folium::{
    Book,
    pdf::{Leak, inspect_masks, save_masks, save_with_report},
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
enum Command {
    Open(usize),
    Save(usize),
    Check(usize),
}

#[test]
fn inspect_saved_artifact_and_refuse_replacement() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    assert!(
        std::process::Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let book = Book::open(&input)?;
    let hits = book.find("@example.com");
    assert_eq!(hits.len(), 2);
    let source = &book.document().source;
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for step in tenkei::read_trace(include_str!("../specs/removal.itf.json")).unwrap() {
        let accepted = match serde_json::from_value(step.command)? {
            Command::Open(i) => {
                assert_eq!(i, 0);
                false
            }
            Command::Save(i) => {
                save_masks(source, &output, hits.get(i..=i).unwrap_or_default()).is_ok()
            }
            Command::Check(i) => {
                let bytes = std::fs::read(if output.exists() { &output } else { &input })?;
                inspect_masks(&bytes, &hits[i..=i]).is_ok()
            }
        };
        expected.push(step.expected);
        actual.push(json!({
            "accepted": accepted,
            "written": output.exists(),
            "original": std::fs::read(&input)? == **source,
        }));
    }
    tenkei::compare("redaction.output", &expected, &actual).unwrap();
    Ok(())
}

/// One page with a name under a black box, a line that stays, and a line of invisible text.
fn leaky() -> Vec<u8> {
    let content = "BT /F 20 Tf 60 700 Td (Hanako Aoba) Tj ET 0 g 50 690 160 30 re f \
                   BT /F 20 Tf 60 600 Td (Agreement) Tj ET \
                   BT 3 Tr /F 20 Tf 60 500 Td (Layer) Tj ET";
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        "<</Type/Pages/Count 1/Kids[3 0 R]>>".to_owned(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R\
         /Resources<</Font<</F 5 0 R>>>>>>"
            .to_owned(),
        format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
    ];
    let mut out = String::from("%PDF-1.7\n");
    let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("{xref}trailer<</Size 6/Root 1 0 R>>\nstartxref\n{start}\n%%EOF");
    out.into_bytes()
}

fn audit_of(path: &std::path::Path) -> anyhow::Result<Vec<(Leak, String)>> {
    let found = folium::pdf::audit(&std::fs::read(path)?)?.findings;
    Ok(found.into_iter().map(|f| (f.kind, f.text)).collect())
}

#[test]
fn covered_text_can_be_chosen_at_once_and_is_gone_from_the_copy() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (input, output) = (dir.path().join("in.pdf"), dir.path().join("out.pdf"));
    std::fs::write(&input, leaky())?;
    let book = Book::open(&input)?;
    let audit = folium::pdf::audit(&book.document().source)?;
    let mut review = folium::Redactions::new(&book);
    assert!(!review.covers(&audit));
    // Doing it twice neither repeats nor undoes the choice.
    for _ in 0..2 {
        review.select_covered(&audit);
        let chosen = review.export().unwrap();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].text, "Hanako Aoba");
        assert!(review.covers(&audit));
    }
    let source = &book.document().source;
    let hits = review.export().unwrap();
    let report = save_with_report(source, &output, &hits, false, &Default::default())?;
    assert!(report.keeps_text(), "{:?}", report.reason());
    let copy = Book::open(&output)?;
    assert!(copy.find("Hanako").is_empty());
    assert_eq!(copy.find("Agreement").len(), 1);
    // Invisible text that nobody selected stays, and the report says where.
    let left = audit_of(&output)?;
    assert_eq!(left, [(Leak::InvisibleText, "Layer".to_owned())]);
    assert_eq!(report.unseen(), [0]);

    let images = dir.path().join("images.pdf");
    save_with_report(source, &images, &hits, true, &Default::default())?;
    assert!(audit_of(&images)?.is_empty());
    Ok(())
}
