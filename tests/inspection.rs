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
