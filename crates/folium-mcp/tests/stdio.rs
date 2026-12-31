#![cfg(target_os = "macos")]
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[test]
fn replay_mcp_session() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let input = root.path().join("in");
    let output = root.path().join("out");
    fs::create_dir(&input)?;
    fs::create_dir(&output)?;
    let sample = input.join("private.pdf");
    assert!(
        Command::new("swift")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/sample.swift"))
            .arg(&sample)
            .status()?
            .success()
    );
    fs::copy(&sample, root.path().join("outside.pdf"))?;
    let mut server = Command::new(env!("CARGO_BIN_EXE_folium-mcp"))
        .arg(input)
        .arg(output)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut pipe = server.stdin.take().unwrap();
    let mut requests = Vec::new();
    let mut expected = Vec::new();
    for (i, step) in tenkei::read_trace(include_str!("../../../specs/mcp.itf.json"))
        .unwrap()
        .into_iter()
        .enumerate()
    {
        let op = step.command["op"].as_str().unwrap();
        let mut id = json!(format!("rpc-{i}"));
        let mut method = "tools/call";
        let mut params =
            json!({"name":"folium_inspect","arguments":{"id":"doc1","input":"private.pdf"}});
        match op {
            "initialize" => {
                method = "initialize";
                params = json!({"protocolVersion":"2025-11-25","clientInfo":{"name":"test","version":"1"},"capabilities":{}});
            }
            "ready" | "ping" => {
                if op == "ready" {
                    writeln!(
                        pipe,
                        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
                    )?;
                    writeln!(
                        pipe,
                        r#"{{"jsonrpc":"2.0","method":"notifications/cancelled","params":{{"requestId":"old"}}}}"#
                    )?;
                }
                method = "ping";
                params = json!({});
            }
            "list" => {
                method = "tools/list";
                params = json!({});
            }
            "unknown" => method = "missing",
            "badTool" => params["name"] = json!("folium_other"),
            "override" => params["arguments"]["operation"] = json!("ocr"),
            "modelOnInspect" => params["arguments"]["model"] = json!("compact"),
            "invalidModel" | "missingCompactInput" => {
                params["name"] = json!("folium_en");
                params["arguments"]["input"] = json!("missing.pdf");
                params["arguments"]["model"] = if op == "invalidModel" {
                    json!("other")
                } else {
                    json!("compact")
                };
            }
            "escape" => params["arguments"]["input"] = json!("../outside.pdf"),
            "inspect" => (),
            "oversize" | "malformed" => id = Value::Null,
            _ => panic!("unknown trace command"),
        }
        match op {
            "oversize" => writeln!(pipe, "{}", "x".repeat(256 * 1024))?,
            "malformed" => writeln!(pipe, "{{")?,
            _ => writeln!(
                pipe,
                "{}",
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
            )?,
        }
        requests.push((op.to_owned(), id));
        expected.push(step.expected);
    }
    drop(pipe);
    let result = server.wait_with_output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8(result.stdout)?;
    for secret in [
        "private.pdf",
        "outside.pdf",
        "@example.com",
        root.path().to_str().unwrap(),
    ] {
        assert!(!stdout.contains(secret));
    }
    assert_eq!(stdout.lines().count(), requests.len());
    let mut actual = Vec::new();
    for ((op, id), line) in requests.into_iter().zip(stdout.lines()) {
        let reply: Value = serde_json::from_str(line)?;
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], id);
        let data = &reply["result"];
        assert_ne!(data.is_object(), reply["error"].is_object());
        if op == "initialize" && data.is_object() {
            assert_eq!(data["protocolVersion"], "2025-11-25");
            assert!(data["capabilities"]["tools"].is_object());
        }
        if op == "list" {
            let names = data["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| {
                    assert_eq!(tool["inputSchema"]["required"], json!(["id", "input"]));
                    assert_eq!(tool["inputSchema"]["additionalProperties"], false);
                    let name = tool["name"].as_str().unwrap();
                    let model = &tool["inputSchema"]["properties"]["model"];
                    if matches!(name, "folium_en" | "folium_ja") {
                        assert_eq!(model["enum"], json!(["standard", "compact"]));
                        assert_eq!(model["default"], "standard");
                    } else {
                        assert!(model.is_null());
                    }
                    name
                })
                .collect::<Vec<_>>();
            assert_eq!(
                names,
                ["folium_inspect", "folium_ocr", "folium_en", "folium_ja"]
            );
        }
        let report = &data["structuredContent"];
        if op == "inspect" && data.is_object() {
            assert_eq!(report["id"], "doc1");
            assert_eq!(
                serde_json::from_str::<Value>(data["content"][0]["text"].as_str().unwrap())?,
                *report
            );
        }
        actual.push(json!({
            "code":reply["error"]["code"].as_i64().unwrap_or_default(),
            "pages":report["pages"].as_u64().unwrap_or_default(),
            "failed":data["isError"]==true
        }));
    }
    tenkei::compare("mcp", &expected, &actual).unwrap();
    Ok(())
}
