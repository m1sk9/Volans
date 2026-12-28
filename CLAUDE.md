# Volans

画像と PDF の個人用ビューア「Volans（とびうお座）」．使い方，起動，テストのコマンドは `README.md` にある．

## 構成

- `src/scan.rs`: 蔵書を読み，作品とページを組み立てる．DB には触れない
- `src/reconcile.rs`: 見つけた作品と既知の作品を照合し，改名を追う（純粋な関数）
- `src/store.rs`: SQLite．スキーマを変えるときは `user_version` を上げ，移行を書く
- `src/thumb.rs`: 表紙を測り，縮める（純粋な関数）．出力が変わる変更では `VERSION` を上げる
- `src/library.rs`: スキャンと保存をつなぎ，ページの原本を読み，サムネイルを保管する
- `src/search.rs`: 表記のゆれをそろえ，検索する（純粋な関数）．索引はメモリに置く
- `src/access.rs`: Cloudflare Access の JWT を検証し，公開鍵を取り直す
- `src/web.rs`: HTTP．`templates/` が HTML．ルートは `routes` に足す．検証は `router` がその外側に掛ける
- `src/assets.rs`: 埋め込む画面のファイル．`build.rs` が `web/src/` を `tsc` で変換し，pdf.js の一覧を作る
- `web/src/list.ts`: 一覧．最初の描画より前に動かすので，モジュールにせず `<head>` で読む
- `web/src/search.ts`: 検索欄．結果の HTML はサーバーが作る
- `web/src/reader.ts`: リーダー．画像と PDF の違いは `images.ts` と `pdf.ts` に閉じ込める
- `nav.ts`，`pages.ts`，`progress.ts`，`spread.ts`，`swipe.ts`，`layout.ts`，`renewal.ts`: リーダーのうち，DOM に触れない処理
- `web/vendor/`: pdf.js．手で直さず，中の `README.md` の手順で入れ替える
- `scripts/install-typescript.sh`: `mise.toml` で固定した TypeScript を入れる．CI と Docker が使う
- `web/src/` にモジュールを足したら，`src/assets.rs` の一覧にも足す

## 守ること

- 蔵書には書き込まない．
- リクエストからパスを組み立てない．受け取るのは ID とページ番号だけにする．
- symlink をたどらない．SVG を配信しない．
- 作品名，ファイル名，パス，検索語を，ログ，URL，`<title>` に出さない．エラーの文言にも含めない．
- CSP を緩めない．インラインの script と style（`style` 属性を含む），外部の CDN，フォント，解析を使わない．例外は，pdf.js の worker の応答に付ける `'wasm-unsafe-eval'` だけ．
- `--no-auth` のまま 127.0.0.1 以外で待ち受けない．
- Access の設定があるときに検証を省くのは `/healthz` だけにする．JWT とメールアドレスをログに出さない．
- 変化がないときは SQLite に書かない．
- 実在の作品名や画像を，コード，テスト，コミットに入れない．テストデータはテストの中で作る．
- 直接の依存を増やすときは，先に承認を得る．

## 書き方

- Rust のモジュールは `mod.rs` を使わず `<module>.rs` にする．
- コメントは英語で，別の方法を採らなかった理由だけを書く．
- 画面の文言は日本語にする．
- ページ番号は，DB，API，画面のすべてで 1 から数える．
