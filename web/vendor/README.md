# pdf.js

PDF の表示に使う [pdf.js](https://github.com/mozilla/pdf.js) です．npm に公開されている `pdfjs-dist` から，使うファイルだけを変更せずに置いています．ビルドで実行ファイルに埋め込みます．

| 項目 | 値 |
|---|---|
| 版 | 6.5.438（2026-11-01 公開） |
| 取得元 | <https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-6.5.438.tgz> |
| SHA-256 | `7461aefcd27c4ef0dd76f9ca5760f09466eb6b3f934432670c12132e7b3d6faa` |
| 容量 | 201 ファイル，4,767,289 バイト |
| ライセンス | Apache-2.0（`pdfjs/LICENSE`）．フォント，CMap，画像の復号器のものは，それぞれのフォルダにあります |

| ファイル | 用途 |
|---|---|
| `pdf.min.mjs`，`pdf.worker.min.mjs` | 本体．対応するブラウザが広い legacy 版 |
| `cmaps/` | 日本語などの文字コードの対応表 |
| `standard_fonts/` | 埋め込まれていない標準フォントの代わり |
| `wasm/` | JPEG 2000，JBIG2，ICC プロファイルの復号器 |
| `iccs/` | CMYK の変換表 |

PDF の中のスクリプトを動かす `pdf.sandbox.*` と `quickjs-eval.*` は，意図して入れていません．更新のときも入れないでください．

## 更新

1. 公開から 7 日以上たった版を選び，`https://registry.npmjs.org/pdfjs-dist/<版>` の `dist.integrity`（sha512）を控えます．
2. 空のフォルダに取得し，控えた値と一致することを確かめて展開します．

   ```sh
   curl -fsSLO https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-<版>.tgz
   openssl dgst -sha512 -binary pdfjs-dist-<版>.tgz | openssl base64 -A
   tar -xzf pdfjs-dist-<版>.tgz
   ```

3. `web/vendor/pdfjs` の中身を，`package/` の次のものに入れ替えます．
   - `LICENSE`，`legacy/build/pdf.min.mjs`，`legacy/build/pdf.worker.min.mjs`
   - `cmaps/`，`standard_fonts/`，`iccs/`
   - `wasm/`（`quickjs-eval.*` と `LICENSE*QUICKJS` を除く）
4. `web/vendor` でチェックサムを作り直します．`cargo test` が，埋め込んだ中身との一致を確かめます．

   ```sh
   find pdfjs -type f | LC_ALL=C sort | xargs shasum -a 256 > pdfjs.sha256
   ```

5. この文書の表を直し，日本語，JPEG 2000，パスワード付き，壊れた PDF を開いて確かめます．
