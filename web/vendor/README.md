# pdf.js

PDF の表示に使う [pdf.js](https://github.com/mozilla/pdf.js) です．npm に公開されている `pdfjs-dist` から，使うファイルだけを変更せずに置いています．ビルドで実行ファイルに埋め込みます．

| 項目 | 値 |
|---|---|
| 版 | 6.5.438（2026-11-01 公開） |
| 取得元 | <https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-6.5.438.tgz> |
| SHA-256 | `7461aefcd27c4ef0dd76f9ca5760f09466eb6b3f934432670c12132e7b3d6faa` |
| 容量 | 196 ファイル，4,171,411 バイト |
| ライセンス | 本体は Apache-2.0．同梱物ごとのものは「ライセンス」の節にあります |

| ファイル | 用途 |
|---|---|
| `pdf.min.mjs`，`pdf.worker.min.mjs` | 本体．対応するブラウザが広い legacy 版 |
| `cmaps/` | 日本語などの文字コードの対応表 |
| `standard_fonts/` | 埋め込まれていない Symbol と ZapfDingbats の代わり．ほかの標準フォントは端末のものを使う |
| `wasm/` | JPEG 2000，JBIG2，ICC プロファイルの復号器 |
| `iccs/` | CMYK の変換表 |

PDF の中のスクリプトを動かす `pdf.sandbox.*` と `quickjs-eval.*` は，意図して入れていません．更新のときも入れないでください．

Helvetica と Arial の代わりになる Liberation Sans（`standard_fonts/LiberationSans-*.ttf`）も入れていません．GPL-2.0 が適用され，実行ファイルに埋め込んで配ると，フォントのソースの提供などの条件が付くためです．代わりの書体が端末にないときは，pdf.js がこのファイルを求めて 404 になりますが，文字はブラウザの既定のサンセリフ体で表示されます．

## ライセンス

パスは，`LICENSE_CORE_JS` を除いて `pdfjs/` からのものです．

| 対象 | ライセンス | 全文 |
|---|---|---|
| `pdf.min.mjs`，`pdf.worker.min.mjs` | Apache-2.0 | `LICENSE` |
| 上の 2 つに含まれる core-js 3.51.0 | MIT | [LICENSE_CORE_JS](LICENSE_CORE_JS) |
| `cmaps/` | BSD-3-Clause（Adobe） | `cmaps/LICENSE` |
| `iccs/` | CC0-1.0 | `iccs/LICENSE` |
| `standard_fonts/Foxit*.pfb` | BSD-3-Clause（PDFium） | `standard_fonts/LICENSE_FOXIT` |
| `wasm/jbig2*` | PDFium の部分は BSD-3-Clause と Apache-2.0，pdf.js の部分は Apache-2.0 | `wasm/LICENSE_JBIG2`，`wasm/LICENSE_PDFJS_JBIG2` |
| `wasm/openjpeg*` | BSD-2-Clause | `wasm/LICENSE_OPENJPEG`，`wasm/LICENSE_PDFJS_OPENJPEG` |
| `wasm/qcms_bg.wasm` | MIT | `wasm/LICENSE_QCMS`，`wasm/LICENSE_PDFJS_QCMS` |

`LICENSE_CORE_JS` は npm のパッケージに入っていないため，[core-js の同じ版](https://github.com/zloirock/core-js/blob/v3.51.0/LICENSE) から取りました．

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
   - `cmaps/`，`iccs/`
   - `standard_fonts/`（`LiberationSans-*.ttf` と `LICENSE_LIBERATION` を除く）
   - `wasm/`（`quickjs-eval.*` と `LICENSE*QUICKJS` を除く）
4. `web/vendor` でチェックサムを作り直します．`cargo test` が，埋め込んだ中身との一致を確かめます．

   ```sh
   find pdfjs -type f | LC_ALL=C sort | xargs shasum -a 256 > pdfjs.sha256
   ```

5. `pdf.min.mjs` の中の `core-js` の版を調べ，変わっていれば `LICENSE_CORE_JS` を同じ版のものに入れ替えます．
6. この文書の表を直し，日本語，埋め込みのない Helvetica と Arial，JPEG 2000，パスワード付き，壊れた PDF を開いて確かめます．
