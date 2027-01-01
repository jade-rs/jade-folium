use anyhow::{Context, Result, bail, ensure};
use folium::{
    Book, Known, Language,
    batch::{Outcome, Task},
    compare,
    files::process_file,
    pdf::{self, Document, Fill, Hit, Kind, Look},
};
use folium_edit::{Edit, Editor, Format};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, ffi::OsString, fs::File, io, path::Path, process::ExitCode};

const HELP: &str = "folium inspect PDF...
folium audit PDF...
folium ocr|en|ja|en-compact|ja-compact OUTPUT_DIR PDF...
folium check PDF...
folium edit EDITS.json INPUT.pdf OUTPUT.pdf
folium candidates PDF...
folium redact RULES.json INPUT.pdf OUTPUT.pdf
folium retranslate en|ja OLD.pdf OLD-TRANSLATED.pdf NEW.pdf OUTPUT.pdf
folium export docx|xlsx|md OUTPUT_DIR PDF...
folium compare|compare-ocr BEFORE.pdf AFTER.pdf
folium license status|remove
folium license activate LICENSE.json

処理結果を入力順に 1 行ずつ JSON で出力します。ファイル番号とページ番号は 1 から始まります。";

/// Report where hidden content is, but not the content: the output may end up in a log.
fn audit(path: &Path) -> Result<Value> {
    let audit = pdf::audit(&Document::open(path)?.source)?;
    let numbers = |pages: &[usize]| pages.iter().map(|page| page + 1).collect::<Vec<_>>();
    let findings: Vec<_> = audit
        .findings
        .iter()
        .map(|finding| {
            json!({
                "kind": finding.kind, "page": finding.page.map(|page| page + 1),
                "bounds": finding.bounds, "characters": finding.text.chars().count()
            })
        })
        .collect();
    Ok(json!({
        "status": "audited", "pages": audit.pages, "findings": findings,
        "image_only_pages": numbers(&audit.image_only_pages)
    }))
}

/// Places where amounts disagree or letters look misread. Like `audit`, without the text itself.
fn check(path: &Path) -> Result<Value> {
    let lines = Document::open(path)?.index.lines;
    let mut findings = folium_check::amounts(&lines);
    findings.extend(folium_check::misreadings(&lines));
    let findings: Vec<_> = findings
        .iter()
        .map(|f| json!({"kind": f.kind, "page": f.page + 1, "bounds": f.bounds}))
        .collect();
    Ok(json!({"status": "checked", "pages": lines.len(), "findings": findings}))
}

/// Words that a redaction usually covers. Without the text itself, like `audit`.
fn candidates(path: &Path) -> Result<Value> {
    let document = Document::open(path)?;
    let found: Vec<_> = document
        .candidates
        .iter()
        .map(|c| {
            json!({
                "kind": c.kind, "page": c.page + 1, "areas": c.areas,
                "characters": c.text.chars().count()
            })
        })
        .collect();
    Ok(json!({"status": "searched", "pages": document.index.pages, "candidates": found}))
}

/// What to remove. Pages are numbered from 1.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Rules {
    /// Every candidate of these kinds.
    kinds: Vec<Kind>,
    /// Every place where these words appear.
    words: Vec<String>,
    areas: Vec<Hit>,
    /// Turn every page into an image.
    images: bool,
    /// `black`, `gray` or `white`.
    fill: Fill,
    /// Written into the boxes, such as the reason.
    label: String,
}

/// Remove everything the rules select or write nothing.
fn redact(rules: &Path, input: &Path, output: &Path) -> Result<Value> {
    let rules: Rules = serde_json::from_reader(io::BufReader::new(File::open(rules)?))
        .context("墨消しの指定の JSON を読み込めません")?;
    let document = Document::open(input)?;
    let mut hits = Vec::new();
    for mut area in rules.areas {
        area.page = area
            .page
            .checked_sub(1)
            .context("ページ番号は 1 から始まります")?;
        hits.push(area);
    }
    let kinds = document
        .candidates
        .iter()
        .filter(|c| c.kind.is_some_and(|kind| rules.kinds.contains(&kind)));
    let found = pdf::find_words(&document.source, &rules.words)?;
    for (index, places) in found.iter().enumerate() {
        // A word that is not found may be misspelled, or drawn as an image.
        ensure!(!places.is_empty(), "{} 番目の語が見つかりません", index + 1);
    }
    for found in kinds.chain(found.iter().flatten()) {
        for &bounds in &found.areas {
            let hit = Hit {
                page: found.page,
                text: String::new(),
                bounds,
            };
            if !hits.contains(&hit) {
                hits.push(hit);
            }
        }
    }
    let look = Look {
        fill: rules.fill,
        label: rules.label,
    };
    let report = pdf::save_with_report(&document.source, output, &hits, rules.images, &look)?;
    let mut result = report.to_json();
    result["status"] = json!("redacted");
    Ok(result)
}

/// Apply every edit or write nothing.
fn edit(edits: &Path, input: &Path, output: &Path) -> Result<Value> {
    let edits: Vec<Edit> = serde_json::from_reader(io::BufReader::new(File::open(edits)?))
        .context("編集内容の JSON を読み込めません")?;
    let mut editor = Editor::new(&Document::open(input)?.source)?;
    let count = edits.len();
    let mut fonts = BTreeSet::new();
    for (index, edit) in edits.into_iter().enumerate() {
        let used = editor.apply(edit);
        fonts.extend(used.with_context(|| format!("{} 件目の編集に失敗しました", index + 1))?);
    }
    editor.save(output)?;
    Ok(json!({
        "status": "edited", "edits": count, "pages": editor.pages().len(),
        "substituted_fonts": fonts
    }))
}

fn export(format: Format, directory: &Path, index: usize, path: &Path) -> Result<Value> {
    let editor = Editor::new(&Document::open(path)?.source)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("{:03}-{stem}.{}", index + 1, format.extension());
    editor.export(format, &directory.join(&name))?;
    Ok(json!({"status": "exported", "pages": editor.pages().len(), "output": name}))
}

fn run(args: &[OsString]) -> Result<ExitCode> {
    let (command, rest) = args
        .split_first()
        .map_or(("", &[][..]), |(s, r)| (s.to_str().unwrap_or(""), r));
    let (task, directory, paths) = match (command, rest) {
        ("--help" | "-h", []) => {
            println!("{HELP}");
            return Ok(ExitCode::SUCCESS);
        }
        ("--version", []) => {
            println!(
                "folium {}",
                option_env!("FOLIUM_PACKAGE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
            );
            return Ok(ExitCode::SUCCESS);
        }
        ("license", [op, params @ ..]) => {
            let store = folium_license::Store::local()?;
            let status = match (op.to_str(), params) {
                (Some("status"), []) => store.status()?,
                (Some("activate"), [path]) => store.activate(Path::new(path))?,
                (Some("remove"), []) => store.remove()?,
                _ => bail!("{HELP}"),
            };
            println!("{}", json!(status));
            return Ok(ExitCode::SUCCESS);
        }
        ("compare" | "compare-ocr", [a, b]) => {
            let before = Document::open(a)?;
            let after = Document::open(b)?;
            let changes = if command == "compare-ocr" {
                compare::compare_with_ocr(&before, &after, &Default::default())?
            } else {
                compare::compare(&before, &after)?
            };
            for change in changes {
                println!(
                    "{}",
                    json!({
                        "before": change.before.map(|p| p+1), "after": change.after.map(|p| p+1),
                        "removed_lines": change.removed.len(), "added_lines": change.added.len()
                    })
                );
            }
            return Ok(ExitCode::SUCCESS);
        }
        ("audit", paths @ [_, ..]) => {
            return Ok(report(paths, |_, path| audit(path)));
        }
        ("check", paths @ [_, ..]) => {
            return Ok(report(paths, |_, path| check(path)));
        }
        ("candidates", paths @ [_, ..]) => {
            return Ok(report(paths, |_, path| candidates(path)));
        }
        ("redact", [rules, input, output]) => {
            println!(
                "{}",
                redact(rules.as_ref(), input.as_ref(), output.as_ref())?
            );
            return Ok(ExitCode::SUCCESS);
        }
        ("edit", [edits, input, output]) => {
            println!("{}", edit(edits.as_ref(), input.as_ref(), output.as_ref())?);
            return Ok(ExitCode::SUCCESS);
        }
        ("retranslate", [lang, old, translated, new, output]) => {
            let lang = match lang.to_str() {
                Some("en") => Language::English,
                Some("ja") => Language::Japanese,
                _ => bail!("{HELP}"),
            };
            let known = Known::from_files(&Document::open(old)?, &Document::open(translated)?)?;
            let mut book = Book::open(new)?;
            let lines = book.translate_changes(&known, lang, |_| true)?;
            book.save_translation(output, lang)?;
            println!(
                "{}",
                json!({"status": "translated", "translated_lines": lines})
            );
            return Ok(ExitCode::SUCCESS);
        }
        ("export", [format, out, paths @ ..]) if !paths.is_empty() => {
            let format = match format.to_str() {
                Some("docx") => Format::Word,
                Some("xlsx") => Format::Excel,
                Some("md") => Format::Markdown,
                _ => bail!("{HELP}"),
            };
            return Ok(report(paths, |index, path| {
                export(format, out.as_ref(), index, path)
            }));
        }
        ("inspect", [_, ..]) => (Task::Inspect, None, rest),
        ("ocr" | "en" | "ja" | "en-compact" | "ja-compact", [out, paths @ ..])
            if !paths.is_empty() =>
        {
            let task = match command {
                "ocr" => Task::Ocr,
                "en" => Task::English,
                "en-compact" => Task::EnglishCompact,
                "ja-compact" => Task::JapaneseCompact,
                _ => Task::Japanese,
            };
            ensure!(
                Path::new(out).is_dir(),
                "出力先には既存のフォルダを指定してください"
            );
            (task, Some(Path::new(out)), paths)
        }
        _ => bail!("{HELP}"),
    };
    Ok(report(paths, |index, path| {
        Ok(json!(process_file(path, task, index, directory)?))
    }))
}

/// Print one line for each file, including the files that fail.
fn report(paths: &[OsString], process: impl Fn(usize, &Path) -> Result<Value>) -> ExitCode {
    let mut code = ExitCode::SUCCESS;
    for (index, path) in paths.iter().enumerate() {
        let mut entry = process(index, Path::new(path)).unwrap_or_else(|err| {
            code = ExitCode::FAILURE;
            eprintln!("{} 件目の処理失敗　{err}", index + 1);
            json!(Outcome::Failed)
        });
        entry["index"] = json!(index + 1);
        println!("{entry}");
    }
    code
}

fn main() -> ExitCode {
    run(&std::env::args_os().skip(1).collect::<Vec<_>>()).unwrap_or_else(|err| {
        eprintln!("{err:#}");
        ExitCode::from(2)
    })
}
