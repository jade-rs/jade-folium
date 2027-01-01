#![cfg(target_os = "macos")]
use folium::batch::{Outcome, Queue, Task};
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn gui_queue_and_cli_agree() -> anyhow::Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir()?;
    let sample = dir.path().join("sample.pdf");
    let revision = dir.path().join("revision.pdf");
    let broken = dir.path().join("bad.pdf");
    fs::write(&broken, b"broken")?;
    for (fixture, out) in [("sample", &sample), ("revision", &revision)] {
        assert!(
            Command::new("swift")
                .arg(root.join(format!("examples/{fixture}.swift")))
                .arg(out)
                .status()?
                .success()
        );
    }
    let (mut expected, mut actual) = (vec![], vec![]);
    for step in tenkei::read_trace(include_str!("../../../specs/cli.itf.json")).unwrap() {
        let op = step.command["op"].as_str().unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_folium"));
        let inspect = matches!(op, "inspect" | "mixed");
        let mut files = vec![sample.clone(), revision.clone()];
        if op == "mixed" {
            files.insert(1, broken.clone());
        }
        let result = cmd
            .arg(if inspect { "inspect" } else { op })
            .args(&files)
            .output()?;
        let stdout = String::from_utf8(result.stdout)?;
        assert!(!stdout.contains("sample") && !stdout.contains("@"));
        let rows = stdout
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<Result<Vec<_>, _>>()?;
        if inspect {
            let mut queue = Queue::new(Task::Inspect, files);
            while let Some(input) = queue.pending() {
                queue.record(
                    folium::files::process_file(input, queue.task(), queue.results().len(), None)
                        .unwrap_or(Outcome::Failed),
                );
            }
            let report = dir.path().join(format!("{op}.json"));
            queue.save_report(&report)?;
            assert_eq!(
                json!(rows),
                serde_json::from_slice::<Value>(&fs::read(report)?)?["files"]
            );
        } else if op == "compare" {
            assert_eq!(rows[0]["before"], 1);
            assert_eq!(rows[0]["removed_lines"], 1);
            assert_eq!(rows[1]["before"], Value::Null);
            assert_eq!(rows[1]["after"], 2);
        }
        actual.push(json!({"code":result.status.code(),"rows":rows.len(),"pages":rows.iter().filter_map(|v|v["pages"].as_u64()).sum::<u64>(),"failures":rows.iter().filter(|v|v["status"]=="failed").count()}));
        expected.push(step.expected);
    }
    tenkei::compare("cli", &expected, &actual).unwrap();
    Ok(())
}

#[test]
fn license_commands_use_the_current_profile() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let invalid = home.path().join("bad.json");
    fs::write(&invalid, b"{}")?;
    for op in ["status", "activate", "remove"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_folium"));
        cmd.env("HOME", home.path()).args(["license", op]);
        if op == "activate" {
            assert!(!cmd.arg(&invalid).output()?.status.success());
        } else {
            let result = cmd.output()?;
            assert!(result.status.success());
            assert_eq!(
                serde_json::from_slice::<Value>(&result.stdout)?,
                json!({"status":"missing"})
            );
        }
    }
    Ok(())
}

#[test]
fn audit_locates_hidden_content_without_printing_it() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let covered = dir.path().join("covered.pdf");
    let broken = dir.path().join("bad.pdf");
    // No cross-reference table. Readers rebuild one by scanning for objects.
    let content = "BT /F 20 Tf 40 100 Td (SECRET) Tj ET 0 g 30 90 140 40 re f";
    fs::write(
        &covered,
        format!(
            "%PDF-1.4
1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj
2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj
3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R
/Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>> endobj
4 0 obj <</Length {}>> stream
{content}
endstream endobj
trailer <</Root 1 0 R>>
",
            content.len()
        ),
    )?;
    fs::write(&broken, b"broken")?;
    let result = Command::new(env!("CARGO_BIN_EXE_folium"))
        .arg("audit")
        .args([&covered, &broken])
        .output()?;
    assert_eq!(result.status.code(), Some(1));
    let stdout = String::from_utf8(result.stdout)?;
    assert!(!stdout.contains("SECRET"));
    let rows = stdout
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    let finding = &rows[0]["findings"][0];
    assert_eq!(finding["kind"], "covered_text");
    assert_eq!(
        (&finding["page"], &finding["characters"]),
        (&json!(1), &json!(6))
    );
    assert_eq!(rows[1], json!({"status": "failed", "index": 2}));
    Ok(())
}

#[test]
fn a_file_is_edited_checked_and_exported() -> anyhow::Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir()?;
    let path = |name: &str| dir.path().join(name);
    let status = Command::new("swift")
        .arg(root.join("examples/sample.swift"))
        .arg(path("in.pdf"))
        .status()?;
    assert!(status.success());
    let run = |args: &[&str]| -> anyhow::Result<(bool, Value)> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_folium"));
        let out = command.current_dir(dir.path()).args(args).output()?;
        let value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        Ok((out.status.success(), value))
    };
    let rows = [
        ("小計", "100,000"),
        ("消費税", "10,000"),
        ("合計", "120,000"),
    ];
    let mut edits = vec![json!({"replace_all": {"find": "青葉", "with": "若葉"}})];
    for (i, (label, amount)) in rows.iter().enumerate() {
        for (x, text) in [(300., label), (400., amount)] {
            edits.push(json!({"add_text": {
                "page": 1, "bounds": [[x, 200. - 20. * i as f32], [90., 16.]],
                "text": text, "style": {"size": 11.}
            }}));
        }
    }
    fs::write(path("edits.json"), serde_json::to_vec(&edits)?)?;
    let (done, report) = run(&["edit", "edits.json", "in.pdf", "out.pdf"])?;
    assert!(done && report["edits"] == 7, "{report}");
    let (done, _) = run(&["edit", "edits.json", "in.pdf", "out.pdf"])?;
    assert!(!done, "an existing file is kept");

    let (done, report) = run(&["check", "out.pdf"])?;
    assert!(done);
    assert_eq!(report["findings"][0]["kind"], "total", "{report}");
    assert_eq!(report["findings"][0]["page"], 2);

    let (done, report) = run(&["export", "md", ".", "out.pdf"])?;
    assert!(done);
    let text = fs::read_to_string(path(report["output"].as_str().unwrap()))?;
    assert!(text.contains("若葉") && !text.contains("青葉"), "{text}");
    Ok(())
}

#[test]
fn redact_by_rules_without_repeating_the_text() -> anyhow::Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir()?;
    let path = |name: &str| dir.path().join(name);
    let made = Command::new("swift")
        .arg(root.join("examples/sample.swift"))
        .arg(path("in.pdf"))
        .status()?;
    assert!(made.success());
    let run = |rules: Value, out: &str| -> anyhow::Result<_> {
        fs::write(path("rules.json"), rules.to_string())?;
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_folium"));
        cmd.arg("redact");
        Ok(cmd
            .args([path("rules.json"), path("in.pdf"), path(out)])
            .output()?)
    };

    let done = run(json!({"kinds": ["email"], "words": ["120,000"]}), "out.pdf")?;
    let stdout = String::from_utf8(done.stdout)?;
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    assert!(!stdout.contains('@') && !stdout.contains("120,000"));
    assert_eq!(
        serde_json::from_str::<Value>(&stdout)?["status"],
        "redacted"
    );
    let text = folium::pdf::Document::open(path("out.pdf"))?
        .index
        .texts
        .concat();
    assert!(!text.contains("@example.com") && !text.contains("120,000"));
    assert!(!text.trim().is_empty());

    // A word that is nowhere may be misspelled, so nothing is written.
    for rules in [
        json!({"kinds": ["email"], "words": ["存在しない語"]}),
        json!({"areas": [{"page": 0, "bounds": [[0, 0], [10, 10]]}]}),
        json!({"kind": ["email"]}),
        json!({}),
    ] {
        assert!(!run(rules, "none.pdf")?.status.success());
        assert!(!path("none.pdf").exists());
    }
    Ok(())
}
