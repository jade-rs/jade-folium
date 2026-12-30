use anyhow::{Result, bail, ensure};
use folium::{
    batch::{Outcome, Task},
    compare,
    files::process_file,
    pdf::{self, Document},
};
use serde_json::{Value, json};
use std::{ffi::OsString, path::Path, process::ExitCode};

const HELP: &str = "folium inspect PDF...
folium audit PDF...
folium ocr|en|ja|en-compact|ja-compact OUTPUT_DIR PDF...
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
