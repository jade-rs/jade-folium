use anyhow::{Result, anyhow, ensure};
use folium_sdk::Workspace;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

const MAX_LINE: u64 = 64 * 1024;
const TOOLS: [(&str, &str); 4] = [
    ("inspect", "PDF を検査してページ数などを返します。"),
    (
        "ocr",
        "PDF 全ページを OCR 処理し、結果を出力先に保存します。",
    ),
    (
        "en",
        "PDF 全ページを英語に翻訳し、結果を出力先に保存します。",
    ),
    (
        "ja",
        "PDF 全ページを日本語に翻訳し、結果を出力先に保存します。",
    ),
];

enum Phase {
    New,
    Initialized,
    Ready,
}

fn main() -> Result<()> {
    let roots: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    ensure!(
        roots.len() == 2 && roots.iter().all(|path| path.is_absolute()),
        "使い方: folium-mcp 入力ディレクトリの絶対パス 出力ディレクトリの絶対パス"
    );
    let workspace = Workspace::new(&roots[0], &roots[1])
        .map_err(|_| anyhow!("入出力ディレクトリを確認してください"))?;
    let mut phase = Phase::New;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        let reply = if n as u64 > MAX_LINE {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            error(&Value::Null, -32600, "Message too large")
        } else {
            match serde_json::from_slice(&line) {
                Ok(message) => {
                    let Some(reply) = dispatch(&workspace, &mut phase, message) else {
                        continue;
                    };
                    reply
                }
                Err(_) => error(&Value::Null, -32700, "Parse error"),
            }
        };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn dispatch(workspace: &Workspace, phase: &mut Phase, msg: Value) -> Option<Value> {
    if msg["jsonrpc"] != "2.0" || !msg["method"].is_string() {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    let method = msg["method"].as_str()?;
    let params = &msg["params"];
    let valid_params = msg.get("params").is_none() || params.is_object();
    let Some(id) = msg.get("id") else {
        if valid_params
            && method == "notifications/initialized"
            && matches!(phase, Phase::Initialized)
        {
            *phase = Phase::Ready;
        }
        return None;
    };
    if !id.is_string() && !id.is_i64() && !id.is_u64() {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    if !valid_params {
        return Some(error(id, -32602, "Invalid params"));
    }
    let result = match method {
        "ping" => json!({}),
        "initialize" if matches!(phase, Phase::New) => {
            if !params["protocolVersion"].is_string()
                || !params["capabilities"].is_object()
                || !params["clientInfo"]["name"].is_string()
                || !params["clientInfo"]["version"].is_string()
            {
                return Some(error(id, -32602, "Invalid params"));
            }
            *phase = Phase::Initialized;
            json!({
                "protocolVersion":"2025-11-25",
                "capabilities":{"tools":{"listChanged":false}},
                "serverInfo":{"name":"folium-mcp","version":env!("CARGO_PKG_VERSION")}
            })
        }
        "initialize" => return Some(error(id, -32600, "Already initialized")),
        _ if !matches!(phase, Phase::Ready) => return Some(error(id, -32002, "Not initialized")),
        "tools/list" if params.get("cursor").is_none() => {
            let tools = TOOLS.map(|(op, description)| {
                let mut tool = json!({
                    "name":format!("folium_{op}"),
                    "description":description,
                    "inputSchema":{
                        "type":"object",
                        "properties":{
                            "id":{"type":"string","pattern":"^[A-Za-z0-9_-]{1,64}$","description":"再送時にも使う処理 ID"},
                            "input":{"type":"string","minLength":1,"description":"入力ディレクトリ内の PDF の相対パス"}
                        },
                        "required":["id","input"],
                        "additionalProperties":false
                    }
                });
                if matches!(op, "en" | "ja") {
                    tool["inputSchema"]["properties"]["model"] = json!({
                        "type":"string", "enum":["standard","compact"],"default":"standard",
                        "description":"Hy-MT3 の標準版または軽量版"
                    });
                }
                tool
            });
            json!({"tools":tools})
        }
        "tools/list" => return Some(error(id, -32602, "Invalid cursor")),
        "tools/call" => {
            let Some(op) = params["name"]
                .as_str()
                .and_then(|name| name.strip_prefix("folium_"))
                .filter(|op| TOOLS.iter().any(|(name, _)| name == op))
            else {
                return Some(error(id, -32602, "Invalid tool name"));
            };
            let mut args = params["arguments"].clone();
            if !args.is_object() || args.get("operation").is_some() {
                return Some(error(id, -32602, "Invalid arguments"));
            }
            let model = args.as_object_mut().unwrap().remove("model");
            args["operation"] = match model {
                None => json!(op),
                Some(Value::String(model)) if matches!(op, "en" | "ja") => match model.as_str() {
                    "standard" => json!(op),
                    "compact" => json!(format!("{op}-compact")),
                    _ => return Some(error(id, -32602, "Invalid model")),
                },
                _ => return Some(error(id, -32602, "Invalid arguments")),
            };
            let Ok(request) = serde_json::from_value(args) else {
                return Some(error(id, -32602, "Invalid arguments"));
            };
            match workspace.execute(&request) {
                Ok(report) => json!({
                    "structuredContent":report,
                    "content":[{"type":"text","text":json!(report).to_string()}],
                    "isError":false
                }),
                Err(_) => json!({
                    "content":[{"type":"text","text":"処理できませんでした。処理 ID と入力 PDF を確認してください。"}],
                    "isError":true
                }),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
