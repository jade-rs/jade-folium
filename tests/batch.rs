#![cfg(target_os = "macos")]
use folium::batch::{Checkpoint, Outcome, Queue, Task};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Command {
    Start,
    Inspected,
    Failed,
    Pause,
    Restart,
}

#[test]
fn resume_after_each_pause_and_report_in_input_order() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let files = (1..=3)
        .map(|i| dir.path().join(format!("private-{i}.pdf")))
        .collect::<Vec<_>>();
    let mut queue = Queue::new(Task::Inspect, files.clone());
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for step in tenkei::read_trace(include_str!("../specs/batch.itf.json")).unwrap() {
        match serde_json::from_value(step.command)? {
            Command::Start => assert!(queue.results().is_empty()),
            Command::Inspected => queue.record(Outcome::Inspected {
                pages: 2,
                emails: 1,
                empty_pages: 0,
            }),
            Command::Failed => queue.record(Outcome::Failed),
            Command::Pause => (),
            Command::Restart => {
                Checkpoint::open(dir.path())?.save(&queue, None)?;
                drop(queue);
                let (restored, output) = Checkpoint::open(dir.path())?.load()?.unwrap();
                assert!(output.is_none());
                queue = restored;
            }
        }
        let path = dir.path().join(format!("report-{}.json", actual.len()));
        queue.save_report(&path)?;
        let report: Value = serde_json::from_slice(&fs::read(path)?)?;
        let rows = report["files"].as_array().unwrap();
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row["index"], i + 1);
        }
        let statuses = rows.iter().map(|row| &row["status"]).collect::<Vec<_>>();
        let next = queue
            .pending()
            .map_or(0, |p| files.iter().position(|f| f == p).unwrap() + 1);
        expected.push(step.expected);
        actual.push(json!({"nextFile":next,"statuses":statuses}));
    }
    tenkei::compare("batch.resume", &expected, &actual).unwrap();
    assert_eq!(queue.results().len(), 3);
    Ok(())
}

#[test]
fn snapshots_contain_only_file_numbers_and_metrics() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for (task, name, outcome, entry) in [
        (
            Task::Inspect,
            "inspect",
            Outcome::Inspected {
                pages: 3,
                emails: 2,
                empty_pages: 1,
            },
            json!({"index":1,"status":"inspected","pages":3,"emails":2,"empty_pages":1}),
        ),
        (
            Task::Ocr,
            "ocr",
            Outcome::Recognized {
                pages: 3,
                lines: 12,
            },
            json!({"index":1,"status":"recognized","pages":3,"lines":12}),
        ),
        (
            Task::English,
            "english",
            Outcome::Translated { pages: 3 },
            json!({"index":1,"status":"translated","pages":3}),
        ),
        (
            Task::Japanese,
            "japanese",
            Outcome::Translated { pages: 2 },
            json!({"index":1,"status":"translated","pages":2}),
        ),
    ] {
        let mut queue = Queue::new(task, vec![PathBuf::from("secret.pdf"); 3]);
        queue.record(outcome);
        queue.record(Outcome::Failed);
        let path = dir.path().join(format!("{name}.json"));
        queue.save_report(&path)?;
        queue.record(Outcome::Failed);
        assert!(queue.save_report(&path).is_err());
        let wrong = path.with_extension("pdf");
        assert!(queue.save_report(&wrong).is_err());
        assert!(!wrong.exists());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(path)?)?,
            json!({
                "task":name,
                "files":[entry,{"index":2,"status":"failed"},{"index":3,"status":"pending"}]
            })
        );
    }
    Ok(())
}

#[test]
fn checkpoint_is_private_exclusive_and_removed_on_completion() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let store = Checkpoint::open(dir)?;
    assert!(Checkpoint::open(dir).is_err());
    let mut queue = Queue::new(Task::Ocr, vec![dir.join("最初.pdf"), dir.join("次.pdf")]);
    queue.record(Outcome::Recognized { pages: 1, lines: 3 });
    store.save(&queue, Some(dir))?;
    let path = dir.join("pending.json");
    assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
    assert!(store.save(&queue, None).is_err());
    drop(store);
    let store = Checkpoint::open(dir)?;
    let (mut restored, output) = store.load()?.unwrap();
    assert_eq!(output.as_deref(), Some(dir));
    assert_eq!(restored.task(), Task::Ocr);
    assert_eq!(restored.pending(), queue.pending());
    assert_eq!(restored.results(), queue.results());
    restored.record(Outcome::Failed);
    store.save(&restored, Some(dir))?;
    assert!(store.load()?.is_none());
    fs::write(&path, b"{")?;
    assert!(store.load().is_err());
    Ok(())
}

#[test]
fn compact_translation_survives_restart() -> anyhow::Result<()> {
    for (task, name) in [
        (Task::EnglishCompact, "en-compact"),
        (Task::JapaneseCompact, "ja-compact"),
    ] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let mut queue = Queue::new(task, vec![root.join("a.pdf"), root.join("b.pdf")]);
        queue.record(Outcome::Translated { pages: 2 });
        Checkpoint::open(root)?.save(&queue, Some(root))?;
        let (resumed, _) = Checkpoint::open(root)?.load()?.unwrap();
        assert_eq!(resumed.task(), task);
        assert_eq!(resumed.pending(), queue.pending());
        assert_eq!(serde_json::to_value(task)?, name);
        assert_eq!(
            folium::files::output_name(resumed.pending().unwrap(), task, 1).unwrap(),
            PathBuf::from(format!("002-b-{name}.pdf"))
        );
    }
    Ok(())
}
