#![cfg(target_os = "macos")]
use anyhow::Result;
use folium_sdk::Workspace;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::MetadataExt,
    process::{Command, Stdio},
};

#[test]
fn manifest_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("in");
    let output = dir.path().join("out");
    fs::create_dir(&input)?;
    fs::create_dir(&output)?;
    assert!(
        Command::new("swift")
            .arg("../../examples/sample.swift")
            .arg(input.join("private.pdf"))
            .status()?
            .success()
    );
    let ws = Workspace::new(&input, &output)?;
    let row = |id: &str| json!({"id":id,"operation":"inspect","input":"private.pdf"}).to_string();
    let (mut expected, mut actual) = (vec![], vec![]);
    let mut receipt = None;
    for step in tenkei::read_trace(include_str!("../../../specs/runner.itf.json")).unwrap() {
        let op = step.command["op"].as_str().unwrap();
        let manifest = match op {
            "badRoots" => String::new(),
            "mixed" => format!(
                "{}\ninvalid\n{}\n{}\n{}\n",
                row("a"),
                "x".repeat(100_000),
                row("c").replace("private.pdf", "../other.pdf"),
                row("b")
            ),
            "restart" => format!("{}\n{}", row("a"), row("b")),
            "collision" => row("a").replace("inspect", "ocr"),
            "recovery" => row("c"),
            _ => unreachable!(),
        };
        let mut child = Command::new(env!("CARGO_BIN_EXE_folium-run"))
            .arg(&input)
            .arg(if op == "badRoots" { &input } else { &output })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(manifest.as_bytes())?;
        let result = child.wait_with_output()?;
        let stdout = String::from_utf8(result.stdout)?;
        assert!(!stdout.contains("private") && !stdout.contains('@'));
        let mut failures = 0;
        for (i, line) in stdout.lines().enumerate() {
            let v: Value = serde_json::from_str(line)?;
            assert_eq!(v["line"], i + 1);
            if let Some(error) = v.get("error") {
                assert_eq!(
                    error,
                    if op == "mixed" && matches!(i, 1 | 2) {
                        "request"
                    } else {
                        "job"
                    }
                );
                failures += 1;
            } else {
                let id = v["report"]["id"].as_str().unwrap();
                let sdk = ws.execute(&serde_json::from_str(&row(id))?)?;
                assert_eq!(json!(sdk), v["report"]);
            }
        }
        if op != "badRoots" {
            let current = output.join("a/receipt.json").metadata()?.ino();
            assert_eq!(*receipt.get_or_insert(current), current);
        }
        actual.push(json!({"code":result.status.code(),"rows":stdout.lines().count(),"failures":failures,"jobs":fs::read_dir(&output)?.count()}));
        expected.push(step.expected);
    }
    tenkei::compare("runner", &expected, &actual).unwrap();
    Ok(())
}
