use serde_json::{Value, json};
use std::{path::PathBuf, process::Command};

#[test]
#[ignore = "build two packages with scripts/verify-package.sh"]
fn upgrade_metadata_and_relocated_tools() -> anyhow::Result<()> {
    let packages = PathBuf::from(std::env::var_os("FOLIUM_PACKAGE_DIR").unwrap());
    let tmp = tempfile::tempdir()?;
    let inbox = tmp.path().join("in");
    std::fs::create_dir(&inbox)?;
    let input = inbox.join("input.pdf");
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
        let outbox = tmp.path().join(format!("jobs-{version}"));
        std::fs::create_dir(&outbox)?;
        check_jobs(&bin, &inbox, &outbox, &row)?;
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

fn check_jobs(
    bin: &std::path::Path,
    inbox: &std::path::Path,
    outbox: &std::path::Path,
    cli: &Value,
) -> anyhow::Result<()> {
    use std::{io::Write, os::unix::fs::MetadataExt, process::Stdio};
    let send = |name: &str, messages: &[Value]| -> anyhow::Result<Vec<Value>> {
        let mut process = Command::new(bin.join(name))
            .arg(inbox)
            .arg(outbox)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stream = process.stdin.take().unwrap();
        for message in messages {
            writeln!(stream, "{message}")?;
        }
        drop(stream);
        let result = process.wait_with_output()?;
        assert!(result.status.success());
        Ok(String::from_utf8(result.stdout)?
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?)
    };
    let args = json!({"id":"batch1","input":"input.pdf"});
    let mut request = args.clone();
    request["operation"] = json!("inspect");
    let rows = send("folium-run", &[request])?;
    let report = &rows[0]["report"];
    for key in ["pages", "emails", "empty_pages", "status"] {
        assert_eq!(report[key], cli[key]);
    }
    let receipt = outbox.join("batch1/receipt.json");
    let inode = receipt.metadata()?.ino();
    let replies = send(
        "folium-mcp",
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"deploy","version":"1"},"capabilities":{}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"folium_inspect","arguments":args}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"folium_inspect","arguments":{"id":"new","input":"input.pdf"}}}),
        ],
    )?;
    assert_eq!(&replies[1]["result"]["structuredContent"], report);
    assert_eq!(
        replies[2]["result"]["structuredContent"]["pages"],
        cli["pages"]
    );
    assert_eq!(inode, receipt.metadata()?.ino());
    assert_eq!(outbox.read_dir()?.count(), 2);
    Ok(())
}
