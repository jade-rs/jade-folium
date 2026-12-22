use anyhow::Result;
use folium::{
    Book, Engines,
    Language::{English, Japanese},
    Operation,
    TranslationModel::{Compact, Standard},
    pdf::Document,
    translate::Translator,
};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn translation_cache_tracks_model_and_language() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let path = root.join("input.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&path)
            .status()?
            .success()
    );
    for name in ["Hy-MT3-1.8B-Q4_K_M.gguf", "Hy-MT3-1.8B.i1-IQ3_XS.gguf"] {
        fs::write(root.join(name), b"")?;
    }
    let runner = root.join("llama-completion");
    fs::write(
        &runner,
        r#"#!/bin/sh
set -eu
/bin/cat >/dev/null
case "$*" in
  *eos_token_id=int:120020*IQ3_XS*) echo 'compact [end of text]' ;;
  *Q4_K_M*) echo 'standard [end of text]' ;;
  *) exit 1 ;;
esac
"#,
    )?;
    fs::set_permissions(runner, fs::Permissions::from_mode(0o700))?;
    let mut book = Book::with_engines(
        &path,
        Engines {
            translator: Translator::new(root),
            ..Default::default()
        },
    )?;
    let (mut expected, mut actual) = (vec![], vec![]);
    for (i, step) in tenkei::read_trace(include_str!("../specs/translation.itf.json"))
        .unwrap()
        .into_iter()
        .enumerate()
    {
        let model = match step.command["model"].as_str().unwrap() {
            "compact" => Compact,
            "standard" => Standard,
            _ => unreachable!(),
        };
        if i > 0 {
            book.set_translation_model(model);
        }
        let n = step.command["pages"].as_u64().unwrap() as usize;
        if n > 0 {
            book.run(Operation::Translate(English), 0..n, |_| true)?;
        }
        let name = if book.translation_model() == Standard {
            "standard"
        } else {
            "compact"
        };
        let out = root.join(format!("export-{i}.pdf"));
        let saved = book.save_translation(&out, English).is_ok();
        if saved {
            let doc = Document::open(&out)?;
            assert!(doc.index.texts.iter().all(|s| s.contains(name)));
        } else {
            assert!(!out.exists());
        }
        assert_eq!(book.translated_count(Japanese), 0);
        actual.push(json!({"model":name,"done":book.translated_count(English),"canSave":saved}));
        expected.push(step.expected);
    }
    tenkei::compare("translation", &expected, &actual).unwrap();
    let snapshot = book.clone();
    let source = book.source_lines(0).unwrap()[0].clone();
    for invalid in ["", "  ", "two\nlines", "null\0byte"] {
        assert!(book.correct_translation(0, English, 0, invalid).is_err());
    }
    assert!(book.correct_translation(2, English, 0, "x").is_err());
    assert!(book.correct_translation(0, English, 999, "x").is_err());
    assert!(book.correct_translation(0, Japanese, 0, "x").is_err());
    assert_eq!(
        book.pages()[0].translation(English),
        snapshot.pages()[0].translation(English)
    );
    book.correct_translation(0, English, 0, "Aoba Ltd.")?;
    book.translate_all(English)?;
    assert!(
        book.pages()[0]
            .translation(English)
            .unwrap()
            .starts_with("Aoba Ltd.")
    );
    assert_eq!(
        book.pages()[0].translated_lines(English).unwrap()[0].bounds,
        source.bounds
    );
    assert_eq!(book.source_lines(0).unwrap()[0], source);
    assert_eq!(
        snapshot.pages()[0].translated_lines(English).unwrap()[0].text,
        "compact"
    );
    let corrected = root.join("corrected.pdf");
    book.save_translation(&corrected, English)?;
    let result = Document::open(&corrected)?;
    assert!(result.index.texts[0].contains("Aoba Ltd."));
    assert!(!result.index.texts[1].contains("Aoba Ltd."));
    book.set_translation_model(Standard);
    assert!(
        !book.pages()[0]
            .translation(English)
            .unwrap()
            .contains("Aoba Ltd.")
    );
    book.set_translation_model(Compact);
    assert!(
        book.pages()[0]
            .translation(English)
            .unwrap()
            .contains("Aoba Ltd.")
    );
    folium::files::process_book(book, folium::batch::Task::English, 0, Some(root))?;
    let doc = Document::open(root.join("001-input-en.pdf"))?;
    assert!(doc.index.texts.iter().all(|s| s.contains("standard")));
    Ok(())
}

#[test]
#[ignore = "requires translation/setup.sh compact"]
fn compact_bidirectional_and_layout() -> Result<()> {
    let translator = Translator::default().with_model(Compact);
    let cases = [
        (English, "契約金額は120,000円です。", "yen"),
        (Japanese, "The contract amount is 120,000 yen.", "円"),
    ];
    for (lang, text, unit) in cases {
        let lines = [folium::layout::Line {
            text: text.into(),
            bounds: [[12., 34.], [250., 20.]],
        }];
        let out = translator.translate_lines(&lines, lang)?;
        assert_eq!(out[0].bounds, lines[0].bounds);
        assert!(
            out[0].text.contains("120,000") && out[0].text.contains(unit),
            "{out:?}"
        );
    }
    Ok(())
}

#[test]
fn short_first_pass_retries_with_full_generation_budget() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("Hy-MT3-1.8B-Q4_K_M.gguf"), b"")?;
    let runner = root.join("llama-completion");
    fs::write(
        &runner,
        r#"#!/bin/sh
set -eu
/bin/cat >/dev/null
test "$FOLIUM_HY_MT3" = 1
case "$*" in
  *"--ctx-size 1024 --predict 512"*)
    test "$FOLIUM_FIRST_PASS" = 1
    echo 'partial' ;;
  *"--ctx-size 2048 --predict 1024"*)
    test -z "${FOLIUM_FIRST_PASS-}"
    echo 'full [end of text]' ;;
  *"--ctx-size 16384 --predict 8192"*)
    test -z "${FOLIUM_FIRST_PASS-}"
    echo 'maximum [end of text]' ;;
  *) exit 1 ;;
esac
"#,
    )?;
    fs::set_permissions(runner, fs::Permissions::from_mode(0o700))?;
    let translator = Translator::new(root);
    assert_eq!(translator.translate("例", English)?, "full");
    assert_eq!(
        translator.translate(&"例".repeat(1800), English)?,
        "maximum"
    );
    Ok(())
}
