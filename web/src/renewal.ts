export interface Renewable {
  /** Bytes taken in so far. */
  loaded: () => number;
  destroy: () => void;
}

interface Copy<T> {
  value: T;
  users: number;
  limit: number;
}

/**
 * Replaces something that only ever grows by a fresh copy of itself. The old
 * one serves until the new one is ready, and lives until its last user is gone.
 */
export class Renewer<T extends Renewable> {
  readonly #open: () => Promise<T>;
  readonly #budget: number;
  #current: Copy<T>;
  #opening = false;

  constructor(first: T, open: () => Promise<T>, budget: number) {
    this.#open = open;
    this.#budget = budget;
    this.#current = this.#copy(first);
  }

  acquire(): { value: T; release: () => void } {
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

  #copy(value: T): Copy<T> {
    return { value, users: 0, limit: value.loaded() + this.#budget };
  }

  async #renew(): Promise<void> {
    const old = this.#current;
    if (this.#opening || old.value.loaded() < old.limit) {
      return;
    }
    this.#opening = true;
    try {
      this.#current = this.#copy(await this.#open());
      this.#discard(old);
    } catch {
      // The old one still works. Not at once again: the server may be away.
      old.limit = old.value.loaded() + this.#budget;
    } finally {
      this.#opening = false;
    }
  }

  #discard(copy: Copy<T>): void {
    if (copy !== this.#current && copy.users === 0) {
      copy.value.destroy();
    }
  }
}
