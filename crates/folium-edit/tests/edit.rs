#![cfg(target_os = "macos")]
use folium_edit::{Edit, Editor, Recovery};
use folium_pdf::Document;
use serde_json::json;
use std::fs;

/// Two pages of Helvetica text.
fn sample() -> Vec<u8> {
    let page = |text: &str| format!("BT /F 24 Tf 60 700 Td ({text}) Tj ET");
    let stream = |s: String| format!("<</Length {}>>stream\n{s}\nendstream", s.len());
    let resources = "/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</Font<</F 3 0 R>>>>";
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        "<</Type/Pages/Count 2/Kids[4 0 R 5 0 R]>>".to_owned(),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".to_owned(),
        format!("<</Type/Page{resources}/Contents 6 0 R>>"),
        format!("<</Type/Page{resources}/Contents 7 0 R>>"),
        stream(page("alpha")),
        stream(page("beta")),
    ];
    let mut out = String::from("%PDF-1.7\n");
    let mut xref = String::from("xref\n0 8\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let at = out.len();
    out += &format!("{xref}trailer<</Size 8/Root 1 0 R>>\nstartxref\n{at}\n%%EOF");
    out.into_bytes()
}

#[test]
fn history_of_pages_and_text_matches_trace() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let recovery = dir.path().join("recovery");
    let source = sample();
    let mut editor = Editor::recoverable(&source, &recovery)?;
    let mut actual = vec![];
    let mut expected = vec![];
    for step in tenkei::read_trace(include_str!("../../../specs/edit.itf.json")).unwrap() {
        let index = step.command["index"].as_u64().unwrap() as usize;
        let kind = step.command["kind"].as_str().unwrap();
        let mut texts = None;
        match kind {
            "start" => (),
            "move" => {
                editor.move_page(index, step.command["target"].as_u64().unwrap() as usize)?;
            }
            "duplicate" => {
                editor.duplicate(index)?;
            }
            "remove" => {
                editor.remove(index)?;
            }
            "text" => {
                let edit = Edit::SetText {
                    page: index,
                    run: 0,
                    text: step.command["text"].as_str().unwrap().to_owned(),
                };
                let known = index < editor.pages().len();
                assert_eq!(editor.apply(edit).is_ok(), known);
            }
            "undo" => {
                editor.undo()?;
            }
            "redo" => {
                editor.redo()?;
            }
            "recover" => editor = Editor::recoverable(&source, &recovery)?,
            "save" => {
                let out = dir.path().join(format!("out-{}.pdf", actual.len()));
                editor.save(&out)?;
                assert!(editor.save(&out).is_err(), "an existing file is kept");
                texts = Some(Document::open(out)?.index.texts);
            }
            _ => unreachable!(),
        }
        let texts = match texts {
            Some(texts) => texts,
            None => editor.view().index()?.texts,
        };
        let pages: Vec<_> = editor
            .pages()
            .iter()
            .zip(texts)
            .map(|(place, text)| json!({"origin": place.origin, "text": text}))
            .collect();
        actual.push(json!({
            "pages": pages,
            "undo": editor.can_undo(),
            "redo": editor.can_redo(),
        }));
        expected.push(step.expected);
    }
    tenkei::compare("edit.history", &expected, &actual).unwrap();
    assert_eq!(**editor.session().original(), source);
    Ok(())
}

#[test]
fn recovery_data_belongs_to_one_file_and_ends_with_saving() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = sample();
    let mut editor = Editor::recoverable(&source, dir.path())?;
    editor.remove(0)?;
    let left = fs::read_dir(dir.path())?.next().unwrap()?.path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&left)?.permissions().mode() & 0o777, 0o600);
    }
    let other = folium_pdf::arranged_pdf(&source, &[1, 0])?;
    assert!(!Editor::recoverable(&other, dir.path())?.is_modified());

    drop(editor);
    let editor = Editor::recoverable(&source, dir.path())?;
    assert_eq!(editor.pages().len(), 1);
    editor.save(&dir.path().join("out.pdf"))?;
    assert!(!left.exists());

    fs::write(&left, b"{}")?;
    assert!(Editor::recoverable(&source, dir.path()).is_err());
    Recovery::new(dir.path(), &source).clear()?;
    assert!(!Editor::recoverable(&source, dir.path())?.is_modified());
    Ok(())
}

#[test]
fn invalid_input_is_refused() {
    assert!(Editor::new(b"broken").is_err());
}
