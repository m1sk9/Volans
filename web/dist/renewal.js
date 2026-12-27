/**
 * Replaces something that only ever grows by a fresh copy of itself. The old
 * one serves until the new one is ready, and lives until its last user is gone.
 */
export class Renewer {
    #open;
    #budget;
    #current;
    #opening = false;
    constructor(first, open, budget) {
        this.#open = open;
        this.#budget = budget;
        this.#current = this.#copy(first);
    }
    acquire() {
        void this.#renew();
        const copy = this.#current;
        copy.users += 1;
        let released = false;
        return {
            value: copy.value,
            release: () => {
                if (!released) {
                    released = true;
                    copy.users -= 1;
                    this.#discard(copy);
                }
            },
        };
    }
    #copy(value) {
        return { value, users: 0, limit: value.loaded() + this.#budget };
    }
    async #renew() {
        const old = this.#current;
        if (this.#opening || old.value.loaded() < old.limit) {
            return;
        }
        this.#opening = true;
        try {
            this.#current = this.#copy(await this.#open());
            this.#discard(old);
        }
        catch {
            // The old one still works. Not at once again: the server may be away.
            old.limit = old.value.loaded() + this.#budget;
        }
        finally {
            this.#opening = false;
        }
    }
    #discard(copy) {
        if (copy !== this.#current && copy.users === 0) {
            copy.value.destroy();
        }
    }
}
