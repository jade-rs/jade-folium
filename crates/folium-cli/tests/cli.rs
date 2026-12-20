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
