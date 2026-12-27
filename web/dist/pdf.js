var __rewriteRelativeImportExtension = (this && this.__rewriteRelativeImportExtension) || function (path, preserveJsx, extraExtensions, ignoreCase) {
    if (typeof path === "string" && /^\.\.?\//.test(path)) {
        if (extraExtensions) {
            for (var extension in extraExtensions) {
                var suffix = path.slice(-extension.length);
                if (suffix === extension || ignoreCase && suffix.toLowerCase() === extension.toLowerCase()) {
                    var output = extraExtensions[extension];
                    return output === extension ? path : path.slice(0, -extension.length) + output;
                }
            }
        }
        return path.replace(/\.(tsx)$|((?:\.d)?)((?:\.[^./]+?)?)\.([cm]?)ts$/i, function (m, tsx, d, ext, cm) {
            return tsx ? preserveJsx ? ".jsx" : ".js" : d && (!ext || !cm) ? m : (d + ext + "." + cm.toLowerCase() + "js");
        });
    }
    return path;
};
import { canvasScale } from "./layout.js";
import { Renewer } from "./renewal.js";
const PDFJS = "/static/pdfjs/";
/** pdf.js never lets go of a part of the file it has read. */
const BYTES_KEPT = 64 * 1024 * 1024;
export class PdfError extends Error {
}
function explain(error) {
    switch (error instanceof Error ? error.name : "") {
        case "PasswordException":
            return new PdfError("パスワード付きの PDF なので開けません．パスワードを外したファイルに置き換えてください．");
        case "InvalidPDFException":
            return new PdfError("PDF が壊れているので開けません．ファイルを入れ直してください．");
        case "ResponseException":
            return new PdfError("PDF を読み込めません．一覧に戻って再スキャンしてください．");
        default:
            return new PdfError("PDF を開けませんでした．");
    }
}
async function openPdf(url) {
    const pdfjs = (await import(__rewriteRelativeImportExtension(`${PDFJS}pdf.min.mjs`)));
    pdfjs.GlobalWorkerOptions.workerSrc = `${PDFJS}pdf.worker.min.mjs`;
    const task = pdfjs.getDocument({
        url,
        // Only the parts of the file that the shown pages need.
        disableAutoFetch: true,
        disableStream: true,
        // Keeps the browser cache out of it, which would let requests for the
        // same file through only one after another. pdf.js has no option for that.
        httpHeaders: { "If-Match": "*" },
        cMapUrl: `${PDFJS}cmaps/`,
        standardFontDataUrl: `${PDFJS}standard_fonts/`,
        wasmUrl: `${PDFJS}wasm/`,
        iccUrl: `${PDFJS}iccs/`,
        // Errors only: warnings can quote the content of the file.
        verbosity: 0,
    });
    let loaded = 0;
    task.onProgress = (progress) => {
        loaded = progress.loaded;
    };
    const destroy = () => {
        task.destroy().catch(() => { });
    };
    try {
        return { document: await task.promise, loaded: () => loaded, destroy };
    }
    catch (error) {
        destroy();
        throw error;
    }
}
export async function pdfSource(url) {
    const first = await openPdf(url).catch((error) => {
        throw explain(error);
    });
    const pageCount = first.document.numPages;
    const pdf = new Renewer(first, () => openPdf(url), BYTES_KEPT);
    const wide = new Map();
    async function load(number) {
        const { value, release } = pdf.acquire();
        try {
            const page = await value.document.getPage(number);
            const { width, height } = page.getViewport({ scale: 1 });
            wide.set(number, width > height);
            return new PdfPageView(number, page, width / height, release);
        }
        catch (error) {
            release();
            throw error;
        }
    }
    return {
        pageCount,
        // A drawn page takes tens of megabytes, unlike a compressed picture.
        reach: { ahead: 1, behind: 0 },
        isWide: (page) => wide.get(page) ?? false,
        async survey() {
            let found = false;
            for (let number = 1; number <= pageCount; number += 1) {
                if (!wide.has(number)) {
                    await load(number).then((page) => page.release(), () => wide.set(number, false));
                    found ||= wide.get(number) === true;
                }
            }
            return found;
        },
        // The cache releases a page that arrives after it was given up.
        open: load,
    };
}
class PdfPageView {
    element = document.createElement("div");
    ratio;
    #page;
    #letGo;
    #canvas;
    #drawing;
    constructor(number, page, ratio, letGo) {
        this.#page = page;
        this.#letGo = letGo;
        this.ratio = ratio;
        this.element.role = "img";
        this.element.ariaLabel = `${number} ページ`;
    }
    draw(box) {
        const scale = canvasScale(box, devicePixelRatio);
        const width = Math.round(box.width * scale);
        if (this.#drawing?.width === width) {
            return this.#drawing.done;
        }
        this.#drawing?.task.cancel();
        // A new canvas, so that the old picture stays until this one is complete.
        const canvas = document.createElement("canvas");
        canvas.width = width;
        canvas.height = Math.round(box.height * scale);
        const natural = this.#page.getViewport({ scale: 1 });
        const viewport = this.#page.getViewport({ scale: width / natural.width });
        const task = this.#page.render({ canvas, viewport });
        const done = task.promise.then(() => {
            discard(this.#canvas);
            this.#canvas = canvas;
            this.element.replaceChildren(canvas);
        }, (error) => {
            discard(canvas);
            throw error;
        });
        const drawing = { width, task, done };
        this.#drawing = drawing;
        done.catch(() => {
            if (this.#drawing === drawing) {
                this.#drawing = undefined;
            }
        });
        return done;
    }
    release() {
        this.#drawing?.task.cancel();
        this.#drawing = undefined;
        discard(this.#canvas);
        this.#canvas = undefined;
        this.#page.cleanup();
        this.#letGo();
    }
}
/** Frees the pixels at once instead of when the canvas is collected. */
function discard(canvas) {
    if (canvas) {
        canvas.width = 0;
        canvas.height = 0;
    }
}
