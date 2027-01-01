#![cfg(target_os = "macos")]
use folium::pdf::{Document, Hit, Inspection, inspect_masks, save_masks};
use std::{fs, process::Command};

#[test]
fn inspect_rendered_masks_before_saving() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("in.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let doc = Document::open(&input)?;
    let line = &doc.index.lines[0][0];
    let hits = [
        Hit {
            page: 0,
            text: line.text.clone(),
            bounds: line.bounds,
        },
        doc.index.hits[1].clone(),
        Hit {
            page: 1,
            text: String::new(),
            bounds: [[0.25, 0.6], [30.2, 17.4]],
        },
    ];
    assert!(inspect_masks(&doc.source, &hits).is_err());
    let path = dir.path().join("out.pdf");
    let mut invalid = hits.clone();
    invalid[0].bounds[0][0] = -1.;
    assert!(save_masks(&doc.source, &path, &invalid).is_err());
    assert!(save_masks(&doc.source, &path, &[]).is_err());
    assert!(!path.exists());
    let expected = Inspection { pages: 2, masks: 3 };
    assert_eq!(save_masks(&doc.source, &path, &hits)?, expected);
    let output = fs::read(&path)?;
    assert_eq!(inspect_masks(&output, &hits)?, expected);
    let mut offset = hits.clone();
    offset[2].bounds[0][0] += 5.;
    assert!(inspect_masks(&output, &offset).is_err());
    assert!(save_masks(&doc.source, &input, &hits).is_err());
    assert_eq!(fs::read(&input)?, *doc.source);
    Ok(())
}

#[test]
fn receipt_matches_the_export_without_source_text() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("secret.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let doc = Document::open(&input)?;
    let out = dir.path().join("out.pdf");
    let report = folium::pdf::save_with_report(
        &doc.source,
        &out,
        &doc.index.hits[1..],
        false,
        &Default::default(),
    )?;
    let path = dir.path().join("receipt.json");
    report.save(&path)?;
    assert!(report.save(&path).is_err());
    let json = fs::read_to_string(path)?;
    assert!(
        !json.contains("example.com")
            && !json.contains("secret")
            && !json.contains(dir.path().to_str().unwrap())
    );
    let data: serde_json::Value = serde_json::from_str(&json)?;
    let hash = Command::new("shasum")
        .args(["-a", "256"])
        .arg(&out)
        .output()?;
    assert!(hash.status.success());
    assert_eq!(
        data["output_sha256"],
        String::from_utf8(hash.stdout)?
            .split_whitespace()
            .next()
            .unwrap()
    );
    assert_eq!(data["masks_by_page"], serde_json::json!([0, 1]));
    assert_eq!(data["missed_content_assessed"], false);
    assert_eq!(
        report.inspection(),
        &inspect_masks(&fs::read(out)?, &doc.index.hits[1..])?
    );
    Ok(())
}
