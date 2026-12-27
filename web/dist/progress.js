export class ProgressSaver {
    #saved;
    #page;
    #timer;
    #send;
    #delay;
    constructor(saved, send, delay = 3000) {
        this.#saved = saved;
        this.#page = saved;
        this.#send = send;
        this.#delay = delay;
    }
    turnedTo(page) {
        this.#page = page;
        clearTimeout(this.#timer);
        this.#timer = setTimeout(() => void this.flush(), this.#delay);
    }
    async flush() {
        clearTimeout(this.#timer);
        const page = this.#page;
        const before = this.#saved;
        if (page === before) {
            return;
        }
        // Not after the reply: leaving a page flushes twice in a row
        // (visibilitychange, then pagehide).
        this.#saved = page;
        try {
            await this.#send(page);
        }
        catch {
            if (this.#saved === page) {
                this.#saved = before;
            }
        }
    }
}
