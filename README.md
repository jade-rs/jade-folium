# Folium

macOS 上で PDF の記載情報を確認し、選んだメールアドレスを墨消しする開発版です。検出漏れや位置ずれがあり得ます。機密文書を配布する前の最終検査には使わないでください。

## サンプルで試す

Apple Silicon の Mac で Xcode、Rust stable、uv を用意します。リポジトリのルートで実行してください。

```sh
./extraction/setup.sh
mkdir -p target
swift examples/sample.swift target/sample.pdf
./scripts/dev-app.sh target/sample.pdf
```

初回のセットアップとビルドで依存ライブラリと [Ruri v3 30M](https://huggingface.co/cl-nagoya/ruri-v3-30m) をダウンロードします。文書処理時にはローカルのモデルを使います。閲覧と墨消しだけならモデルのセットアップを省略できます。開発用アプリはこの作業ディレクトリの実行ファイルとモデルを参照します。

1. **Ruri で抽出** を押します。会社名、契約締結日、契約金額、支払期限が右側に表示されます。
2. **支払期限** を選びます。2 ページ目の原文と値を見比べてください。
3. 右側のメールアドレスを選びます。黒い部分が墨消しの対象です。黄色の部分は出力にそのまま残ります。
4. **別名で PDF を保存** を押し、新しいファイル名を指定します。既存のファイルには書き込めません。

別の文書は **PDF を開く** で選べます。ターミナルからは `cargo run --locked -- /path/to/document.pdf` でも開けます。

## 対応範囲

- Ruri が同じ行の項目名を日付、金額、法人名、人名に分類します。該当する形式の値と根拠行が原文に存在する場合に候補を表示します。表の復元や文章中の任意の値の抽出には未対応です。
- 墨消しはテキスト層にあるメールアドレスが対象です。画像内の文字や改行をまたぐアドレスは検出できません。抽出した氏名や金額は自動では消えません。
- PDFKit で全ページを 144 dpi の画像に変換し、選択部分を塗って新しい PDF を作ります。検索、文字のコピー、フォームやリンクの操作はできなくなります。保存前にページ数と文字層・注釈の有無を検査します。画像に残った文字は検査しません。
- 50 MiB、200 ページが上限です。総画素数が多い文書、回転や表示領域の原点にずれがあるページ、ロックされた PDF は開けません。PDF 処理は別プロセスで実行します。権限の制限は未実装です。

## 検証

PDF の画素テストには Poppler の `pdftoppm` が必要です。

```sh
cargo test --locked
cargo test --locked -- --ignored
extraction/.venv/bin/python extraction/test_extract.py
```

`cargo test --locked --test review` は [Quint の仕様](specs/review.qnt) から生成した履歴を Tenkei で再生します。選択、解除、範囲外の操作、文書を開き直した後の選択状態と出力対象を照合します。保存済みの一つの履歴を使います。履歴を作り直す場合は Quint 0.33.1 で次を実行します。

```sh
quint test specs/review.qnt --match='^selectionTest$' --seed=1 --out-itf=specs/review.itf.json
```
