import { pagesToKeep } from "./nav.js";
// Not `<link rel="preload">` or a hidden `<img>`: under `no-store` the browser
// would fetch the page again when it is shown.
export class PageCache {
    #held = new Map();
    #pageCount;
    #load;
    constructor(pageCount, load) {
        this.#pageCount = pageCount;
        this.#load = load;
    }
    async open(page) {
        const keep = pagesToKeep(page, this.#pageCount);
        for (const [number, held] of this.#held) {
            if (!keep.includes(number)) {
                this.#held.delete(number);
                held.abort.abort();
                held.url.then((url) => URL.revokeObjectURL(url), () => { });
            }
        }
        const current = this.#hold(page);
        const url = await current.url;
        if (this.#held.get(page) === current) {
            for (const number of keep) {
                this.#hold(number);
            }
        }
        return url;
    }
    #hold(page) {
        const existing = this.#held.get(page);
        if (existing) {
            return existing;
        }
        const abort = new AbortController();
        const held = {
            abort,
            url: this.#load(page, abort.signal).then((blob) => URL.createObjectURL(blob)),
        };
        this.#held.set(page, held);
        held.url.catch(() => {
            if (this.#held.get(page) === held) {
                this.#held.delete(page);
            }
        });
        return held;
    }
}
