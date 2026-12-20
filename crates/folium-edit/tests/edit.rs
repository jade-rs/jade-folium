use folium_edit::Editor;
use folium_pdf::Document;
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn history_and_saved_pages_match_trace() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input.pdf");
    assert!(
        Command::new("swift")
            .arg("../../examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let original = Document::open(&input)?;
    let mut editor = Editor::new(original.index.pages)?;
    let mut actual = vec![];
    let mut expected = vec![];
    for step in tenkei::read_trace(include_str!("../../../specs/edit.itf.json")).unwrap() {
        let index = step.command["index"].as_u64().unwrap() as usize;
        let kind = step.command["kind"].as_str().unwrap();
        match kind {
            "start" | "save" => false,
            "move" => editor.move_page(index, step.command["target"].as_u64().unwrap() as usize),
            "duplicate" => editor.duplicate(index),
            "remove" => editor.remove(index),
            "undo" => editor.undo(),
            "redo" => editor.redo(),
            _ => unreachable!(),
        };
        let pages = if kind == "save" {
            let out = dir.path().join(format!("out-{}.pdf", actual.len()));
            editor.save(&original.source, &out)?;
            assert!(editor.save(&original.source, &out).is_err());
            let saved = Document::open(out)?;
            let pages: Vec<usize> = saved
                .index
                .texts
                .iter()
                .map(|text| original.index.texts.iter().position(|v| v == text).unwrap())
                .collect();
            for (i, &source) in pages.iter().enumerate() {
                assert_eq!(saved.index.sizes[i], original.index.sizes[source]);
                assert_eq!(
                    folium_pdf::page_image(&saved.source, i)?,
                    folium_pdf::page_image(&original.source, source)?
                );
            }
            pages
        } else {
            editor.pages().to_vec()
        };
        actual.push(json!({"pages":pages,"undo":editor.can_undo(),"redo":editor.can_redo(),"changed":editor.is_modified()}));
        expected.push(step.expected);
    }
    tenkei::compare("edit.history", &expected, &actual).unwrap();
    assert_eq!(fs::read(input)?, *original.source);
    let invalid = dir.path().join("invalid.pdf");
    assert!(editor.save(b"broken", &invalid).is_err());
    assert!(!invalid.exists());
    Ok(())
}

#[test]
fn page_limits() {
    assert!(Editor::new(0).is_err());
    assert!(Editor::new(201).is_err());
    let mut full = Editor::new(200).unwrap();
    assert!(!full.duplicate(0));
    assert!(!full.can_undo());
}
