#![cfg(target_os = "macos")]
use anyhow::Result;
use folium_sdk::{Operation, Request, Workspace};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
    process::Command,
    thread,
};

fn fixture() -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("in");
    fs::create_dir_all(input.join("docs"))?;
    fs::create_dir(dir.path().join("out"))?;
    assert!(
        Command::new("swift")
            .arg("../../examples/sample.swift")
            .arg(input.join("docs/sample.pdf"))
            .status()?
            .success()
    );
    Ok(dir)
}

fn request() -> Request {
    Request {
        id: "job-1".into(),
        operation: Operation::Inspect,
        input: "docs/sample.pdf".into(),
    }
}

#[test]
fn replay_and_boundaries() -> Result<()> {
    let dir = fixture()?;
    let input = dir.path().join("in");
    let output = dir.path().join("out");
    let outside = dir.path().join("outside.pdf");
    fs::copy(input.join("docs/sample.pdf"), &outside)?;
    symlink(&outside, input.join("link.pdf"))?;
    symlink(dir.path(), input.join("linked"))?;
    fs::hard_link(&outside, input.join("hard.pdf"))?;
    fs::write(input.join("broken.pdf"), b"broken")?;
    assert!(Workspace::new(&input, &input).is_err());
    assert!(Workspace::new(&input, &input.join("docs")).is_err());
    assert!(Workspace::new(&input.join("docs"), &input).is_err());
    let mut workspace = Workspace::new(&input, &output)?;
    let (mut expected, mut actual) = (vec![], vec![]);
    let mut inode = None;
    for step in tenkei::read_trace(include_str!("../../../specs/sdk.itf.json")).unwrap() {
        let mut req = request();
        let op = step.command["op"].as_str().unwrap();
        match op {
            "escape" => req.input = "../outside.pdf".into(),
            "absolute" => req.input = outside.to_str().unwrap().into(),
            "link" => req.input = "link.pdf".into(),
            "linkedDir" => req.input = "linked/outside.pdf".into(),
            "hardlink" => req.input = "hard.pdf".into(),
            "invalidId" => req.id = "../escape".into(),
            "broken" => req.input = "broken.pdf".into(),
            "inspect" => (),
            "restart" => workspace = Workspace::new(&input, &output)?,
            "conflict" => req.operation = Operation::En,
            "changed" => {
                let mut bytes = fs::read(&outside)?;
                bytes.push(b'\n');
                fs::write(input.join(&req.input), bytes)?;
            }
            "concurrent" => req.id = "job-2".into(),
            _ => unreachable!(),
        }
        let result = if op == "concurrent" {
            thread::scope(|scope| {
                let pending = scope.spawn(|| workspace.execute(&req));
                let other = workspace.execute(&req)?;
                let first = pending.join().unwrap()?;
                assert_eq!(first, other);
                Ok(first)
            })
        } else {
            workspace.execute(&req)
        };
        if output.join("job-1").exists() {
            let receipt = output.join("job-1/receipt.json");
            let current = receipt.metadata()?.ino();
            assert_eq!(*inode.get_or_insert(current), current);
            let text = fs::read_to_string(receipt)?;
            assert!(!text.contains("sample") && !text.contains('@'));
        }
        let pages = json!(result.as_ref().ok())["pages"].as_u64().unwrap_or(0);
        actual.push(
            json!({"accepted":result.is_ok(),"jobs":fs::read_dir(&output)?.count(),"pages":pages}),
        );
        expected.push(step.expected);
    }
    tenkei::compare("sdk", &expected, &actual).unwrap();
    assert!(!dir.path().join("escape").exists());
    Ok(())
}

#[test]
#[ignore = "requires local OCR"]
fn verify_artifact_before_replay() -> Result<()> {
    let dir = fixture()?;
    let output = dir.path().join("out");
    let ws = Workspace::new(&dir.path().join("in"), &output)?;
    let req = Request {
        operation: Operation::Ocr,
        ..request()
    };
    let result = ws.execute(&req)?;
    let path = output.join(&req.id).join(result.artifact.as_ref().unwrap());
    assert!(!fs::read_to_string(&path)?.is_empty());
    let inode = path.metadata()?.ino();
    assert_eq!(result, ws.execute(&req)?);
    assert_eq!(path.metadata()?.ino(), inode);
    fs::write(&path, b"changed")?;
    assert!(ws.execute(&req).is_err());
    assert_eq!(fs::read(&path)?, b"changed");
    Ok(())
}

#[test]
#[ignore = "requires translation/setup.sh compact"]
fn compact_job_replay_keeps_model_identity() -> Result<()> {
    let dir = fixture()?;
    let output = dir.path().join("out");
    let ws = Workspace::new(&dir.path().join("in"), &output)?;
    let mut req = Request {
        operation: Operation::EnCompact,
        ..request()
    };
    let report = ws.execute(&req)?;
    let artifact = report.artifact.as_ref().unwrap();
    assert_eq!(artifact, std::path::Path::new("001-source-en-compact.pdf"));
    let path = output.join(&req.id).join(artifact);
    let pdf = folium::pdf::Document::open(&path)?;
    assert_eq!(pdf.index.pages, 2);
    assert!(pdf.index.texts[0].contains("120,000"));
    let inode = path.metadata()?.ino();
    assert_eq!(ws.execute(&req)?, report);
    req.operation = Operation::En;
    assert!(ws.execute(&req).is_err());
    assert_eq!(path.metadata()?.ino(), inode);
    Ok(())
}
