# Folium

macOS 上で PDF を読み、日本語 OCR、記載情報の抽出、翻訳、メールアドレスの墨消しを行う開発版です。文書を外部の推論サービスに送信しません。

## サンプルを開く

Apple Silicon の Mac で Xcode と Rust stable を用意し、リポジトリのルートで実行します。

```sh
cargo build --locked
swift examples/sample.swift target/sample.pdf
./scripts/dev-app.sh target/sample.pdf
```

別の PDF はウィンドウにドロップするか、⌘O で開きます。ツールバーの左右のボタンでページ一覧とツール欄を隠せます。左右の矢印キーで移動し、⌘＋と⌘−で拡大・縮小します。⌘0 でページ全体に戻ります。

## モデルを準備する

必要な機能だけセットアップできます。初回はネットワーク接続が必要です。開発用アプリはこの作業ディレクトリのモデルと実行ファイルを参照します。

### 日本語 OCR

[ndlocr-lite-rs](https://github.com/bokuweb/ndlocr-lite-rs) のチェックアウトを指定します。動作確認したリビジョンは `3403e2e2aa885fde94fffc3c00ab10a8bcae7468` です。ビルド後に v2 の ONNX モデルを取得します。

```sh
./ocr/setup.sh /path/to/ndlocr-lite-rs
```

**本文** で **このページを OCR** を押します。文字層がある場合は **画像から読み直す** を選べます。読み取り中はシステムの一時領域にページ画像を保存し、通常終了時に削除します。結果はページごとに保持し、文書を開き直すと消えます。PDF に文字層は追加しません。

### 記載情報

uv を用意し、`./extraction/setup.sh` で [Ruri v3 30M](https://huggingface.co/cl-nagoya/ruri-v3-30m) を取得します。

**記載情報** で **記載情報を抽出** を押します。サンプルで **支払期限** を選ぶと 2 ページ目に移動します。抽出には各ページで選択した本文または OCR 結果を使います。文字のないページはスキップします。

### 翻訳

Homebrew の llama.cpp と [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF) の Q4_K_M モデルを使います。

```sh
brew install llama.cpp
./translation/setup.sh
```

**翻訳** で **英語へ** または **日本語へ** を選び、**このページを翻訳** を押します。長いページはモデルの入力上限を超えることがあります。訳文は右側で確認・コピーできます。翻訳済み PDF の出力には対応していません。

## 墨消しした PDF を保存する

**墨消し** を開き、ページ上の黄色い部分か右側の候補を選びます。黒い部分が出力時に消えます。もう一度選ぶと解除できます。**別名で PDF を保存** で新しいファイル名を指定します。

本文、OCR、抽出、翻訳は墨消し前の原本を使います。コピーすると原本の情報がクリップボードに残ります。検出漏れや位置ずれがあり得るため、機密文書を配布する前の最終検査には使わないでください。

## 対応範囲

- Ruri が同じ行の項目名を日付、金額、法人名、人名に分類します。該当する形式の値と根拠行が原文に存在する場合に候補を表示します。表の復元や文章中の任意の値の抽出には未対応です。
- 墨消しはテキスト層にあるメールアドレスが対象です。画像内の文字や改行をまたぐアドレスは検出できません。抽出した氏名や金額は自動では消えません。
- PDFKit で全ページを 144 dpi の画像に変換し、選択部分を塗って新しい PDF を作ります。検索、文字のコピー、フォームやリンクの操作はできなくなります。保存前にページ数と文字層・注釈の有無を検査します。画像に残った文字は検査しません。
- 50 MiB、200 ページが上限です。総画素数が多い文書、回転や表示領域の原点にずれがあるページ、ロックされた PDF は開けません。PDF 処理は別プロセスで実行します。権限の制限は未実装です。

## 検証

PDF の画素テストには Poppler の `pdftoppm` が必要です。2 行目以降はモデルを準備してから実行します。

```sh
cargo test --locked
cargo test --locked -- --ignored --test-threads=1
extraction/.venv/bin/python extraction/test_extract.py
```

`cargo test --locked --test review` は [Quint の仕様](specs/review.qnt) から生成した履歴を Tenkei で再生します。選択、解除、範囲外の操作、文書を開き直した後の選択状態と出力対象を照合します。保存済みの一つの履歴を使います。履歴を作り直す場合は Quint 0.33.1 で次を実行します。

```sh
quint test specs/review.qnt --match='^selectionTest$' --seed=1 --out-itf=specs/review.itf.json
```
