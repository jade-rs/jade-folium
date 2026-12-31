# macOS 向けの社内配布

Apple Silicon の Mac で Xcode と Rust を使い、リポジトリのルートからビルドします。

```sh
./scripts/package.sh 0.1.1
```

成果物は `target/release/Folium-0.1.1.pkg` です。第 2 引数に `debug` を渡すと検証用に `target/debug` へ作成します。既存の同名パッケージは上書きしません。パッケージ作成後に開発用の CLI を直接使う場合は `cargo build --locked -p folium-cli -p folium-mcp -p folium-run` で開発用のパスに戻してください。

## 配布内容

- インストール先は `/Applications/Folium.app` です。アプリには `Contents/MacOS` 配下の `folium-cli`、`folium-run`、`folium-mcp` が入ります。
- 更新時は同じパッケージ識別子 `rs.jade.folium.pkg` とアプリ識別子 `rs.jade.folium` を維持し、上位のバージョンを指定します。アプリのバンドルを置換し、移動先の探索は行いません。
- モデルと実行環境は含めません。配布版の参照先は `/Library/Application Support/Folium/` 配下の `ocr/runtime/`、`translation/`、`extraction/` です。[開発環境の構成](../README.md#モデルを準備する) に合わせ、配布先で起動できる実行環境を管理者が用意します。Python 仮想環境や共有ライブラリには開発機の絶対パスが残ることがあります。
- Windows 版は開発中で、インストーラーはありません。実機では未確認です。モデルと実行環境は実行ファイルと同じフォルダの `data\` から読み、利用者のデータは `%LOCALAPPDATA%\Folium` に保存します。
- 翻訳用には `translation/` に `llama-completion` と、使用するモデルの実体（標準 `Hy-MT3-1.8B-Q4_K_M.gguf`、軽量 `Hy-MT3-1.8B.i1-IQ3_XS.gguf`）を置きます。軽量版は `--override-kv` が必要です。開発用のホームディレクトリへのリンクは配布できません。
- 発行者の公開鍵は同じディレクトリの `issuer.pub` です。ユーザーのライセンスとバッチの再開データはホームディレクトリに分かれています。[署名形式と信頼する鍵の配置](../crates/folium-license/README.md) を参照してください。

## 検証範囲

`./scripts/verify-package.sh` は一時フォルダ内で 0.1.0 と 0.1.1 の検証用パッケージを作ります。作成時に展開してファイルの内容を比較し、アプリのコード署名を確認します。Tenkei でバージョン、識別子、更新設定、配置先、展開した CLI の検査結果を照合します。展開先で一括処理の結果を CLI と照合し、MCP から同一 ID の再送と新規処理を実行します。管理者権限や実際のインストールは不要です。

検証環境では pkgbuild が `write: Permission denied` を出力して終了コード 0 を返しました。単一の実行ファイルだけを含む検証用パッケージでも同じ警告を確認しました。0.1.0 と 0.1.1 の両方で展開後の全ファイルの内容と署名の照合に成功しています。メッセージの原因は未特定です。

アプリの署名はアドホックで、インストーラは未署名です。Developer ID での署名、公証、MDM での実機への上書き更新は未検証です。検証用パッケージは本番配布用ではありません。
