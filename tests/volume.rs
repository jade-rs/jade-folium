#![cfg(target_os = "macos")]
use folium::{
    batch::{Checkpoint, Queue, Task},
    files::process_file,
};
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
#[ignore = "inspects 100 two-page PDFs"]
fn restart_large_batch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let sample = dir.path().join("sample.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&sample)
            .status()?
            .success()
    );
    let mut files = Vec::new();
    for i in 1..=100 {
        let path = dir.path().join(format!("{i}.pdf"));
        fs::copy(&sample, &path)?;
        files.push(path);
    }
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    Checkpoint::open(dir.path())?.save(&Queue::new(Task::Inspect, files), None)?;
    for step in tenkei::read_trace(include_str!("../specs/volume.itf.json")).unwrap() {
        let store = Checkpoint::open(dir.path())?;
        let (mut queue, _) = store.load()?.unwrap();
        for _ in 0..step.command["count"].as_u64().unwrap() {
            let outcome = process_file(
                queue.pending().unwrap(),
                queue.task(),
                queue.results().len(),
                None,
            )?;
            queue.record(outcome);
            store.save(&queue, None)?;
        }
        let path = dir.path().join(format!("{}.json", actual.len()));
        queue.save_report(&path)?;
        let report: Value = serde_json::from_slice(&fs::read(path)?)?;
        let rows = report["files"].as_array().unwrap();
        let pages: u64 = rows.iter().filter_map(|row| row["pages"].as_u64()).sum();
        actual.push(json!({
            "completed": rows.iter().filter(|r| r["status"] == "inspected").count(),
            "pages": pages,
            "pending": rows.iter().filter(|r| r["status"] == "pending").count(),
            "saved": store.load()?.is_some(),
        }));
        expected.push(step.expected);
    }
    tenkei::compare("batch.volume", &expected, &actual).unwrap();
    Ok(())
}
