# Folium

macOS 上で PDF を読み、日本語 OCR、検索、記載情報の抽出、翻訳、AI による墨消し候補の検出と除去後検査を行う開発版です。文書を外部の推論サービスに送信しません。

[段階別の開発計画と検証項目](ROADMAP.md)

## サンプルを開く

Apple Silicon の Mac で Xcode と rustup を用意し、リポジトリのルートで実行します。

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

Homebrew の llama.cpp（`--load-mode none` 対応版）と [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF) を使います。標準は Q4_K_M です。メモリを節約したい場合は [IQ3_XS](https://huggingface.co/mradermacher/Hy-MT3-1.8B-i1-GGUF) を選べます。入力の長さに応じて推論用メモリを調整します。[モデルの実測値と llama.cpp の実験用ビルド](docs/translation-profiles.md)、[メモリ使用量の比較と再現手順](docs/translation-memory.md) を参照してください。

```sh
brew install llama.cpp
./translation/setup.sh          # 標準 Q4
./translation/setup.sh compact  # 軽量 IQ3
```

必要なモデルだけを準備できます。**翻訳** では **標準 Q4** と **軽量 IQ3** を切り替えられます。ページごとの訳はモデルと出力言語ごとに保持します。保存には選択中のモデルで全ページの処理が必要です。軽量版では「請求書番号」が「督促状番号」に相当する英語になる例がありました。契約書には標準版を推奨します。どちらでも金額や義務の主体を原文と照合してください。

**翻訳** で **英語へ** または **日本語へ** を選び、**全ページを翻訳** を押します。文字層がないページでは自動で OCR を実行します。**このページを翻訳** で 1 ページずつ試すこともできます。処理中に **停止** を押すと現在のページを終えて止まります。同じ文書を開いている間は、再実行時に処理済みの結果を使います。

OCR は 1 ページ 5 分、翻訳は推論 1 回 10 分を超えると子プロセスを停止し、エラーを表示します。長文の再試行は別に計時します。[停止時の動作と検証](docs/worker-exit.md)も参照してください。

翻訳後に **原文と照合・修正** を開くと、原文と訳文を行ごとに確認できます。**修正** で固有名詞などを入力し、**修正を反映** または Enter で確定、Esc でキャンセルします。変更は選択したモデルと言語の訳文に反映されます。原文の変更、文字層と OCR の切り替え、文書の開き直しで未保存の修正は失われます。

全ページの処理後に **翻訳済み PDF を保存** で新しいファイル名を指定します。ページ寸法と順序を保ち、144 dpi の背景画像に、元の行の位置と幅に合わせて選択可能な訳文を配置します。長い訳文は文字が小さくなります。元の書体、リンク、フォーム、ベクター図形の編集機能は保持しません。

文字の背景は周囲の色から推定します。高さが幅の 2.5 倍以上の行では複数文字の訳文を時計回りに 90 度回転し、列の上から下へ配置します。日本語の縦組みの再現には対応していません。写真の上の文字、縦書き、複雑な表では背景や文字位置が崩れることがあります。認識できなかった文字や画像内の原文は残ります。墨消しの選択中は翻訳版の保存を無効にしています。墨消しを反映する場合は、先に墨消しした PDF を保存し、そのファイルを開き直して翻訳してください。

## 文書を検索する

⌘F で **本文** の検索欄を開きます。検索対象は各ページで選んだ PDF 本文または OCR 結果です。英字の大小を区別せず、検索語を含む行を読み順で表示します。複数行にまたがる語は検索できません。スキャンの場合は **全ページを OCR** を実行してください。

結果をクリックすると該当ページを表示します。**前へ** と **次へ** で移動できます。検索欄の右の × で本文に戻ります。**検索結果を墨消し候補に追加** は、全ページで一致した行を候補に加えます。

## 墨消しと除去後検査

1. **墨消し** を開きます。文字層のメールアドレスはモデルなしで候補になります。
2. **AI で候補を検出** を押すと、Ruri で分類した会社名、氏名、日付、金額の行を追加します。OCR 結果では @ または ＠ を含む行も候補にします。検索と AI の候補はラベルを含む行全体です。
3. ページ上の黄色い範囲か右の候補をクリックします。黒い範囲だけを消します。再度クリックすると解除できます。検出を繰り返しても既存の選択は維持します。
4. **別名で PDF を保存** を押します。生成した PDF を開き直して、原本と同じページ数・寸法、文字層と注釈がないこと、選択範囲内の全画素が黒いことを確認します。検査に失敗した場合は保存しません。既存のファイルは上書きしません。

本文、OCR、抽出、翻訳は墨消し前の原本を使います。コピーすると原本の情報がクリップボードに残ります。検出漏れや位置ずれがあり得るため、機密文書を配布する前の最終検査には使わないでください。

墨消し済み PDF の保存後、「前回の検査レポートを保存」で `inspection.json` を書き出せます。直前に保存した PDF の SHA-256、ページごとの墨消し件数、ページ寸法・文字層・注釈・黒塗りの検査結果を記録します。選択を変えても次に PDF を保存するまで内容は変わりません。別の文書を開く前に保存してください。

## ブラウザで墨消し漏れを調べる

黒い範囲の下の文字、見えない文字、注釈、文書のプロパティ、添付ファイルをブラウザの中で探します。範囲を選んで墨消しした PDF も保存できます。PDF はサーバーに送りません。ビルドには `wasm-bindgen` 0.2.128 と Python 3 が必要です。

```sh
./web/build.sh
python3 -m http.server 8765 --bind 127.0.0.1 --directory web/dist
```

`http://127.0.0.1:8765` を開きます。`web/dist` は静的ファイルだけなので、そのまま配信できます。OCR、翻訳、AI による候補の検出はありません。PDF にフォントが入っていない文字はブラウザ版では描けないため、そのページでは見えない文字の検査を省き、画面に表示します。デスクトップでは `folium audit` が同じ検査を行います。

## 文書を比較する

サンプルを開き、次のコマンドで改訂版を作ります。「文書比較」で `revision.pdf` を選ぶと、契約金額の変更と追加条項の 2 件が表示されます。左右キーで差分を移動し、Esc で閲覧に戻ります。

```sh
swift examples/revision.swift target/revision.pdf
```

PDF の文字層と 144 dpi の描画を比較します。文字を抽出できないページでは NDLOCR-Lite で行を読み、変更前と変更後の文字を表示します。OCR が失敗した場合は画面に通知し、両文書の文字層と画像だけで比較します。OCR の誤認識や、文字層と画像が混在するページの読み落としに注意してください。非表示のメタデータは比較しません。同じ見出しが続く帳票では、両文書でそれぞれ 1 ページだけに出現する共通の行（伝票番号など）をページ対応の手掛かりにします。番号が変わった場合や同じ伝票が複数ある場合は、左右の対応も確認してください。

## 複数の PDF を一括処理する

「一括処理」で PDF を複数選択するか、まとめてドロップします。起動時にも複数指定できます。**比較と一括処理は原本を使います。閲覧画面の墨消し選択は反映されません。**

```sh
./scripts/dev-app.sh target/sample.pdf target/revision.pdf
```

- 「PDF 検査」は総ページ数、文字を抽出できないページ数、文字層のメール候補数を集計します。画像内の文字は対象外です。候補が 0 件でも除去の成功は判断できません。
- 「OCR」は改ページ文字で区切った `001-sample-ocr.txt` を保存します。「英訳」「和訳」は `001-sample-en.pdf`、`001-sample-ja.pdf` のように連番付きで保存します。英訳・和訳で「軽量版に変更」を選ぶと末尾は `-en-compact.pdf`、`-ja-compact.pdf` になります。再開時は保存したモデルを使います。既存ファイルは上書きせず、その分を失敗として次へ進みます。
- 中断すると処理中のファイルを終えて停止します。アプリを終了しても、次回の「一括処理」で「続きから再開」を押すと失敗分を含む処理済みファイルを飛ばします。未処理のファイルは元のパスから読み直します。再開までに内容を差し替えないでください。
- 「レポートを保存」で入力順の番号、処理状態、集計値を `batch.json` に保存します。中断時には未処理分も含みます。どちらの JSON にもファイル名や原文は入りません。

再開用に 1 件のバッチを `~/Library/Application Support/Folium/pending.json` に保存します。入力と出力先の絶対パス、処理種別、処理結果を含む所有者専用の平文ファイルです。PDF 本文やエラーの詳細は含みません。処理完了か「再開データを破棄」で削除します。出力済みのファイルは残ります。出力直後、進捗の記録前に強制終了した場合は再開時に同名出力を上書きせず失敗として記録します。

## ページ編集

「ページ編集」でサムネイルを選び、「前へ」「後ろへ」「複製」「削除」で出力順を変更します。左下が出力順、右下が原本のページ番号です。⌘Z で取り消し、⇧⌘Z でやり直せます。取り消した後に別の操作をすると、やり直し履歴は消えます。「別名で保存」は原本を上書きしません。

「戻る」で閲覧画面に戻っても同じ文書の編集履歴は残ります。アプリを閉じるか別の文書を開く前に保存してください。**編集には原本を使うため、閲覧画面で選択した墨消しや翻訳は反映されません。** 墨消し後の文書を並べ替える場合は、検査済みの PDF を開いてから編集します。しおり、フォーム、電子署名の保持は保証しません。

## 自動処理

[SDK と一括処理の使い方](docs/jobs.md) では、許可したディレクトリの PDF を 1 件ずつ検査・OCR・翻訳します。JSON Lines を `folium-run` に渡すと、再起動後も同じ処理 ID で再送できます。[MCP の設定](docs/mcp.md) で同じ機能を標準入出力から呼び出せます。

## CLI と法人向け管理

```sh
cargo build --locked -p folium-cli
target/debug/folium inspect target/sample.pdf target/revision.pdf
target/debug/folium audit target/sample.pdf
target/debug/folium compare target/sample.pdf target/revision.pdf
target/debug/folium compare-ocr target/sample.pdf target/revision.pdf
mkdir -p target/out
target/debug/folium ocr target/out target/sample.pdf
target/debug/folium en target/out target/sample.pdf
target/debug/folium en-compact target/out target/sample.pdf
target/debug/folium license status
```

`inspect`、`ocr`、`en`、`ja`、`en-compact`、`ja-compact` は GUI の一括処理と同じ関数で処理します。結果は入力順に 1 ファイル 1 行の JSON です。CLI は再開データを保存しません。`audit` は黒い範囲の下の文字、見えない文字、注釈、文書のプロパティ、添付ファイルを探し、種類、位置、文字数を出力します。原文は出力しません。見つかった場合も終了コードは 0 です。検出が 0 件でも墨消しの完全さは保証しません。`compare` は差分ごとに変更前後のページ番号と増減した行数を出力します。差分がなければ出力は空です。`compare-ocr` は文字層のないページを OCR し、認識エラー時は処理を終了します。終了コードは成功が 0、個別ファイルの失敗が 1、引数不正や処理全体の失敗が 2 です。

`folium license activate 発行済み.json` で登録・更新、`folium license status` で確認、`folium license remove` で端末の登録を削除します。既存の PDF 機能はライセンスの状態に関係なく利用できます。[ライセンスの仕様](crates/folium-license/README.md) と [社内配布パッケージの作成・検証](docs/distribution.md) を参照してください。

## 対応範囲

- Ruri が同じ行の項目名を日付、金額、法人名、人名に分類します。該当する形式の値と根拠行が原文に存在する場合に候補を表示します。表の復元や文章中の任意の値の抽出には未対応です。
- 検査は指定された範囲が対象です。未選択の文字、画像中の検出漏れ、範囲外にはみ出した文字は残ることがあります。
- 墨消し時は全ページを 144 dpi の画像に変換し、選択部分を塗って新しい PDF を作ります。検索、文字のコピー、フォームやリンクの操作はできなくなります。
- 50 MiB、200 ページが上限です。総画素数が多い文書とロックされた PDF は開けません。回転や表示領域のずれがあるページは、画面に表示される向きと位置で扱います。PDF は GUI や CLI と同じプロセスで処理します。不正な PDF で処理が異常終了した場合はエラーにしますが、メモリ不足までは防げません。

## Rust から使う

各 crate は GPUI に依存しません。別のプロジェクトの Cargo.toml で、使う crate のディレクトリを指定します。

```toml
[dependencies]
folium = { path = "../jade-folium/crates/folium" }
```

PDF エンジンは Darkline が修正した依存クレートを必要とします。Cargo は利用側のルートにある指定しか読まないため、[このリポジトリの Cargo.toml](Cargo.toml) の `[patch.crates-io]` を同じ内容で追加してください。

```rust
use folium::{Book, Language};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut book = Book::open("input.pdf")?;
    book.translate_all(Language::English)?;
    book.save_translation("english.pdf", Language::English)?;
    Ok(())
}
```

軽量版を使う場合は `book.set_translation_model(folium::TranslationModel::Compact);` を翻訳前に呼びます。翻訳のみなら `folium_translate::Translator::default().with_model(folium_translate::TranslationModel::Compact)` で選択します。

時間制限を変更する場合は `Ocr::with_timeout` と `Translator::with_timeout` に `std::time::Duration` を渡し、`Book::with_engines` で指定します。

全ページを強制的に画像から読む場合は翻訳前に `book.ocr_all()?` を呼びます。`book.source_lines(page)` と `book.pages()[page].translated_lines(lang)` を照合し、`book.correct_translation(page, lang, line, "Aoba Corporation")?` で訳文を 1 行修正できます。ページ番号と行番号は 0 始まりです。`book.run(Operation::Ocr, 0..2, |page| ...)` では各ページの開始前に進捗を受け取り、`false` を返すと中断できます。`book.extract()?` は現在の本文から項目を抽出します。

| crate | 主な API |
| --- | --- |
| [folium-sdk](crates/folium-sdk/src/lib.rs) | `Workspace::execute` が入出力を制限し、処理 ID ごとに成果物と結果を管理 |
| [folium-run](crates/folium-run/src/lib.rs) | `run` が JSON Lines を順に読み、行ごとの処理結果と集計を返す |
| [folium](crates/folium/src/lib.rs) | `Book` がページ単位の処理結果を保持し、一括処理と保存を担当 |
| [folium-pdf](crates/folium-pdf/src/lib.rs) | `Document::open`、`page_image`、`thumbnails`、`Review`、墨消し用の `save_masks`、検査結果付きの `save_with_report`、再検査用の `inspect_masks`、`translated_pdf` |
| [folium-engine](crates/folium-engine/src/lib.rs) | `Pdf` がバイト列を受け取り、描画、本文と座標、墨消し、漏れ検査、文字の置き換え、並べ替え、検索用文字層の追加を行う。ファイルもプロセスも使わず、ブラウザ版と共通 |
| [folium-edit](crates/folium-edit/src/lib.rs) | `Editor` で原本のページ順を編集し、履歴を移動して別名で保存 |
| [folium-license](crates/folium-license/src/lib.rs) | `Store` で署名済みライセンスを登録・検証・削除 |
| [folium-compare](crates/folium-compare/src/lib.rs) | `compare` で差分ページと変更行を取得。`compare_with_ocr` に `&Ocr` を渡すとスキャンも認識 |
| [folium-batch](crates/folium-batch/src/lib.rs) | `Checkpoint` で再開状態を保存・復元。`Queue::pending` で次の入力を取得し、`folium::files::process_file` の結果を `record` で記録。`save_report` で JSON を保存 |
| [folium-ocr](crates/folium-ocr/src/lib.rs) | `Ocr::recognize` が PNG とページ寸法から行を取得 |
| [folium-translate](crates/folium-translate/src/lib.rs) | `Translator::translate` で文字列、`translate_lines` で位置付きの行を翻訳 |
| [folium-extract](crates/folium-extract/src/lib.rs) | `Extractor::extract` がページ別の本文から値、ページ番号、根拠行を取得 |
| [folium-layout](crates/folium-layout/src/lib.rs) | `Line` が本文と左下原点の PDF 座標をポイント単位で保持 |

`Book::find` と `Book::suggest_redactions` はページ・原文・座標を持つ候補を返します。`Redactions::new(&book)` に `add` で候補を追加し、`toggle` で選択を切り替えます。`export` で得た選択範囲を `pdf::save_masks` に渡します。

PDF 機能は Rust だけで動きます。[Darkline](https://github.com/anomalyco/darkline) の `reader-core` と `reader-ops` をコミット固定で使い、[folium-engine](crates/folium-engine/src/lib.rs) が座標の変換と保存後の再検査を受け持ちます。モデルと推論用の実行ファイルは別途必要です。既定では上記セットアップ先を参照します。別の場所に配置した場合は各エンジンの `new` にディレクトリを渡し、`Engines` にまとめて `Book::with_engines` に指定できます。`save_translation` は墨消しを適用しません。

## 検証

PDF の画素テストには Poppler の `pdftoppm` が必要です。2 行目以降はモデルを準備してから実行します。

```sh
cargo test --workspace --locked
cargo test --workspace --locked -- --ignored --test-threads=1
extraction/.venv/bin/python extraction/test_extract.py
```

### Tenkei で仕様と照合する

[Tenkei](https://github.com/bokuweb/tenkei) で保存済みの操作履歴を再生します。履歴の再生成には Node.js と Quint 0.33.1 を使います。

```sh
cargo test --locked --test review --test search --test removal --test compare --test batch
./scripts/verify-tenkei.sh
```

| 仕様 | 実装から観測する結果 |
| --- | --- |
| [検索](specs/search.qnt) | 該当行数、現在位置、ページ番号、前後移動、検索語変更時のリセット |
| [候補の選択](specs/review.qnt) | 選択 ID と出力可否、候補追加、範囲外操作、文書を開き直した後の状態 |
| [除去後検査](specs/removal.qnt) | サンプル PDF の保存成否、指定位置の再検査、上書き拒否、原本の保持 |
| [文書比較](specs/compare.qnt) | ページ対応、行の追加・削除、画像と印影の変更 |
| [一括処理](specs/batch.qnt) | 次の入力位置、失敗や中断を含むファイル別のレポート状態 |
| [スキャン比較](specs/compare_scan.qnt) | OCR 有無でのページ対応、金額変更と追加条項の認識 |
| [100 件の一括処理](specs/volume.qnt) | 33 件での中断・復元、残り 67 件の処理、合計 200 ページ、完了時の再開データ削除 |
| [ページ編集](specs/edit.qnt) | 移動、複製、削除、履歴の分岐、保存後のページ順 |
| [SDK](specs/sdk.qnt) | 入力範囲、同時処理、再起動、原本変更時の拒否 |
| [MCP](specs/mcp.qnt) | 初期化、ツール一覧、検査、再送、不正な要求からの復帰 |
| [自動処理](specs/runner.qnt) | 行ごとの失敗、再送、処理 ID の衝突、復旧 |
| [CLI](specs/cli.qnt) | 終了コード、ページ数、失敗件数、GUI の処理結果との一致 |
| [ライセンス](specs/license.qnt) | 有効期間の境界、不正な更新の拒否、更新・削除 |
| [社内配布](specs/deploy.qnt) | 2 バージョンのパッケージの識別子、更新設定、展開後の検査結果 |

スキャン比較、100 件の一括処理、パッケージの検証を含めるには OCR の準備後に `./scripts/verify-tenkei.sh --full` を実行します。メモリ測定は [一括検査](docs/memory.md) と [大容量スキャンの連続 OCR・英訳](docs/scan-memory.md) に分けて実行します。

各仕様は固定した操作列を対象にします。モデルによる検出漏れや OCR の精度は、この一致だけでは評価できません。
