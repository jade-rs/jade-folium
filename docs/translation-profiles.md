# 日英・英日での翻訳モデルの選び方

契約書や請求書の確認には標準 Q4 を、複数ページを下読みする場合は軽量 IQ3 を推奨します。軽量版でも金額や期限の照合は必要です。保存した PDF には翻訳に使ったモデルの証明や品質保証は付きません。

## 6 行の合成例

M4、16 GiB の Mac で、[比較スクリプト](../scripts/compare-translation.py) に収録した金額、期限、第三者への開示禁止、自動更新、請求書番号、消費税の 6 行を方向ごとにまとめて翻訳しました。以下は候補選定時の各 1 回の子プロセス最大 RSS です。Hy-MT3 は llama.cpp b11669、コンテキスト 2,048、バッチとマイクロバッチ 128、温度 0 です。

| モデル | 日英 MiB | 英日 MiB | 訳文の確認結果 |
| --- | ---: | ---: | --- |
| Hy-MT3 Q4_K_M、通常読み込み | 1,954.19 | 1,955.50 | Invoice number。消費税の英訳は VAT |
| 同じ Q4_K_M、起動ディスクから mmap | 1,530.31 | 1,551.94 | 通常読み込みと同じ出力 |
| Hy-MT3 Q3_K_M、mmap | 1,175.66 | 1,172.36 | 請求書番号が Claim number |
| Hy-MT3 IQ3_XS、mmap | 1,007.02 | 1,069.39 | 金額、日付、否定は保持。請求書番号が Demand letter number |
| Hy-MT3 IQ2_M、mmap | 921.66 | 931.78 | 第三者が開示してはいけないという訳になり、義務の主体が変化 |
| OPUS-MT INT8、CPU | 212.88 | 192.53 | 日英で開示禁止がドアを開けることの禁止に変化。英日で金額が消失 |

選定時の Q4 通常読み込みと IQ3 の差には、量子化と読み込み方式の両方が影響しています。Mac 全体の消費量や常駐上限ではありません。8 GiB 機は未測定です。少数の合成例から一般的な翻訳精度や速度は判定できません。

- [標準版](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF) と [軽量版](https://huggingface.co/mradermacher/Hy-MT3-1.8B-i1-GGUF) はリビジョンと SHA-256 を固定しています。軽量版は第三者による量子化です。検証したファイルは終了トークンの ID が 3 で、生成が継続するため、公式版と同じ 120020 を実行時に指定します。[公式ライセンス](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/blob/main/LICENSE.txt) と配布元の表記は Apache 2.0 です。モデルを再配布する場合は同梱すべきライセンスや通知を別途確認してください。
- OPUS-MT は [日英の変換版](https://huggingface.co/manancode/opus-mt-ja-en-ctranslate2-android) と [英日の変換版](https://huggingface.co/manancode/opus-mt-en-jap-ctranslate2-android) を CTranslate2、CPU 4 スレッド、ビーム幅 4、最大 128 トークンで使用しました。各行を付属の SentencePiece で分割し、末尾に EOS を追加して一括入力しました。Python も RSS に含みます。変換や前処理の影響を分離していないため、評価はこの組み合わせに限ります。

## 読み込み場所

新規セットアップではモデルを `~/Library/Application Support/Folium/translation` に置きます。既存の通常ファイルは移動しません。実体のデバイス番号が macOS のデータボリュームと一致するときだけ `mmap` を使います。それ以外は [外付けドライブ切断時の対策](worker-exit.md) として通常読み込みを続けます。

## llama.cpp の実験用ビルド

[固定したソース](https://github.com/ggml-org/llama.cpp/tree/620d2225cc436ab0b001e3200e590e3b286ef9ab) に [差分](../translation/llama-low-memory.patch) を適用します。変更は Folium の翻訳プロセスが環境変数を指定した場合だけ有効です。

1. 入力の埋め込みと出力の射影で同じ重みを使うため、両演算を実行できる場合は同じデバイスに配置します。通常読み込みでの重複確保を避けます。
2. 会話テンプレート適用後の入力トークン数を数えます。初回の生成枠は入力の 3 倍に 64 を足した値と元の生成枠の小さい方です。入力、生成枠、予備 8 トークンを合計して 256 単位に切り上げ、元の設定を超えない範囲で KV キャッシュを確保します。
3. 終了マーカーがない場合は途中訳を捨て、次の試行では生成枠の削減を解除します。最大設定で開始する場合も生成枠は削減しません。

```sh
brew install cmake ninja llama.cpp
./translation/setup.sh
./translation/setup.sh compact
./translation/build-fork.sh
python3 scripts/compare-translation.py --fork translation/llama-completion-folium --repeat 3
# 開発環境で実験用ビルドを有効にする
ln -sf llama-completion-folium translation/llama-completion
# Homebrew 版に戻す場合
./translation/setup.sh
```

比較は同じバイナリで変更の有効・無効を交互に切り替え、訳文のバイト列が変わると停止します。ログの RSS と peak memory footprint は macOS の異なる指標で、加算できません。モデルの配置場所でも値が変わります。計測時の配置は出力の load 列で確認できます。

### fork の比較結果

2026 年 12 月 22 日、同じ M4 で各方向・モデルにつき 3 組、合計 24 回実行しました。表は各 3 回のピーク RSS の中央値で、単位は MiB です。Q4 は既存の外付けディスク、IQ3 は内蔵ディスクを使用しました。[全測定値](measurements/translation-fork.csv) に、別指標の peak memory footprint と出力の SHA-256 の先頭 12 桁も記録しました。

| モデルと方向 | 変更無効 | 変更有効 | RSS 削減量 | Metal KV キャッシュ |
| --- | ---: | ---: | ---: | ---: |
| Q4 日英 | 1,840.95 | 1,619.19 | 221.76 | 128 → 48 |
| Q4 英日 | 1,948.33 | 1,657.98 | 290.35 | 128 → 32 |
| IQ3 日英 | 1,053.56 | 983.42 | 70.14 | 128 → 48 |
| IQ3 英日 | 1,065.88 | 965.12 | 100.76 | 128 → 32 |

12 組すべてで変更前後の出力はバイト単位で一致しました。Q4 の共有対象は約 193.6 MiB です。IQ3 の mmap ではもともと同じファイル領域を参照できるため、主に KV キャッシュを削減しています。別プロセスでスキャンの連続試験も動作しており、実行時間と RSS は負荷の影響を受けます。今回の一致は長文・別の入力・別の推論環境でも同じ出力になる保証ではありません。
