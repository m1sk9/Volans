# Volans

[![CI](https://github.com/m1sk9/Volans/actions/workflows/ci.yaml/badge.svg)](https://github.com/m1sk9/Volans/actions/workflows/ci.yaml)
[![Release Volans](https://github.com/m1sk9/Volans/actions/workflows/release.yaml/badge.svg)](https://github.com/m1sk9/Volans/actions/workflows/release.yaml)
[![Apache License 2.0](https://img.shields.io/github/license/m1sk9/Volans?color=%239944ee)](https://github.com/m1sk9/Volans/blob/main/LICENSE)

**Volans** is a lightweight, fast book viewer named after Volans, the flying fish constellation.

```shell
# Latest Release
docker pull ghcr.io/m1sk9/volans:latest

# Major Release
docker pull ghcr.io/m1sk9/volans:v0

# Specific Release
docker pull ghcr.io/m1sk9/volans:v0.1.0
```

## Features

- **Images and PDFs**: Volans shows folders of images and PDF files as books in your browser.
- **Right-Bound Reading**: Every book is right-bound, with two-page spreads, swipes and keyboard controls.
- **Remembers Your Place**: Volans keeps your reading position, even after a folder or a PDF is renamed or moved.
- **Authors**: Volans lists your books by author, taken from the topmost folders of your library.
- **Search**: Volans finds books and pages by the names of books, folders and files.
- **Hidden Books**: Volans keeps the books and authors you hide out of the lists and the search.
- **Read-Only Library**: Volans never writes to your library. Everything it stores goes to a separate folder.
- **Cloudflare Access**: Volans can sit behind Cloudflare Access, and verifies that each request came through it.
- **Lightweight**: Volans is a single Rust binary with its pages built in, and its image is based on [distroless](https://github.com/GoogleContainerTools/distroless).
- **OSS**: Volans is open-source and licensed under the Apache License 2.0.

### Library

A folder that directly contains images is one book, and so is a PDF file. Folders are read up to 8 levels deep.

- Supports JPEG, PNG, WebP, GIF and PDF, recognized by their content and not by their extension
- Sorts pages in natural order (`2` comes before `10`)
- Scans at startup, every 10 minutes, and when you press the rescan button
- Skips folders and PDFs changed within the last 60 seconds, as they may still be being copied, and picks them up later
- Keeps the reading position when a folder or a PDF is renamed or moved; if its content changes at the same time, it becomes a different book

### Authors

**Books** and **Authors** at the top of the list switch between all books and the authors. The author of a book is the topmost folder it is in, so both `author/book` and `author/series/book` work.

- Shows each author with the number of books and the first cover there is, in natural order
- Collects the PDFs directly in the library under **No author**, at the end
- Treats a topmost folder that directly contains images as an author too, with that book among the books of the author
- Follows the names of the folders: after a rename and a rescan, the author has the new name and a new URL, and the old one leads to the list of authors
- Opens an author from the name below a book too, and returns from a book to the author it was opened from

The URL of an author has an ID instead of the name. The IDs are made with a random key, `authors.key` in the folder given to `--data`. If the key is deleted or damaged, Volans makes a new one at the next start, and only the URLs of authors change; if it cannot be read, Volans does not start.

### Covers

The first page of an image book becomes its cover, a JPEG of 800px on the long edge. It is made when it is first shown, made again when the first page changes, and deleted when the book is gone.

- Broken images and images over 80 million pixels get a card with only the title
- The button at the top right of the list hides covers; the browser remembers the choice, and hidden covers are neither loaded nor drawn

The cover of a PDF is its first page. The server cannot draw PDFs, so the first browser that shows the book draws the cover and sends it to the server, which keeps it for every device.

- Shows the title until the cover is ready, and then puts it in the same place, so nothing moves; the next time the list is opened, the cover has the shape of the page
- Draws only the books on or near the screen, one at a time, and stops when they leave it
- Reads only the parts of the file it needs, at most 32 MiB
- Keeps the cover when the PDF is renamed or moved, makes it again when the PDF changes, and deletes it when the book is gone
- Leaves the title on a PDF that has a password, is broken or needs more than 32 MiB for its first page, and does not try it again until it changes
- Tries again on the next visit when the connection or the sign-in failed
- Leaves the title when a browser could not draw a PDF, or not all of it, such as for lack of memory or because a file of pdf.js was missing for a moment; that browser tries again in a new tab, and others whenever they show the book
- Leaves the title on a PDF whose first page is all white
- Draws nothing in a browser that hides the pixels of pictures from pages, as some do against fingerprinting, or that has WebAssembly turned off; covers drawn elsewhere still show

### Returning to the List

The list button, `Esc` and going back return from a book to the list as it was left, with the book at the same height and the focus on it. Going back from an author does the same, and so do the results of a search.

- Follows the book when it has moved within **Continue reading**, or when other books or results around it have changed; if it is no longer there, returns to about the same height of the page
- Keeps the book in sight when the size of the window has changed or covers were hidden or shown in the meantime
- Shows the top of a list opened with **Books**, **Authors**, the logo or its address, or from a book opened by its address
- Keeps the last 50 places in the browser tab only, with random IDs and no names

### Back to Top

After about one screen of scrolling, a button at the bottom right of the books, the authors, the books of an author and the results of a search returns to the top of the page. It scrolls there at once if your device is set to reduce motion.

### Search

Searches the names of books, folders and files. Words separated by spaces must all match.

- Ignores the differences between full-width and half-width, upper and lower case, and katakana and hiragana
- Opens the book at the page when the match is a file name
- Returns from a book to the results it was opened from, searched again; going back from an author opened there does the same
- Returns to the list as it was before the search with `Esc`, by clearing the box or by going back
- Returns each book and author to its own search; a tab remembers the last 5, and an older one leads to the list without the search
- Leaves no search words in URLs, the history or logs, only a random ID
- Forgets a search when you clear it, and all searches of the tab when you leave them for a list with **Books**, **Authors**, its address or by going back, or close the browser tab; going forward again then shows the list

| Key   | Action                 |
| ----- | ---------------------- |
| `/`   | Move to the search box |
| `Esc` | Leave the search       |

### Hidden Books

A hidden book, or every book of a hidden author, is only under **Hidden**, and in a search that includes hidden books. It is left out of the books, the authors and their numbers of books, **Continue reading**, all other searches, and the list of files that could not be added.

- Keeps a book hidden when it is renamed, moved, changed or away for a while
- Hides a copy of a hidden book too, as it may be on the way to another folder; show the copy to have it in the lists. The same goes for a book with the same content that was already there, once it is renamed or moved
- Shows the original too, if it was missing while you showed the copy and comes back later
- Hides the books added or moved to the folder of a hidden author later, from the scan that finds them
- Shows a single book of a hidden author again when you ask for it, and keeps it shown until it leaves the folder or is away for a while
- Shows all books of an author when the author is shown again, even those hidden one by one before
- Follows a hidden author to the new name of the folder, if all of its books went there and no shown books are in it; otherwise the books stay hidden, but those added later are shown. This is so when all books were copied to the new folder before the old one was removed
- Leaves a book shown that lies inside the folder of a hidden book; its card still names that folder

A book that is renamed and changed at the same time becomes a different book, which is shown unless its author is hidden.

Hiding is for tidiness, not for protection: a hidden book still opens at its own address, for everybody who may use Volans.

**Hide…** at the right end of the tabs puts a button on every book and author, and another for the whole author on the page of an author. The rows of files that a search has found have the button of their book. What you hide turns pale and stays until you press **Done**, so the same button can take it back. Everything then returns to how it was before: taking back an author leaves the books that were hidden before it hidden, taking back a shown author leaves those that were shown before it shown, and a book that was found in the meantime goes with the others. After a book and its author were both pressed, only the later press can be taken back; the other button then hides or shows as usual. Until **Done**, the buttons are all there is to press: books and authors do not open. If hiding or showing fails, **Done** keeps the list as it is, with the reason. The books under **No author** can only be hidden one by one.

**Hidden**, next to **Books** and **Authors**, opens the hidden books, which have their own authors and search. **Show…** there works like **Hide…**. The tab asks before it opens, so that a slip of the finger shows nothing; it does not ask for a password.

**Include hidden books**, above the results of a search, looks among the hidden books too and marks those it finds with **Hidden**. It is there whether or not anything is hidden, but not under **Hidden**, where a search finds only hidden books. In **Hide…**, the books in these results stay, and only the mark comes and goes.

- Is off at first, and stays as it is while you change the words, when you return from a book or an author to the results, and when you rescan or press **Done**
- Goes off when the search ends, with `Esc`, an empty box or another list, and when you reload the page, also to sign in again
- Comes back with the results of a book: after you took it off, going forward to a book that was opened with it and returning from there shows those results again, with the hidden books and the box checked

A list that is open elsewhere shows the change once it is loaded again. Going back in the same browser always loads it again.

### Reading

| Control                                                                    | Action                                              |
| -------------------------------------------------------------------------- | --------------------------------------------------- |
| Press the left 40% of the screen, swipe left to right, `←`, `Space`        | Next page                                           |
| Press the right 40% of the screen, swipe right to left, `→`, `Shift+Space` | Previous page                                       |
| Press the center of the screen                                             | Show or hide the controls                           |
| Slider at the bottom                                                       | Choose a page                                       |
| `Home` / `End`                                                             | First / last page                                   |
| `S`                                                                        | Switch between spreads and single pages             |
| `C`                                                                        | Shift the pairs of a spread by one page             |
| `Z`                                                                        | Switch between the whole page and fitting the width |
| `↑` / `↓`, wheel or drag, while fitting the width                          | Move up and down                                    |
| `F`                                                                        | Switch full screen                                  |
| `Esc`                                                                      | Return to the list                                  |

- Spreads appear when the screen is wider than it is tall; a landscape page is shown alone
- The buttons for `S` and `C` are hidden while the screen is taller than it is wide
- The spread and shift settings are remembered for each book
- On phones and tablets, pinch to zoom; swiping while zoomed in moves the view and does not turn the page

### PDF

PDFs are drawn in the browser with a bundled [pdf.js](https://github.com/mozilla/pdf.js), which loads only the parts it needs.

- Explains why when a PDF has a password or is broken; neither can be read
- Does not run scripts, follow links or load external files in a PDF
- Does not support selecting text or searching the text of a PDF
- Uses the fonts of your device when a PDF does not embed its own, such as Japanese fonts, Helvetica or Arial, so the look depends on the device

## Installation

You can install Volans using Docker. Images are published for Linux on AMD64 and ARM64.

```shell
docker pull ghcr.io/m1sk9/volans:v0
```

Volans does not start until you choose how it is protected: with [Cloudflare Access](#cloudflare-access), or with nothing but its address, for use on a single machine.

In the examples, replace `<library>` with the absolute path of your library.

- The container runs as a non-root user with UID 65532, which must be able to read the library
- If you mount your own folder on `/data`, that user must also be able to write to it
- The licenses of the bundled software are in `/licenses` of the image

### Behind Cloudflare Access

Set up [Cloudflare Access](#cloudflare-access) first, then replace `<team>` and `<aud-tag>` with your own values.

```shell
docker run --rm --init -p 127.0.0.1:4870:4870 \
  --mount type=bind,src=<library>,dst=/library,readonly \
  --mount type=volume,src=volans-data,dst=/data \
  --env VOLANS_ACCESS_TEAM_DOMAIN=<team>.cloudflareaccess.com \
  --env VOLANS_ACCESS_AUD=<aud-tag> \
  ghcr.io/m1sk9/volans:v0 --listen 0.0.0.0:4870
```

The same setup with Docker Compose:

```yaml
services:
  app:
    image: ghcr.io/m1sk9/volans:v0
    command: ["--listen", "0.0.0.0:4870"]
    init: true
    ports:
      - "127.0.0.1:4870:4870"
    environment:
      VOLANS_ACCESS_TEAM_DOMAIN: <team>.cloudflareaccess.com
      VOLANS_ACCESS_AUD: <aud-tag>
    volumes:
      - <library>:/library:ro
      - volans-data:/data
    restart: always

volumes:
  volans-data:
```

Open Volans at the host name of your Access application. A request that reaches the published port without going through Access is answered with 403.

The examples publish the port only on the host itself, for a `cloudflared` running there. Volans speaks plain HTTP, so anybody on the way could read your books and reuse a token until it expires. If `cloudflared` runs on another host, connect the two over an encrypted path, such as a VPN.

### On a Single Machine

> [!IMPORTANT]
> With `--no-auth`, Volans listens only on 127.0.0.1, even inside a container. Publishing a port with `-p` does not make it reachable. The container works only on a Linux host whose network it shares, and only from a browser on that same host.

> [!WARNING]
> Never connect a tunnel or a reverse proxy to Volans while it runs with `--no-auth`. It could let anybody read your library. Volans refuses requests that carry the headers of Cloudflare, but it cannot recognize other proxies. Use [Cloudflare Access](#cloudflare-access) instead.

```shell
docker run --rm --init --network host \
  --mount type=bind,src=<library>,dst=/library,readonly \
  --mount type=volume,src=volans-data,dst=/data \
  ghcr.io/m1sk9/volans:v0 --no-auth
```

The same setup with Docker Compose:

```yaml
services:
  app:
    image: ghcr.io/m1sk9/volans:v0
    command: ["--no-auth"]
    init: true
    network_mode: host
    volumes:
      - <library>:/library:ro
      - volans-data:/data
    restart: always

volumes:
  volans-data:
```

Open <http://127.0.0.1:4870>.

### Memory

Give the container 1 GiB. Volans needs little while you read, and the most while it makes covers, which it does once for each book.

| Work                                                                                          | Peak   |
| --------------------------------------------------------------------------------------------- | ------ |
| Reading images of 1 to 12 MB, 6 pages at once                                                 | 70 MB  |
| Making 400 covers of 3 to 18 million pixels, requested 48 at once, while scanning and listing | 200 MB |
| Keeping 210 covers of PDFs that browsers send, 48 at once                                    | 25 MB  |

A single picture of about 80 million pixels, the largest that gets a cover, needs more, depending on its format:

| Cover of 80 million pixels, one alone               | File  | Peak   |
| --------------------------------------------------- | ----- | ------ |
| Ordinary (baseline) JPEG                            | 22 MB | 280 MB |
| Progressive JPEG without chroma subsampling (4:4:4) | 23 MB | 730 MB |
| Lossy WebP with transparency                        | 67 MB | 860 MB |
| Progressive CMYK JPEG                               | 70 MB | 970 MB |

These were measured with made-up books in a Linux container with 4 CPUs and a limit of 1 GiB, and do not include the file cache of the system.

- A larger file, up to the limit of 128 MiB, and pages being read at the same time add to these, so the last rows can need more than 1 GiB
- Covers of more than 9 million pixels are made fewer at a time, and those of more than 27 million one at a time

### Running from Source

You need stable Rust 1.89 or later, a C compiler, which builds the bundled SQLite and cryptography libraries, and the TypeScript 7 executable pinned in `mise.toml`. Node.js and npm are not needed.

```shell
git clone https://github.com/m1sk9/Volans.git
cd Volans
mise trust
mise install
mise exec -- cargo run --example make-sample -- local/library
mise exec -- cargo run -- --library local/library --data local/data --no-auth
```

Open <http://127.0.0.1:4870>, and press Ctrl+C to stop. `make-sample` creates sample images and a PDF that show only page numbers. To read your own books, skip it and pass your folder to `--library`.

[mise](https://mise.jdx.dev) installs TypeScript here. Without mise, install the same version on macOS or Linux with the script below, add `<new folder>/lib` to your `PATH`, and run the `cargo` commands without `mise exec --`.

```shell
scripts/install-typescript.sh <new folder>
```

### Updating

An update may change the database in the folder given to `--data`, and older versions refuse to start with it. To be able to go back, stop Volans and copy the whole folder before you update. Going back to the copy also brings back the reading positions and the hidden books of that time.

The version that adds hidden books changes the database; 0.5.0 and earlier cannot open it.

## Configuration

Volans is configured with command-line options, and with environment variables for Cloudflare Access.

| Key         | Description                                                                                                              | Default Value                      |
| ----------- | ------------------------------------------------------------------------------------------------------------------------ | ---------------------------------- |
| `--library` | Folder of your books. Volans only reads it.                                                                              | Required (`/library` in the image) |
| `--data`    | Folder for the index, reading positions and covers. It must be outside the library, and is created if it does not exist. | Required (`/data` in the image)    |
| `--no-auth` | Run without authentication. Volans then listens only on 127.0.0.1.                                                       | Not set                            |
| `--listen`  | Address to listen on. An address other than 127.0.0.1 needs Cloudflare Access.                                           | `127.0.0.1:4870`                   |

### Environment Variables

| Key                         | Description                                                                                 | Default Value |
| --------------------------- | ------------------------------------------------------------------------------------------- | ------------- |
| `VOLANS_ACCESS_TEAM_DOMAIN` | Your team domain, as `<team>.cloudflareaccess.com` without `https://`.                      | Not set       |
| `VOLANS_ACCESS_AUD`         | Application Audience (AUD) tag of your Access application, 64 lowercase hexadecimal digits. | Not set       |

Volans needs either both variables or `--no-auth`. It refuses to start with neither, with only one of the variables, with a malformed value, or with the variables and `--no-auth` together.

### Cloudflare Access

[Cloudflare Access](https://developers.cloudflare.com/cloudflare-one/access-controls/) takes care of signing in, and its policies decide who may pass. Volans has no sign-in page and no users of its own. It verifies the token that Access adds to each request in the `Cf-Access-Jwt-Assertion` header.

- Checks every request, including those from 127.0.0.1, and answers 403 without a reason when the check fails; the log has the kind of failure, but nothing from the token
- Leaves only `/healthz` open, for health checks such as those of Kubernetes; it answers an empty 200
- Downloads the public keys from your team domain over HTTPS, every hour and when a token names an unknown key, but at most once every 60 seconds, or 5 seconds after a failure
- Keeps using the keys it has when a download fails, and lets nobody in while it has none; an hourly download that fails or comes too soon after another is tried again within about a minute
- Allows the clock of the server to be off by up to 30 seconds

## Development

### Changing the Pages

`cargo build` compiles the TypeScript in `web/src` with `tsc` and embeds the result, which is not committed. It compiles again only when `web/src`, `web/tsconfig.json` or `mise.toml` changes, and an error in the TypeScript fails the build.

The version and checksums of TypeScript are pinned only in `mise.toml`. The build never downloads it, and stops if `tsc` is missing or is another version.

The version of pdf.js and how to update it are described in [`web/vendor/README.md`](./web/vendor/README.md).

### Testing

```shell
cargo fmt --check
mise exec -- cargo clippy --all-targets -- -D warnings
mise exec -- cargo test
mise exec -- tsc -p web/tsconfig.test.json
mise exec -- node --test "web/test/*.test.ts"
```

The last command needs Node.js 24 or later, and no packages.

### Releasing

1. When changes reach `main`, release-please opens a release pull request and keeps it up to date. The version and `CHANGELOG.md` follow from the types of the commits.
2. Merging it creates a GitHub Release and publishes the images to `ghcr.io/m1sk9/volans`, tagged `latest`, the commit SHA, `vX`, `vX.Y` and `vX.Y.Z`.

Until 1.0.0, breaking changes raise only the `Y` of `0.Y`. Do not change the versions in `Cargo.toml` and `Cargo.lock` by hand.

## LICENSE

Volans is published under [Apache License 2.0](./LICENSE).

The bundled pdf.js, fonts and other parts have their own licenses, listed in [`web/vendor/README.md`](./web/vendor/README.md).

<sub>
    ® 2026 m1sk9
</sub>
