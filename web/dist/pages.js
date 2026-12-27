/** Pages that are ready or on their way, until they are out of reach. */
export class PageCache {
    #entries = new Map();
    #open;
    constructor(open) {
        this.#open = open;
    }
    get(page) {
        const existing = this.#entries.get(page);
        if (existing) {
            return existing.value;
        }
        const abort = new AbortController();
        const entry = { abort, value: this.#open(page, abort.signal) };
        this.#entries.set(page, entry);
        entry.value.catch(() => {
            // Forgotten, so that the next visit tries again.
            if (this.#entries.get(page) === entry) {
                this.#entries.delete(page);
            }
        });
        return entry.value;
    }
    keepOnly(pages) {
        for (const [page, entry] of this.#entries) {
            if (!pages.includes(page)) {
                this.#entries.delete(page);
                entry.abort.abort();
                entry.value.then((value) => value.release(), () => { });
            }
        }
    }
}
