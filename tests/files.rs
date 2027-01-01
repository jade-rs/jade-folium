#![cfg(target_os = "macos")]
use folium::{
    batch::{Checkpoint, Outcome, Queue, Task},
    files::{output_name, process_file},
    pdf::Document,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn sample(dir: &Path) -> anyhow::Result<PathBuf> {
    let input = dir.join("input.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    Ok(input)
}

#[test]
fn inspect_multiple_pdfs_across_a_pause_and_a_bad_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = sample(dir.path())?;
    let broken = dir.path().join("invalid.pdf");
    fs::write(&broken, b"Invalid")?;
    let scan = dir.path().join("scan.pdf");
    let source = folium::pdf::Document::open(&input)?;
    folium::pdf::save_with_report(
        &source.source,
        &scan,
        &source.index.hits[..1],
        true,
        &Default::default(),
    )?;
    let mut q = Queue::new(Task::Inspect, vec![input.clone(), broken, scan]);
    q.record(process_file(q.pending().unwrap(), q.task(), 0, None)?);
    fs::remove_file(input)?;
    Checkpoint::open(dir.path())?.save(&q, None)?;
    drop(q);
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "resume_worker"])
        .env("FOLIUM_TEST_RESTART", dir.path())
        .status()?;
    assert!(status.success());
    assert!(Checkpoint::open(dir.path())?.load()?.is_none());
    let rows: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join("results.json"))?)?;
    assert_eq!(rows["files"][0]["emails"], 2);
    assert_eq!(rows["files"][1]["status"], "failed");
    assert_eq!(rows["files"][2]["empty_pages"], 2);
    Ok(())
}

#[test]
fn resume_worker() -> anyhow::Result<()> {
    let Some(folder) = std::env::var_os("FOLIUM_TEST_RESTART") else {
        return Ok(());
    };
    let dir = PathBuf::from(folder);
    let store = Checkpoint::open(&dir)?;
    let (mut resumed, _) = store.load()?.unwrap();
    assert_eq!(resumed.results().len(), 1);
    let run = |queue: &mut Queue| {
        let result = process_file(
            queue.pending().unwrap(),
            queue.task(),
            queue.results().len(),
            None,
        );
        queue.record(result.unwrap_or(Outcome::Failed));
    };
    while resumed.pending().is_some() {
        run(&mut resumed);
        store.save(&resumed, None)?;
    }
    assert_eq!(
        resumed.results(),
        &[
            Outcome::Inspected {
                pages: 2,
                emails: 2,
                empty_pages: 0
            },
            Outcome::Failed,
            Outcome::Inspected {
                pages: 2,
                emails: 0,
                empty_pages: 2
            }
        ]
    );
    resumed.save_report(&dir.join("results.json"))?;
    Ok(())
}

#[test]
#[ignore = "requires OCR and translation runtimes"]
fn batch_output_content_and_no_clobber() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = sample(dir.path())?;
    let process = |task| process_file(&input, task, 0, Some(dir.path()));
    let path = |task| dir.path().join(output_name(&input, task, 0).unwrap());
    assert!(matches!(
        process(Task::Ocr)?,
        Outcome::Recognized {
            pages: 2,
            lines: 1..
        }
    ));
    let text = fs::read_to_string(path(Task::Ocr))?;
    let (a, b) = text.split_once('\x0c').unwrap();
    assert!(a.contains("120,000") && b.contains("2027"));
    assert!(process(Task::Ocr).is_err());
    assert_eq!(process(Task::English)?, Outcome::Translated { pages: 2 });
    let pdf = Document::open(path(Task::English))?;
    assert!(pdf.index.texts[0].contains("120,000") && pdf.index.texts[1].contains("billing"));
    assert!(process(Task::English).is_err());
    Ok(())
}
