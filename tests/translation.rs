#![cfg(target_os = "macos")]
use anyhow::Result;
use folium::{
    Book, Engines, Known,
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

#[test]
fn timeout_retries_only_the_unfinished_page() -> Result<()> {
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let input = root.join("sample.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    fs::create_dir(root.join("release"))?;
    fs::write(root.join("Hy-MT3-1.8B-Q4_K_M.gguf"), b"")?;
    for (name, body) in [
        (
            "release/ndlocr-lite-rs",
            r#"
for trace in "$@"; do :; done
echo '{"width":100,"height":100,"body":"会社","stages":{"reading_order":[{"text":"会社","bbox":[10,10,80,20]}]}}' > "$trace"
"#,
        ),
        (
            "llama-completion",
            r#"
/bin/cat >/dev/null
echo 'Company [end of text]'
"#,
        ),
    ] {
        let path = root.join(name);
        // Even a complete-looking response must be discarded until exit.
        let script = format!(
            r#"#!/bin/sh
set -eu
echo call >> "$0.log"
{body}
if [ "$(/usr/bin/wc -l < "$0.log")" -eq 2 ]; then exec /bin/sleep 12; fi
"#
        );
        fs::write(&path, script)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
    }
    let limit = Duration::from_secs(1);
    let mut book = Book::with_engines(
        &input,
        Engines {
            ocr: folium::ocr::Ocr::new(root).with_timeout(limit),
            translator: Translator::new(root).with_timeout(limit),
            ..Default::default()
        },
    )?;
    let (mut expected, mut actual) = (vec![], vec![]);
    for (i, step) in tenkei::read_trace(include_str!("../specs/retry.itf.json"))
        .unwrap()
        .into_iter()
        .enumerate()
    {
        let result = match step.command["operation"].as_str().unwrap() {
            "open" => Ok(()),
            "ocr" => book.ocr_all(),
            "translate" => book.translate_all(English),
            _ => unreachable!(),
        };
        if let Err(error) = &result {
            assert!(format!("{error:#}").contains("制限時間"), "{error:#}");
            assert!(error.to_string().contains("2 ページ目"));
        }
        let path = root.join(format!("export-{i}.pdf"));
        let saved = book.save_translation(&path, English).is_ok();
        assert_eq!(saved, path.exists());
        actual.push(json!({
            "ocr": book.pages().iter().filter(|page| page.has_ocr()).count(),
            "translated": book.translated_count(English),
            "failed": result.is_err(), "canSave": saved,
        }));
        expected.push(step.expected);
    }
    tenkei::compare("retry", &expected, &actual).unwrap();
    for log in ["release/ndlocr-lite-rs.log", "llama-completion.log"] {
        assert_eq!(fs::read_to_string(root.join(log))?.lines().count(), 3);
    }
    Ok(())
}

#[test]
fn a_revision_keeps_earlier_translations_and_translates_the_rest() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    for name in ["sample", "revision"] {
        let script = format!("examples/{name}.swift");
        let status = Command::new("swift")
            .arg(script)
            .arg(root.join(format!("{name}.pdf")))
            .status()?;
        assert!(status.success());
    }
    fs::write(root.join("Hy-MT3-1.8B-Q4_K_M.gguf"), b"")?;
    let runner = root.join("llama-completion");
    fs::write(
        &runner,
        "#!/bin/sh\nset -eu\n/bin/cat >> \"$0.log\"\necho 'Translated [end of text]'\n",
    )?;
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o700))?;
    let open = |name: &str| {
        Book::with_engines(
            root.join(name),
            Engines {
                translator: Translator::new(root),
                ..Default::default()
            },
        )
    };
    let mut before = open("sample.pdf")?;
    let mut after = open("revision.pdf")?;
    assert!(
        after
            .translate_changes(&before.known_translations(English), English, |_| true)
            .is_err()
    );
    before.translate_all(English)?;
    before.correct_translation(0, English, 0, "Service agreement")?;
    let known: Vec<_> = (0..before.pages().len())
        .flat_map(|page| before.source_lines(page).unwrap().to_vec())
        .map(|line| line.text)
        .collect();
    let log = root.join("llama-completion.log");
    fs::remove_file(&log)?;

    let known_lines = before.known_translations(English);
    let count = after.translate_changes(&known_lines, English, |_| true)?;
    let sent = fs::read_to_string(&log)?;
    let mut fresh = 0;
    for page in 0..after.pages().len() {
        let source = after.source_lines(page).unwrap();
        let done = after.pages()[page].translated_lines(English).unwrap();
        assert_eq!(source.len(), done.len());
        for (source, done) in source.iter().zip(done) {
            assert_eq!(source.bounds, done.bounds);
            if known.contains(&source.text) {
                assert!(!sent.contains(&source.text), "{}", source.text);
            } else {
                fresh += 1;
            }
        }
    }
    assert!(fresh > 0 && count == fresh, "{count} {fresh}");
    assert!(
        after.pages()[0]
            .translation(English)
            .unwrap()
            .starts_with("Service agreement")
    );

    // The saved files of the earlier version are enough.
    let copy = root.join("en.pdf");
    before.save_translation(&copy, English)?;
    let original = Document::open(root.join("sample.pdf"))?;
    let known_lines = Known::from_files(&original, &Document::open(&copy)?)?;
    let mut again = open("revision.pdf")?;
    let count = again.translate_changes(&known_lines, English, |_| true)?;
    assert_eq!(count, fresh);
    for page in 0..after.pages().len() {
        assert_eq!(
            again.pages()[page].translation(English),
            after.pages()[page].translation(English)
        );
    }
    Ok(())
}
