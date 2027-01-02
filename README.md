# Folium

macOS 上で PDF を読み、日本語の文書を編集し、OCR、検索、記載情報の抽出、翻訳、AI による墨消し候補の検出と除去後検査を行う開発版です。文書を外部の推論サービスに送信しません。

[段階別の開発計画と検証項目](ROADMAP.md)

## サンプルを開く

Apple Silicon の Mac で Xcode と rustup を用意し、リポジトリのルートで実行します。

```sh
cargo build --locked
swift examples/sample.swift target/sample.pdf
./scripts/dev-app.sh target/sample.pdf
```

最初の画面では、**PDF を開く** のほか、墨消し、翻訳、OCR、記載情報の抽出から始められます。選んだ作業の欄を開いた状態で PDF を表示します。別の PDF はウィンドウにドロップするか、⌘O で開きます。ツールバーの左右のボタンでページ一覧とツール欄を隠せます。左右の矢印キーで移動し、⌘＋と⌘−で拡大・縮小します。⌘0 でページ全体に戻ります。

## モデルを準備する

必要な機能だけセットアップできます。初回はネットワーク接続が必要です。開発用アプリはこの作業ディレクトリのモデルと実行ファイルを参照します。

### 日本語 OCR

[ndlocr-lite-rs](https://github.com/bokuweb/ndlocr-lite-rs) のチェックアウトを指定します。動作確認したリビジョンは `3403e2e2aa885fde94fffc3c00ab10a8bcae7468` です。ビルド後に v2 の ONNX モデルを取得します。

```sh
./ocr/setup.sh /path/to/ndlocr-lite-rs
```

**本文** で **このページを OCR** または **全ページを OCR** を押します。全ページを選ぶと、文字層があるページも画像から読み取ります。文字層と OCR 結果はページごとに切り替えられます。入力を切り替えたページは再翻訳が必要です。読み取り中はシステムの一時領域にページ画像を保存し、通常終了時に削除します。結果はページごとに保持し、文書を開き直すと消えます。PDF に検索用の文字層を付けるには、[編集](#編集)で **OCR の文字層を付ける** を押します。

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

必要なモデルだけを準備できます。**翻訳** では **標準**（Q4）と **軽量**（IQ3）を切り替えられます。ページごとの訳はモデルと出力言語ごとに保持します。保存には選択中のモデルで全ページの処理が必要です。軽量版では「請求書番号」が「督促状番号」に相当する英語になる例がありました。契約書には標準版を推奨します。どちらでも金額や義務の主体を原文と照合してください。

**翻訳** で **英語へ** または **日本語へ** を選び、**全ページを翻訳** を押します。文字層がないページでは自動で OCR を実行します。**このページを翻訳** で 1 ページずつ試すこともできます。処理中に **停止** を押すと現在のページを終えて止まります。同じ文書を開いている間は、再実行時に処理済みの結果を使います。

OCR は 1 ページ 5 分、翻訳は推論 1 回 10 分を超えると子プロセスを停止し、エラーを表示します。長文の再試行は別に計時します。[停止時の動作と検証](docs/worker-exit.md)も参照してください。

翻訳後に **原文と照合・修正** を開くと、原文と訳文を行ごとに確認できます。**修正** で固有名詞などを入力し、**修正を反映** または Enter で確定、Esc でキャンセルします。変更は選択したモデルと言語の訳文に反映されます。原文の変更、文字層と OCR の切り替え、文書の開き直しで未保存の修正は失われます。

全ページの処理後に **翻訳済み PDF を保存** で新しいファイル名を指定します。原文の文字だけを取り除き、元の行の位置に訳文を入れます。罫線、画像、ページ寸法は元のまま残ります。長い訳文は文字が小さくなります。訳文は 1 種類の書体で入り、原文の太字や色は引き継ぎません。ページの構造を書き換えられない PDF では、全ページを 144 dpi の画像にして訳文を重ねます。

スキャンでは行の範囲を周囲の色で塗り、その上に訳文を置きます。高さが幅の 2.5 倍以上の行では、訳文を時計回りに 90 度回転します。写真の上の文字では背景が崩れることがあります。認識できなかった文字は残ります。墨消しの選択中は翻訳版を保存できません。墨消しを反映する場合は、先に墨消しした PDF を保存し、そのファイルを開き直して翻訳してください。

改訂版では **前の版の訳を引き継いで翻訳** を使えます。前の版の原本と、Folium で保存した翻訳済み PDF を順に選びます。前の版にある行は、修正した訳も含めて引き継ぎ、増えた行と変わった行だけを翻訳します。CLI では `folium retranslate` です。

## 文書を検索する

⌘F で **本文** の検索欄を開きます。検索対象は各ページで選んだ PDF 本文または OCR 結果です。英字の大小を区別せず、検索語を含む行を読み順で表示します。複数行にまたがる語は検索できません。スキャンの場合は **全ページを OCR** を実行してください。

結果をクリックすると該当ページを表示します。**前へ** と **次へ** で移動できます。検索欄の右の × で本文に戻ります。**検索結果を墨消し候補に追加** は、全ページで一致した行を候補に加えます。

## 墨消しと除去後検査

1. **墨消し** を開きます。黒い範囲、画像、モザイクの下に残った文字、見えない文字、注釈、文書のプロパティ、添付ファイルを自動で調べます。ページ上では、覆われた文字を赤い枠で示します。**覆われた文字をすべて選ぶ** を押すと、消す範囲に加えます。
2. 文字層にある氏名、会社名、住所、郵便番号、電話番号、メールアドレス、マイナンバー、法人番号、カード番号、口座番号、日付、金額が、種類ごとに候補になります。規則で探すため、モデルは要りません。
3. **AI で候補を検出** を押すと、Ruri で分類した行を候補に加えます。スキャンは先に OCR を実行すると、読み取った行から候補を探します。
4. 候補を種類ごとか 1 件ずつ選びます。ページ上をドラッグして囲むこともできます。文字の途中で切れた範囲は、文字全体まで広げます。
5. **墨消しして保存** を押します。選んだ部分の文字、画像の画素、注釈を PDF から取り除き、塗りつぶします。**塗りの色** は黒、灰、白から選べます。ほかの文字は検索とコピーができます。英字のように幅の違う文字を消した場合は、消した幅から元の語を推測されないように、同じ行の続きを最大で 1/4 文字ずらします。文書のプロパティ、添付ファイル、付箋、フォームの入力機能も取り除き、しおりとリンクは消した語を含むものだけを直すか外します。
6. 生成した PDF を開き直し、選択範囲に元の文字と注釈がなく全画素が選んだ色であること、範囲の外の文字と見た目が変わっていないことを確認します。範囲だけを安全に消せない PDF は全ページを画像にし、理由を表示します。検査に失敗した場合は保存しません。既存のファイルは上書きしません。

消した漢字やかなの字形と文字コードは、ページのほかの場所で使っていなければ、埋め込みフォントからも取り除きます。フォントに残った字形から、消した語を推測されないようにするためです。読み上げ用の構造タグも取り除きます。レイヤーの切り替えもなくし、見えている内容だけを残します。隠れたレイヤーに内容がある PDF や、消す範囲の画像に説明文が付いている PDF は、全ページを画像にします。

**範囲に入れる文字** で「非開示」か「個人情報」を選ぶと、塗った範囲の中にその文字を入れます。元の内容が消えたことを確かめた後に入れ、増えた文字がそれだけであることも確かめます。小さくて文字が入らない範囲は塗るだけにし、その数を保存後に表示します。

**全ページを画像にして保存** は、選択範囲を塗ったうえで全ページを画像にします。選んでいない見えない文字も、この方法なら除かれます。文字の検索とコピーはできなくなります。

消した語が別の場所に残っている場合と、範囲の外に見えない文字がある場合は、保存後にページ番号を表示します。

本文、OCR、抽出、翻訳は墨消し前の原本を使います。コピーすると原本の情報がクリップボードに残ります。検出漏れや位置ずれがあり得るため、機密文書を配布する前の最終検査には使わないでください。

墨消し済み PDF の保存後、「前回の検査レポートを保存」で `inspection.json` を書き出せます。直前に保存した PDF の SHA-256、消し方、ページごとの墨消し件数、検査結果、消した語が残るページと見えない文字があるページを記録します。消した語そのものは記録しません。選択を変えても次に PDF を保存するまで内容は変わりません。別の文書を開く前に保存してください。

## ブラウザで使う

墨消し、編集、書き出し、比較をブラウザの中だけで行います。PDF はサーバーに送りません。ビルドには `wasm-bindgen` 0.2.128 と Python 3 が必要です。

```sh
./web/build.sh
python3 web/serve.py
```

`http://127.0.0.1:8765` を開きます。`web/dist` は静的ファイルだけなので、そのまま配信できます。エンジンは約 12 MB あります。配信サーバーで gzip か Brotli の圧縮を有効にしてください。

| 作業 | できること |
| --- | --- |
| 墨消し | 黒い範囲・画像・モザイクの下の文字、見えない文字、切り抜きの外に残る文字、注釈、文書のプロパティ、添付ファイルを探す。氏名や住所などの候補をまとめて選び、墨消しした PDF を保存する。塗りの色と、範囲に入れる文字を選べる |
| 編集 | 文字と段落の書き換え、文字・画像・印影・注釈・図形の追加、フォームの入力、ページの並べ替えと回転、PDF の挿入、一括置換、ヘッダーとフッター、金額の計算の確認 |
| 書き出し・比較 | Word、Excel、Markdown への書き出し。別の PDF との本文と見た目の違いの一覧 |

消し方、編集、検査はデスクトップ版と同じエンジンで行います。編集した内容は墨消しと書き出しにも反映されます。編集は自動保存されないため、閉じる前に **編集した PDF を保存** を押してください。スマートフォンでは **指で囲む** を押してから範囲を囲みます。

ブラウザは端末のフォントを自動では使えません。PDF に入っている書体にない日本語を入れるときだけ、Chrome と Edge では端末のフォントを使う許可を求めます。ほかのブラウザや、許可しなかった場合は、TTF、OTF、TTC のファイルを選びます。配布できるフォントを同梱する場合は、ビルド時に指定します。

```sh
FOLIUM_WEB_FONT=/path/to/font.ttf ./web/build.sh
```

### OCR を加える

画像だけのページの文字を、ブラウザの中で読み取れます。読み取った文字は、検索、候補の検出、書き出しに使えます。標準のビルドには含みません。使うには、[ndlocr-lite-rs](https://github.com/bokuweb/ndlocr-lite-rs) のブラウザ用パッケージと v2 のモデルを 1 つのフォルダーにまとめ、ビルド時に指定します。

```sh
cd /path/to/ndlocr-lite-rs
npm ci --prefix web
tools/build_web.sh /path/to/ocr
python3 tools/fetch_upstream_assets.py /path/to/ocr/models --version v2
```

```sh
FOLIUM_WEB_OCR=/path/to/ocr ./web/build.sh
```

- 配信サーバーで `Cross-Origin-Opener-Policy: same-origin` と `Cross-Origin-Embedder-Policy: require-corp` を付けてください。付いていない場合は、OCR の案内だけが表示されません。`web/serve.py` はこの 2 つを付けます。
- 利用者は、OCR を初めて使うときに約 171 MB を読み込みます。2 回目以降に再利用されるかは、配信サーバーのキャッシュの設定によります。
- メモリを約 600 MB 使うため、スマートフォンには表示しません。
- 読み違いや抜けがあります。抜けがありそうな行は、候補や検索で選ぶと行全体を範囲にします。見分けられない行もあるため、墨消しでは、候補にない番号や氏名、範囲からはみ出した文字を必ず目視で確認してください。

翻訳と、AI による記載情報と墨消し候補の抽出はありません。[ブラウザで動かす場合の方針](docs/browser-models.md)にまとめました。PDF にフォントが入っていない文字はブラウザ版では描けないため、そのページでは見えない文字の検査を省き、画面に表示します。デスクトップでは **墨消し** タブと `folium audit` が同じ検査を行います。

ビルドしたエンジンの一連の操作と所要時間は、次のコマンドで確かめます。

```sh
node web/smoke.mjs <PDF> <日本語フォント>
```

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

## 編集

**編集** を開き、ページ上の文字、画像、注釈、入力欄をクリックします。表のセルや何もない所は、ドラッグで囲みます。右側に、選んだ物に使える操作が出ます。

文字と段落、入力欄は、クリックした場所にカーソルが出て、紙面の上でそのまま打てます。ほかの場所をクリックするか **反映** を押すと文書に入り、Esc で元に戻します。1 行の文字は Enter でも反映し、段落の Enter は改行です。何もない所をダブルクリックすると、そこから新しい文字を打てます。紙面の右端まで届いた文字は、次の行へ折り返します。下に余白がないときは反映せず、理由を表示します。打っている間は端末の近い書体で表示し、行の折り返しは反映後に禁則に合わせて変わることがあります。縦書きの文字は右側の欄で打ちます。

| 選んだ物 | できること |
| --- | --- |
| 文字の行 | 書き換え、書体・大きさ・色・配置の変更、縦書き、消去、ハイライト、下線、取り消し線 |
| 段落 | まとめて書き換え。日本語は行頭と行末の禁則に従って折り返す |
| 囲んだ範囲 | 文字の書き換えと追加、画像、印影、図形、付箋、矢印、切り抜き |
| 画像 | ドラッグで移動、拡大・縮小、差し替え、削除 |
| 入力欄 | 記入、選択、入力内容の固定 |
| 何も選んでいないとき | ページの移動・複製・追加・削除・回転、PDF の挿入とページの書き出し、一括置換、ヘッダーとフッター、金額の確認 |

⌘Z で取り消し、⇧⌘Z でやり直します。ページの操作と内容の編集は同じ履歴に入ります。⌘Enter で入力中の文字を反映します。Windows では ⌘ の代わりに Ctrl を使います。

編集のたびにファイルを作り直して開き、指定した範囲の外が変わっていないことと、入力した文字を読み取れることを確かめます。どちらかを満たさない編集は取り消し、理由を表示します。**別名で保存** は、編集していないページが原本と同じ見た目であることも確かめ、保存後に原本との違いを一覧にします。原本は上書きしません。

- 編集した内容は、保存するか破棄するまで `~/Library/Application Support/Folium/edits` に残ります。アプリが途中で終わっても、同じファイルの編集を開くと続きから始まります。このファイルには入力した文字と挿入した画像が含まれ、所有者だけが読めます。
- 原本の埋め込みフォントにない文字を使うと、その行全体を近い書体に替えて通知します。
- 電子署名のある PDF は編集できません。
- 縦書きの行はまとめて組み直します。ルビと傍点には対応していません。
- スキャンの文字は、囲んだ範囲を背景色で塗ってから書き換えます。
- 印影は見た目だけの画像です。電子署名ではありません。
- 編集には原本を使います。閲覧画面の墨消しと翻訳は反映されません。

**金額と誤認識を確認** は、数量×単価、明細の合計、消費税、税込合計、漢数字の金額を計算し、合わない所を一覧にします。「サ一バー」のように、前後の文字から見て誤認識らしい行も挙げます。候補は自動では反映しません。候補がなくても、誤りがないとは限りません。

**Word**、**Excel**、**Markdown** は文字と表を書き出します。Excel には表だけが入ります。書き換えた行は、Word と Markdown で元の位置より後ろに出ることがあります。スキャンは、先に OCR の文字層を付けてください。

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
target/debug/folium check target/sample.pdf
target/debug/folium candidates target/sample.pdf
target/debug/folium redact rules.json target/sample.pdf target/redacted.pdf
target/debug/folium edit edits.json target/sample.pdf target/edited.pdf
target/debug/folium retranslate en old.pdf old-en.pdf new.pdf new-en.pdf
target/debug/folium export md target/out target/sample.pdf
target/debug/folium license status
```

`inspect`、`ocr`、`en`、`ja`、`en-compact`、`ja-compact` は GUI の一括処理と同じ関数で処理します。結果は入力順に 1 ファイル 1 行の JSON です。CLI は再開データを保存しません。`audit` は黒い範囲・画像・モザイクの下の文字、見えない文字、切り抜きの外に残る文字、注釈、文書のプロパティ、添付ファイルを探し、種類、位置、文字数を出力します。原文は出力しません。見つかった場合も終了コードは 0 です。検出が 0 件でも墨消しの完全さは保証しません。`check` は金額の不一致と誤認識の候補の種類と位置だけを出力します。`export` は `docx`、`xlsx`、`md` で書き出します。`edit` は次のような JSON の編集を順に適用し、1 件でも失敗すると何も保存しません。`compare` は差分ごとに変更前後のページ番号と増減した行数を出力します。差分がなければ出力は空です。`compare-ocr` は文字層のないページを OCR し、認識エラー時は処理を終了します。終了コードは成功が 0、個別ファイルの失敗が 1、引数不正や処理全体の失敗が 2 です。

```json
[
  {"replace_all": {"find": "青葉", "with": "若葉"}},
  {"add_text": {"page": 0, "bounds": [[60, 40], [200, 16]], "text": "確認済み", "style": {"size": 11}}}
]
```

`edit` のページ番号は 0 から始まります。`bounds` はページの左下を原点とする `[[左, 下], [幅, 高さ]]` で、単位はポイントです。ほかの編集の書式は [`Edit`](crates/folium-engine/src/session.rs) を参照してください。

`candidates` は墨消しの候補の種類、位置、文字数を出力します。`redact` は次のような JSON で指定した部分を消します。見つからない語が 1 つでもあれば何も保存しません。候補には漏れがあるため、保存した PDF は目視でも確認してください。

```json
{
  "kinds": ["person", "address", "phone"],
  "words": ["青葉商事"],
  "areas": [{"page": 1, "bounds": [[60, 40], [200, 16]]}],
  "images": false,
  "fill": "gray",
  "label": "非開示"
}
```

`kinds` には `person`、`company`、`address`、`postal_code`、`phone`、`email`、`my_number`、`corporate_number`、`card`、`bank_account`、`date`、`amount` を指定できます。`redact` のページ番号は 1 から始まります。`fill` は `black`、`gray`、`white` のどれかで、省略すると黒です。`label` は範囲に入れる 20 文字以内の文字です。3 文字以上の語は、近くの次の行や列に続く場合も見つけます。

`folium license activate 発行済み.json` で登録・更新、`folium license status` で確認、`folium license remove` で端末の登録を削除します。既存の PDF 機能はライセンスの状態に関係なく利用できます。[ライセンスの仕様](crates/folium-license/README.md) と [社内配布パッケージの作成・検証](docs/distribution.md) を参照してください。

## 対応範囲

- Ruri が同じ行の項目名を日付、金額、法人名、人名に分類します。該当する形式の値と根拠行が原文に存在する場合に候補を表示します。表の復元や文章中の任意の値の抽出には未対応です。
- 検査は指定された範囲が対象です。未選択の文字、画像中の検出漏れ、範囲外にはみ出した文字は残ることがあります。
- 墨消しの候補は規則で探すため、ラベルや敬称のない氏名や、「株式会社」などを含まない会社名は見つからないことがあります。
- 墨消しで全ページを画像にする場合は 144 dpi です。
- 消した英数字の字形は、フォントの形式によっては埋め込みフォントに残ります。どこで使われていたかは残りませんが、気になる場合は **全ページを画像にして保存** を使ってください。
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
| [folium-edit](crates/folium-edit/src/lib.rs) | `Editor` でページと内容を編集し、履歴を移動して別名で保存。`Editor::recoverable` で未保存の編集を復旧 |
| [folium-check](crates/folium-check/src/lib.rs) | 金額の不一致と誤認識の候補を取得 |
| [folium-license](crates/folium-license/src/lib.rs) | `Store` で署名済みライセンスを登録・検証・削除 |
| [folium-compare](crates/folium-compare/src/lib.rs) | `compare` で差分ページと変更行を取得。`compare_with_ocr` に `&Ocr` を渡すとスキャンも認識 |
| [folium-batch](crates/folium-batch/src/lib.rs) | `Checkpoint` で再開状態を保存・復元。`Queue::pending` で次の入力を取得し、`folium::files::process_file` の結果を `record` で記録。`save_report` で JSON を保存 |
| [folium-ocr](crates/folium-ocr/src/lib.rs) | `Ocr::recognize` が PNG とページ寸法から行を取得 |
| [folium-translate](crates/folium-translate/src/lib.rs) | `Translator::translate` で文字列、`translate_lines` で位置付きの行を翻訳 |
| [folium-extract](crates/folium-extract/src/lib.rs) | `Extractor::extract` がページ別の本文から値、ページ番号、根拠行を取得 |
| [folium-layout](crates/folium-layout/src/lib.rs) | `Line` が本文と左下原点の PDF 座標をポイント単位で保持 |
| [folium-paths](crates/folium-paths/src/lib.rs) | OS ごとのデータの保存先と、環境変数を渡さない子プロセスの起動 |

`Book::find` と `Book::suggest_redactions` はページ・原文・座標を持つ候補を返します。`Redactions::new(&book)` に `add` で候補を追加し、`toggle` で選択を切り替えます。`export` で得た選択範囲を `pdf::save_masks` に渡します。

PDF 機能は Rust だけで動きます。[Darkline](https://github.com/anomalyco/darkline) の `reader-core`、`reader-ops`、`reader-export` をコミット固定で使い、[folium-engine](crates/folium-engine/src/lib.rs) が座標の変換と保存後の再検査を受け持ちます。モデルと推論用の実行ファイルは別途必要です。既定では上記セットアップ先を参照します。別の場所に配置した場合は各エンジンの `new` にディレクトリを渡し、`Engines` にまとめて `Book::with_engines` に指定できます。`save_translation` は墨消しを適用しません。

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
