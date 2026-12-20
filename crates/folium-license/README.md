# folium-license

法人向けライセンスの署名と有効期間を端末内で確認します。ライセンスの有無で PDF 処理を制限しません。

## 発行と配置

1. 管理者は信頼する発行者の Ed25519 公開鍵を 32 バイトの生データで `/Library/Application Support/Folium/issuer.pub` に配布します。親ディレクトリと鍵の変更権限は管理者に限定してください。アプリは公開鍵を作成・更新しません。
2. 発行者は次の形式の JSON を UTF-8 に変換し、そのバイト列を Ed25519 で署名します。秘密鍵は発行側に保管します。日時は Unix 秒で、開始を含み終了を含みません。

```json
{"product":"folium","organization":"試験法人","not_before":1798761600,"expires_at":1830297600}
```

3. 元のバイト列と署名をそれぞれ標準 Base64 で符号化します。必要なパディングを付け、文字列として `payload` と `signature` の 2 項目を持つ JSON に格納します。ファイルの上限は 16 KiB です。[テストの発行例](tests/license.rs) は毎回一時鍵を生成します。
4. 利用者が登録すると、アプリは署名と期間を検証し、成功した場合だけ `~/Library/Application Support/Folium/license.json` を置き換えます。

## Rust API

```rust,no_run
use folium_license::Store;
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let store = Store::local()?;
    store.activate(Path::new("issued.json"))?;
    println!("{:?}", store.status()?);
    Ok(())
}
```

`status()` は毎回署名を確認します。状態は未登録、開始前、有効、期限切れの 4 種類です。署名不一致や読み込み失敗はエラーになります。`remove()` は端末に登録したコピーを削除します。未登録のまま繰り返し呼び出せます。

時刻は端末の時計に依存します。発行者による失効通知、台数制限、時計の巻き戻し検知には対応していません。
