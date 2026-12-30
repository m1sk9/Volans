const KEPT = 300;
/** Failures in a row after which the server or the sign-in is taken for gone. */
const PATIENCE = 3;

type Storage = Pick<globalThis.Storage, "getItem" | "setItem">;

/** One version of a PDF, as the server names it: the ID of the book, a slash and the version. */
export type Version = string;

export function versionsIn(text: string | null | undefined): Version[] {
  return text?.split(" ").filter(Boolean) ?? [];
}

/** Remembers versions of PDFs in the storage of the browser. `open` may throw. */
export class VersionList {
  readonly #key: string;
  readonly #open: () => Storage;
  /** Storage can be blocked by the browser; the list then lasts for this page. */
  readonly #here = new Set<Version>();

  constructor(key: string, open: () => Storage) {
    this.#key = key;
    this.#open = open;
  }

  has(version: Version): boolean {
    return this.#here.has(version) || this.#read().includes(version);
  }

  add(version: Version): void {
    this.#here.add(version);
    this.#write([...this.#read().filter((other) => other !== version), version].slice(-KEPT));
  }

  remove(version: Version): void {
    this.#here.delete(version);
    this.#write(this.#read().filter((other) => other !== version));
  }

  all(): Version[] {
    return this.#read();
  }

  #read(): Version[] {
    try {
      const stored: unknown = JSON.parse(this.#open().getItem(this.#key) ?? "[]");
      return Array.isArray(stored) ? stored.filter((item) => typeof item === "string") : [];
    } catch {
      return [];
    }
  }

  #write(versions: Version[]): void {
    try {
      this.#open().setItem(this.#key, JSON.stringify(versions));
    } catch {}
  }
}

/** Decides which PDFs are worth drawing. */
export class Undrawn {
  /** Could not be drawn by this browser. */
  readonly #failed: VersionList;
  /** The page went away while drawing these, perhaps because the memory ran out. */
  readonly #fatal: VersionList;
  readonly #drawing: VersionList;
  /** Not again on this page. */
  readonly #done = new Set<Version>();
  readonly #away = new Set<Version>();
  #inRow = 0;

  constructor(lasting: () => Storage, tab: () => Storage) {
    this.#failed = new VersionList("volans.undrawable", lasting);
    // Only in the tab: closing the browser looks the same, and says nothing
    // about the PDF.
    this.#fatal = new VersionList("volans.fatal", tab);
    this.#drawing = new VersionList("volans.drawing", tab);
    for (const version of this.#drawing.all()) {
      this.#fatal.add(version);
      this.#drawing.remove(version);
    }
  }

  /** The first of the PDFs of a card that can be tried. */
  choose(versions: Version[]): Version | undefined {
    if (this.#inRow >= PATIENCE) {
      return undefined;
    }
    return versions.find(
      (version) =>
        !this.#done.has(version) &&
        !this.#away.has(version) &&
        !this.#failed.has(version) &&
        !this.#fatal.has(version),
    );
  }

  start(version: Version): void {
    this.#drawing.add(version);
  }

  /** It was given up, or came to one of the ends below. */
  stop(version: Version): void {
    this.#drawing.remove(version);
  }

  /** The server has a cover now, or knows that there cannot be one. */
  settle(version: Version): void {
    this.#done.add(version);
    this.#inRow = 0;
  }

  fail(version: Version): void {
    this.#failed.add(version);
    this.#inRow = 0;
  }

  /** The server could not be reached, which says nothing about the PDF. */
  miss(version: Version): void {
    this.#away.add(version);
    this.#inRow += 1;
  }

  /** Somebody came back to the page, so the server may be there again. */
  retry(): void {
    this.#away.clear();
    this.#inRow = 0;
  }
}
