# Volans

Volans is a personal viewer for images and PDFs. `README.md` has how to use it, how to run it and the test commands.

## Layout

- `src/scan.rs`: reads the library and builds works and pages. Never touches the database
- `src/reconcile.rs`: matches the works found with the known ones and follows renames (pure functions)
- `src/store.rs`: SQLite. When you change the schema, raise `user_version` and write a migration
- `src/hide.rs`: tells which paths belong to hidden works and authors, and follows hidden folders to their new names (pure functions). `works.hidden` alone decides what is shown; every list takes a `Scope`
- `src/thumb.rs`: measures and shrinks covers (pure functions). Raise `VERSION` when a change alters the output
- `src/author.rs`: derives the authors from the paths of the works, and their IDs from a key kept in the data folder
- `src/library.rs`: connects scanning and storage, reads the original pages, and keeps the thumbnails, including the covers of PDFs that browsers send
- `src/memory.rs`: makes glibc return freed memory to the system. `main` calls it before starting any thread
- `src/search.rs`: evens out spelling variants and searches (pure functions). The index stays in memory
- `src/access.rs`: verifies the JWT of Cloudflare Access and refreshes the public keys
- `src/web.rs`: HTTP. The HTML is in `templates/`; the pages of books and authors extend `list.html`. Add routes to `routes`; `router` wraps the verification around them
- `src/assets.rs`: the embedded files of the pages. `build.rs` compiles `web/src/` with `tsc` and lists the files of pdf.js
- `web/src/list.ts`: the list. It must run before the first paint, so `<head>` loads it as a classic script, not as a module
- `web/src/search.ts`: the search box. The server renders the results as HTML
- `web/src/confirm.ts`: asks before the tab for hidden books opens
- `web/src/pick.ts`: the mode of a list that hides and shows books and authors
- `web/src/hiding.ts`: the words of that mode, the line its requests wait in, and whether a list that the browser kept is out of date. Does not touch the DOM
- `web/src/remember.ts`: the searches a tab can return to, shared by the list and the reader. Does not touch the DOM
- `web/src/trail.ts`: decides which search a list shows as the tab moves through its history. Does not touch the DOM
- `web/src/place.ts`: the places of lists and results to return to, shared by the list and the reader, and where a card goes then. Does not touch the DOM
- `web/src/before.ts`: decides where the list was before a search. Does not touch the DOM
- `web/src/comeback.ts`: reads the place of the opened card from the list, and brings the list back to it
- `web/src/top.ts`: the button that leads back to the top of a long list
- `web/src/covers.ts`: finds the PDFs on the screen without a cover, has them drawn one at a time, and sends the covers to the server
- `web/src/drawer.ts`: draws the first page of a PDF, with the way to pdf.js in `pdf.ts`. `covers.ts` loads it only when a cover is missing
- `web/src/whole.ts`: opens the PDFs for `drawer.ts`, and tells whether pdf.js could draw all of a page. Does not touch the DOM. Its tests run pdf.js itself
- `web/src/undrawn.ts`: decides which PDFs to draw, and remembers those that failed in this tab. Does not touch the DOM
- `web/src/ranges.ts`: reads the parts of a file for `drawer.ts`, up to a limit. Does not touch the DOM
- `web/src/reader.ts`: the reader. Keep the differences between images and PDFs inside `images.ts` and `pdf.ts`
- `nav.ts`, `pages.ts`, `progress.ts`, `spread.ts`, `swipe.ts`, `layout.ts`, `renewal.ts`: the parts of the reader that do not touch the DOM
- `web/vendor/`: pdf.js. Never edit it by hand; replace it by following the `README.md` in it
- `scripts/install-typescript.sh`: installs the TypeScript pinned in `mise.toml`, for CI and Docker
- When you add a module to `web/src/`, add it to the list in `src/assets.rs` too

## Rules

- Never write to the library.
- Never build a path from a request. Accept only IDs and page numbers.
- Never follow symlinks. Never serve SVG.
- Never put titles, file names, paths or search words in logs, URLs or `<title>`, nor in error messages.
- Never loosen the CSP. No inline scripts or styles (including `style` attributes), external CDNs, fonts or analytics. The only exception is `'wasm-unsafe-eval'` on the response of the pdf.js worker.
- Never listen on anything but 127.0.0.1 with `--no-auth`.
- With Access configured, only `/healthz` may skip verification. Never log JWTs or email addresses.
- Never let a hidden book, its author or its files show outside `/hidden`, not even in a number, except when it is opened by its own address, in a search that asks for hidden books, and in the answers to requests that hide or show, which name IDs.
- Never write to SQLite when nothing has changed.
- Never store a cover sent by a browser as it is. Check its size before decoding, encode it again, and accept it only for the version of the PDF it was drawn from.
- Never record a failure of the network, the sign-in or one browser as a PDF that cannot be drawn. The only exception is a file of pdf.js that was missing for a moment: pdf.js does not say so, and the PDF is left alone in that tab.
- Never put real titles or images in code, tests or commits. Tests create their own data.
- Get approval before adding a direct dependency.

## Style

- Name Rust modules `<module>.rs`, not `mod.rs`.
- Write comments only to say why another approach was not taken.
- Write everything in English: the interface, messages, logs, comments, test names and documents. Japanese is only for test and sample data that checks how Japanese is handled.
- Count pages from 1 everywhere: the database, the API and the interface.
