#![cfg(target_os = "macos")]
use folium::{
    Book,
    pdf::{inspect_masks, save_masks},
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
