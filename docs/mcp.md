# MCP クライアントからローカル PDF を処理する

1. リポジトリのルートで `cargo build --locked --release -p folium-mcp` を実行します。
2. 入力用と出力用に、互いに入れ子にならないディレクトリを作成します。入力側にはクライアントに処理を許可する PDF だけを置きます。出力側への書き込みは Folium に限定します。
3. MCP クライアントの標準入出力サーバー設定に次の例を追加します。実行ファイル、入力先、出力先にはそれぞれ絶対パスを指定します。

```json
{
  "mcpServers": {
    "folium": {
      "command": "/opt/folium/target/release/folium-mcp",
      "args": ["/Users/me/Documents/in", "/Users/me/Documents/out"]
    }
  }
}
```

4. [MCP 2025-11-25 の初期化手順](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)に対応するクライアントで接続します。`tools/list` で次のツールを確認します。

| ツール | 処理 |
| --- | --- |
| `folium_inspect` | ページ数などを検査 |
| `folium_ocr` | 全ページの OCR 結果をテキストに保存 |
| `folium_en` | 全ページを英語に翻訳して PDF に保存 |
| `folium_ja` | 全ページを日本語に翻訳して PDF に保存 |

翻訳のときだけ `arguments.model` に `standard`（既定）または `compact` を指定できます。モデルを切り替えるときは新しい処理 ID を使います。

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"folium_en","arguments":{"id":"draft-01","input":"sample.pdf","model":"compact"}}}
```

5. 入力先に `sample.pdf` を置き、`folium_inspect` を実行します。次の例は [tools/call](https://modelcontextprotocol.io/specification/2025-11-25/server/tools) のリクエストです。

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"folium_inspect","arguments":{"id":"review-01","input":"sample.pdf"}}}
```

6. `result.structuredContent.pages` でページ数を確認します。`result.isError` が `true` の場合は処理 ID、入力ファイル、モデルの配置を確認します。
7. OCR と翻訳の結果は出力先の処理 ID と同名のディレクトリから取得します。ファイル名は `result.structuredContent.artifact` に入ります。

`arguments.id` は半角英数字と `-`、`_` だけを使って 1〜64 文字で指定します。同じ処理を再送するときは同じ処理 ID を使います。別の処理には新しい処理 ID を割り当てます。外側の JSON-RPC の `id` はリクエストごとに変えます。

サーバーはネットワーク接続を開かず、標準入力から改行を含めて 1 行 64 KiB までの JSON を順番に処理します。応答には PDF 本文や絶対パスを含めません。クライアントには入力の相対パス、処理 ID、集計結果が見えます。これらも外部に送れない場合は、ローカルで完結するクライアントを使います。
