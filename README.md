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

**本文** で **このページを OCR** または **全ページを OCR** を押します。全ページを選ぶと、文字層があるページも画像から読み取ります。文字層と OCR 結果はページごとに切り替えられます。入力を切り替えたページは再翻訳が必要です。読み取り中はシステムの一時領域にページ画像を保存し、通常終了時に削除します。結果はページごとに保持し、文書を開き直すと消えます。PDF に文字層は追加しません。

### 記載情報

uv を用意し、`./extraction/setup.sh` で [Ruri v3 30M](https://huggingface.co/cl-nagoya/ruri-v3-30m) を取得します。

**記載情報** で **記載情報を抽出** を押します。サンプルで **支払期限** を選ぶと 2 ページ目に移動します。抽出には各ページで選択した本文または OCR 結果を使います。文字のないページはスキップします。

### 翻訳

Homebrew の llama.cpp と [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF) の Q4_K_M モデルを使います。

```sh
brew install llama.cpp
./translation/setup.sh
```

**翻訳** で **英語へ** または **日本語へ** を選び、**全ページを翻訳** を押します。文字層がないページでは自動で OCR を実行します。**このページを翻訳** で 1 ページずつ試すこともできます。処理中に **停止** を押すと現在のページを終えて止まります。同じ文書を開いている間は、再実行時に処理済みの結果を使います。

全ページの処理後に **翻訳済み PDF を保存** で新しいファイル名を指定します。ページ寸法と順序を保ち、144 dpi の背景画像に、元の行の位置と幅に合わせて選択可能な訳文を配置します。長い訳文は文字が小さくなります。元の書体、リンク、フォーム、ベクター図形の編集機能は保持しません。

文字の背景は周囲の色から推定します。写真の上の文字、縦書き、複雑な表では背景や文字位置が崩れることがあります。認識できなかった文字や画像内の原文は残ります。墨消しの選択中は翻訳版の保存を無効にしています。墨消しを反映する場合は、先に墨消しした PDF を保存し、そのファイルを開き直して翻訳してください。

## 墨消しした PDF を保存する

**墨消し** を開き、ページ上の黄色い部分か右側の候補を選びます。黒い部分が出力時に消えます。もう一度選ぶと解除できます。**別名で PDF を保存** で新しいファイル名を指定します。

本文、OCR、抽出、翻訳は墨消し前の原本を使います。コピーすると原本の情報がクリップボードに残ります。検出漏れや位置ずれがあり得るため、機密文書を配布する前の最終検査には使わないでください。

## 対応範囲

- Ruri が同じ行の項目名を日付、金額、法人名、人名に分類します。該当する形式の値と根拠行が原文に存在する場合に候補を表示します。表の復元や文章中の任意の値の抽出には未対応です。
- 墨消しはテキスト層にあるメールアドレスが対象です。画像内の文字や改行をまたぐアドレスは検出できません。抽出した氏名や金額は自動では消えません。
- 墨消し時は PDFKit で全ページを 144 dpi の画像に変換し、選択部分を塗って新しい PDF を作ります。検索、文字のコピー、フォームやリンクの操作はできなくなります。保存前にページ数と文字層・注釈の有無を検査します。画像に残った文字は検査しません。
- 50 MiB、200 ページが上限です。総画素数が多い文書、回転や表示領域の原点にずれがあるページ、ロックされた PDF は開けません。PDF 処理は別プロセスで実行します。権限の制限は未実装です。

## Rust から使う

各 crate は GPUI に依存しません。別のプロジェクトの Cargo.toml で、使う crate のディレクトリを指定します。

```toml
[dependencies]
folium = { path = "../jade-folium/crates/folium" }
```

```rust
use folium::{Book, Language};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut book = Book::open("input.pdf")?;
    book.translate_all(Language::English)?;
    book.save_translation("english.pdf", Language::English)?;
    Ok(())
}
```

全ページを強制的に画像から読む場合は翻訳前に `book.ocr_all()?` を呼びます。ページ番号は 0 始まりです。`book.run(Operation::Ocr, 0..2, |page| ...)` では各ページの開始前に進捗を受け取り、`false` を返すと中断できます。`book.extract()?` は現在の本文から項目を抽出します。

| crate | 主な API |
| --- | --- |
| [folium](crates/folium/src/lib.rs) | `Book` がページ単位の処理結果を保持し、一括処理と保存を担当 |
| [folium-pdf](crates/folium-pdf/src/lib.rs) | `Document::open`、`page_image`、`thumbnails`、`Review`、墨消し用の `save`、`translated_pdf` |
| [folium-ocr](crates/folium-ocr/src/lib.rs) | `Ocr::recognize` が PNG とページ寸法から行を取得 |
| [folium-translate](crates/folium-translate/src/lib.rs) | `Translator::translate` で文字列、`translate_lines` で位置付きの行を翻訳 |
| [folium-extract](crates/folium-extract/src/lib.rs) | `Extractor::extract` がページ別の本文から値、ページ番号、根拠行を取得 |
| [folium-layout](crates/folium-layout/src/lib.rs) | `Line` が本文と左下原点の PDF 座標をポイント単位で保持 |

PDF 機能は macOS の PDFKit とビルド時に生成する Swift 実行ファイルを使います。モデルと推論用の実行ファイルは別途必要です。既定では上記セットアップ先を参照します。別の場所に配置した場合は各エンジンの `new` にディレクトリを渡し、`Engines` にまとめて `Book::with_engines` に指定できます。`save_translation` は墨消しを適用しません。

## 検証

PDF の画素テストには Poppler の `pdftoppm` が必要です。2 行目以降はモデルを準備してから実行します。

```sh
cargo test --workspace --locked
cargo test --workspace --locked -- --ignored --test-threads=1
extraction/.venv/bin/python extraction/test_extract.py
```

`cargo test --locked --test review` は [Quint の仕様](specs/review.qnt) から生成した履歴を Tenkei で再生します。選択、解除、範囲外の操作、文書を開き直した後の選択状態と出力対象を照合します。保存済みの一つの履歴を使います。履歴を作り直す場合は Quint 0.33.1 で次を実行します。

```sh
quint test specs/review.qnt --match='^selectionTest$' --seed=1 --out-itf=specs/review.itf.json
```
