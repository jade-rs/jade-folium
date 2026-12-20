use folium::{
    batch::{Outcome, Queue, Task},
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
    folium::pdf::save(&fs::read(&input)?, &scan, &[0])?;
    let mut q = Queue::new(Task::Inspect, vec![input.clone(), broken, scan]);
    let run = |queue: &mut Queue| {
        let result = process_file(
            queue.pending().unwrap(),
            queue.task(),
            queue.results().len(),
            None,
        );
        queue.record(result.unwrap_or(Outcome::Failed));
    };
    run(&mut q);
    fs::remove_file(input)?;
    let mut resumed = q.clone();
    while resumed.pending().is_some() {
        run(&mut resumed);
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
    let out = dir.path().join("results.json");
    resumed.save_report(&out)?;
    let rows: serde_json::Value = serde_json::from_slice(&fs::read(out)?)?;
    assert_eq!(rows["files"][1]["status"], "failed");
    assert_eq!(rows["files"][2]["empty_pages"], 2);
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
