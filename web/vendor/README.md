# pdf.js

[pdf.js](https://github.com/mozilla/pdf.js) shows the PDFs. Only the files in use are here, unchanged, from the `pdfjs-dist` package on npm. The build embeds them in the executable.

| Item | Value |
|---|---|
| Version | 6.5.438 (published on 2026-11-01) |
| Source | <https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-6.5.438.tgz> |
| SHA-256 | `7461aefcd27c4ef0dd76f9ca5760f09466eb6b3f934432670c12132e7b3d6faa` |
| Size | 196 files, 4,171,411 bytes |
| License | Apache-2.0 for pdf.js itself. See [Licenses](#licenses) for each bundled part |

| File | Purpose |
|---|---|
| `pdf.min.mjs`, `pdf.worker.min.mjs` | pdf.js itself, in the legacy build, which supports more browsers |
| `cmaps/` | Character code maps for Japanese and other languages |
| `standard_fonts/` | Stand-ins for Symbol and ZapfDingbats when they are not embedded. The other standard fonts come from the device |
| `wasm/` | Decoders for JPEG 2000, JBIG2 and ICC profiles |
| `iccs/` | Conversion table for CMYK |

`pdf.sandbox.*` and `quickjs-eval.*`, which run the scripts in a PDF, are left out on purpose. Leave them out when updating, too.

Liberation Sans (`standard_fonts/LiberationSans-*.ttf`), the stand-in for Helvetica and Arial, is also left out. It is under GPL-2.0, so distributing it inside the executable would bring conditions such as providing the source of the font. When the device has no substitute, pdf.js requests this file and gets a 404, but the text still appears in the default sans-serif font of the browser.

## Licenses

Paths are relative to `pdfjs/`, except for `LICENSE_CORE_JS`.

| Part | License | Full text |
|---|---|---|
| `pdf.min.mjs`, `pdf.worker.min.mjs` | Apache-2.0 | `LICENSE` |
| core-js 3.51.0, included in the two files above | MIT | [LICENSE_CORE_JS](LICENSE_CORE_JS) |
| `cmaps/` | BSD-3-Clause (Adobe) | `cmaps/LICENSE` |
| `iccs/` | CC0-1.0 | `iccs/LICENSE` |
| `standard_fonts/Foxit*.pfb` | BSD-3-Clause (PDFium) | `standard_fonts/LICENSE_FOXIT` |
| `wasm/jbig2*` | BSD-3-Clause and Apache-2.0 for the PDFium part, Apache-2.0 for the pdf.js part | `wasm/LICENSE_JBIG2`, `wasm/LICENSE_PDFJS_JBIG2` |
| `wasm/openjpeg*` | BSD-2-Clause | `wasm/LICENSE_OPENJPEG`, `wasm/LICENSE_PDFJS_OPENJPEG` |
| `wasm/qcms_bg.wasm` | MIT | `wasm/LICENSE_QCMS`, `wasm/LICENSE_PDFJS_QCMS` |

The npm package does not contain `LICENSE_CORE_JS`, so it was taken from [the same version of core-js](https://github.com/zloirock/core-js/blob/v3.51.0/LICENSE).

## Updating

1. Choose a version published at least 7 days ago, and note `dist.integrity` (sha512) from `https://registry.npmjs.org/pdfjs-dist/<version>`.
2. Download it into an empty folder, check that it matches the noted value, and extract it.

   ```sh
   curl -fsSLO https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-<version>.tgz
   openssl dgst -sha512 -binary pdfjs-dist-<version>.tgz | openssl base64 -A
   tar -xzf pdfjs-dist-<version>.tgz
   ```

3. Replace the contents of `web/vendor/pdfjs` with the following from `package/`.
   - `LICENSE`, `legacy/build/pdf.min.mjs`, `legacy/build/pdf.worker.min.mjs`
   - `cmaps/`, `iccs/`
   - `standard_fonts/` (without `LiberationSans-*.ttf` and `LICENSE_LIBERATION`)
   - `wasm/` (without `quickjs-eval.*` and `LICENSE*QUICKJS`)
4. Run the web tests. `whole.test.ts` runs pdf.js itself, and fails when it no longer reports missing images, fonts and colours as the covers expect.
5. Make the checksums again in `web/vendor`. `cargo test` checks that they match the embedded files.

   ```sh
   find pdfjs -type f | LC_ALL=C sort | xargs shasum -a 256 > pdfjs.sha256
   ```

6. Look up the version of `core-js` in `pdf.min.mjs`. If it has changed, replace `LICENSE_CORE_JS` with the one of the same version.
7. Update the tables in this document, then open PDFs with Japanese text, with Helvetica and Arial that are not embedded, with JPEG 2000 images, with a password, and a broken one to check them.
