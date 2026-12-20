use serde_json::{Value, json};
use std::{path::PathBuf, process::Command};

#[test]
#[ignore = "build two packages with scripts/verify-package.sh"]
fn upgrade_metadata_and_relocated_tools() -> anyhow::Result<()> {
    let packages = PathBuf::from(std::env::var_os("FOLIUM_PACKAGE_DIR").unwrap());
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("input.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let (mut expected, mut actual) = (vec![], vec![]);
    for step in tenkei::read_trace(include_str!("../specs/deploy.itf.json")).unwrap() {
        let version = step.command["version"].as_str().unwrap();
        let dir = tmp.path().join(version);
        let pkg = packages.join(format!("Folium-{version}.pkg"));
        assert!(
            Command::new("pkgutil")
                .arg("--expand-full")
                .arg(pkg)
                .arg(&dir)
                .status()?
                .success()
        );
        let app = dir.join("Payload/Folium.app");
        assert!(
            Command::new("codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(&app)
                .status()?
                .success()
        );
        let bin = app.join("Contents/MacOS");
        let cli = bin.join("folium-cli");
        for name in ["Folium", "folium-edit-pdf", "folium-pdf"] {
            assert!(bin.join(name).is_file());
        }
        let output = Command::new(&cli).arg("--version").output()?;
        assert_eq!(
            String::from_utf8(output.stdout)?.trim(),
            format!("folium {version}")
        );
        let report = Command::new(&cli).arg("inspect").arg(&input).output()?;
        assert!(report.status.success());
        let row: Value = serde_json::from_slice(&report.stdout)?;
        let metadata=Command::new("python3").arg("-c").arg(r#"
import json,xml.etree.ElementTree as ET,plistlib
p=ET.parse("PackageInfo").getroot()
with open("Payload/Folium.app/Contents/Info.plist","rb") as f:
    app=plistlib.load(f)
assert p.attrib['version']==app['CFBundleVersion']==app['CFBundleShortVersionString']
assert app['CFBundleIdentifier']=='rs.jade.folium'
assert p.attrib['relocatable']=='false'
print(json.dumps(dict(version=p.attrib['version'],identifier=p.attrib['identifier'],
    destination=p.attrib['install-location'],upgrade=all(
    p.find(tag+"/bundle[@id='rs.jade.folium']") is not None for tag in ('upgrade-bundle','bundle-version')))))
"#).current_dir(&dir).output()?;
        assert!(
            metadata.status.success(),
            "{}",
            String::from_utf8_lossy(&metadata.stderr)
        );
        let mut observation: Value = serde_json::from_slice(&metadata.stdout)?;
        observation["pages"] = json!(row["pages"]);
        actual.push(observation);
        expected.push(step.expected);
    }
    tenkei::compare("deployment", &expected, &actual).unwrap();
    Ok(())
}
