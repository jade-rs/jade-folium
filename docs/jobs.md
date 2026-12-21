# ローカル PDF ジョブの実行

同じ Mac で再送や再起動が起きる運用を想定しています。Rust SDK、標準入出力の一括処理、[MCP](mcp.md) は同じ処理 ID と保存形式を使います。PDF と推論結果は端末内に保存します。

## JSON Lines で実行する

リポジトリのルートで次を実行します。検査だけならモデルの準備は不要です。

```sh
cargo build --locked --release -p folium-run
work=$(mktemp -d)
mkdir "$work/in" "$work/out"
swift examples/sample.swift "$work/in/sample.pdf"
cat > "$work/jobs.jsonl" <<'JSON'
{"id":"check-001","operation":"inspect","input":"sample.pdf"}
JSON
target/release/folium-run "$work/in" "$work/out" < "$work/jobs.jsonl"
```

標準出力には各入力行に対応する JSON が 1 行ずつ届きます。成功時は行番号と report を返します。

```json
{"line":1,"report":{"id":"check-001","status":"inspected","pages":2,"emails":2,"empty_pages":0,"artifact":null}}
```

| operation | 処理 | 処理 ID のディレクトリ内の成果物 |
| --- | --- | --- |
| inspect | 文字層とページ数の集計 | なし |
| ocr | 全ページの文字認識 | 001-source-ocr.txt |
| en | 英訳、文字層がないページは先に OCR | 001-source-en.pdf |
| ja | 和訳、文字層がないページは先に OCR | 001-source-ja.pdf |
| en-compact | 軽量版で英訳、必要時に OCR | 001-source-en-compact.pdf |
| ja-compact | 軽量版で和訳、必要時に OCR | 001-source-ja-compact.pdf |

Rust SDK では `Operation::EnCompact` と `Operation::JaCompact` が対応します。モデルを変更する場合は新しい処理 ID を指定します。

[モデルの準備](../README.md#モデルを準備する) は OCR と翻訳の実行前に行います。出力には機密情報が残り得るため、共有前に内容を確認してください。

- 1 行の上限は改行を含めて 64 KiB です。形式不正と上限超過は `{"line":1,"error":"request"}`、個別処理の失敗は `{"line":1,"error":"job"}` として後続の処理を続けます。ログには行番号で元の依頼を対応させます。
- 終了コードは全件成功が 0、個別の失敗が 1、起動設定や入出力の異常が 2 です。標準入力は順次読み、結果は毎行フラッシュします。実行中断後は同じファイルを再度渡せます。
- 処理 ID は半角英数字、ハイフン、アンダースコアの 1〜64 文字で指定し、機密情報を含めないでください。ファイルシステムが大文字と小文字を区別しない場合も衝突を避けるため小文字を推奨します。

## Rust から呼び出す

```toml
[dependencies]
folium-sdk = { path = "../jade-folium/crates/folium-sdk" }
anyhow = "1"
```

```rust
use folium_sdk::{Operation, Request, Workspace};
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let workspace = Workspace::new(Path::new("in"), Path::new("out"))?;
    let report = workspace.execute(&Request {
        id: "check-001".into(),
        operation: Operation::Inspect,
        input: "sample.pdf".into(),
    })?;
    println!("{:?}", report.outcome);
    Ok(())
}
```

ストリーム処理を組み込む場合は `folium-run` の `folium_run::run(&workspace, reader, writer)` に BufRead と Write を渡します。SDK のエラーには処理系の診断が含まれる場合があります。外部へ返す場合は一括処理や MCP と同様にエラーを要約してください。

## 保存と再送の範囲

- 管理者が重複しない 2 つのローカルディレクトリを用意します。入力には処理を許可するファイルだけを置きます。出力とその親は信頼できる管理下に置き、実行中の移動や第三者による変更を禁止します。利用者間の分離には OS アカウントとアクセス権を使います。
- 入力は 50 MiB 以下の PDF への相対パスです。絶対パス、親への移動、シンボリックリンク、複数のハードリンクを持つファイルを拒否します。読み取ったバイト列をそのまま照合と処理に使います。
- 出力先単位でロックして 1 件ずつ処理します。成功時に成果物と receipt.json を同じディレクトリにまとめ、リネームで公開します。記録するのは処理内容と原本を合わせた SHA-256、成果物の SHA-256、集計結果です。原本パスと本文は記録しません。
- 同じ ID で同じ依頼を再送すると原本と成果物を照合して既存結果を返します。入力変更、成果物の欠落や変更、別操作との衝突はエラーです。モデルを更新して再処理する際は新しい ID を使います。
- 未完了の処理は文書の先頭から再実行します。強制終了で出力先に残った一時ディレクトリは、処理停止を確認した管理者が内容を確認して扱います。停電時の永続性、複数ホスト間の排他、外部から書き換え可能な保存先での真正性は保証しません。
