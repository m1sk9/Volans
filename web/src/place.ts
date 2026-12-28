const KEY = "volans.places";
const KEPT = 50;
const MARGIN = 16;
/** More than the toolbars that phones show and hide while scrolling. */
const TOOLBARS = 120;

/** What decides how a list is laid out. */
export interface View {
  width: number;
  height: number;
  covers: boolean;
}

/** Where a list was when somebody left it. No names, only IDs. */
export interface Place extends View {
  /** The page of the list. */
  path: string;
  /** The page that was opened, or nothing when a search took the place of the list. */
  opened: string;
  /** Where the card leads, with the page of a file that was found. */
  card: string;
  /** The ID of the heading above the card, because a book can be in two sections. */
  section: string;
  /** Where the card was in the window, and in its row under "Continue reading". */
  top: number;
  left: number;
  /** How far the page and the row were scrolled. */
  scroll: number;
  shelf: number;
}

export interface Kept extends Place {
  /** Random. It stands for the place in the history. */
  id: string;
}

interface Stored {
  /** The one used last is at the end. */
  places: Kept[];
  /** The place that the next list to load returns to. */
  next: string | null;
  /** The place that the next book to load was opened from. */
  from: string | null;
}

interface Navigation {
  navigationType: string;
  destination: { url: string };
}

type Storage = Pick<globalThis.Storage, "getItem" | "setItem">;

const TEXTS = ["path", "opened", "card", "section"] as const;
const NUMBERS = ["top", "left", "scroll", "shelf", "width", "height"] as const;

export function newId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(8));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export function isPlace(value: unknown): value is Place {
  const place = value as Place | null;
  return (
    typeof place === "object" &&
    place !== null &&
    TEXTS.every((key) => typeof place[key] === "string") &&
    NUMBERS.every((key) => Number.isFinite(place[key])) &&
    typeof place.covers === "boolean"
  );
}

function isKept(value: unknown): value is Kept {
  return isPlace(value) && typeof (value as Partial<Kept>).id === "string";
}

function placeId(state: unknown): string | null {
  const id: unknown = (state as { place?: unknown } | null)?.place;
  return typeof id === "string" ? id : null;
}

/** Whether somebody left the list that has this state in the history. */
export function wasLeft(state: unknown): boolean {
  return placeId(state) !== null;
}

/** Keeps the places of this tab. `open` may throw, as in `SearchMemory`. */
export class PlaceMemory {
  readonly #open: () => Storage;

  constructor(open: () => Storage) {
    this.#open = open;
  }

  /** Returns the state for the entry of the list, or `null` if nothing can be kept. */
  leave(place: Place): { place: string } | null {
    const id = newId();
    const { places, next } = this.#read();
    const from = place.opened ? id : null;
    this.#write({ places: [...places, { ...place, id }].slice(-KEPT), next, from });
    return this.#read().places.some((place) => place.id === id) ? { place: id } : null;
  }

  /** Makes the next list to load return to a place. */
  returnTo(id: string): void {
    this.#write({ ...this.#read(), next: id });
  }

  /** The browser may go back or forward from the page at `here`. */
  go({ navigationType, destination }: Navigation, here: string): void {
    const there = new URL(destination.url).pathname;
    const last = (path: string, opened: string): string | null =>
      this.#read().places.findLast((place) => place.path === path && place.opened === opened)?.id ??
      null;
    // A sign-in on the way loses the state of the entry.
    if (navigationType === "traverse") {
      this.#write({ ...this.#read(), next: last(there, here), from: last(here, there) });
    }
  }

  /** Where the book at `path`, which has just loaded, was opened from. */
  open(path: string, type: string, state: unknown): Kept | null {
    const stored = this.#read();
    if (stored.from !== null) {
      this.#write({ ...stored, from: null });
    }
    // Not the last place of the same book: it may be open by its address now.
    const id = type === "navigate" || state === null ? stored.from : placeId(state);
    return stored.places.find((place) => place.id === id && place.opened === path) ?? null;
  }

  /** The book may load again, through a sign-in that loses the state of the entry. */
  reopen(id: string): void {
    this.#write({ ...this.#read(), from: id });
  }

  /**
   * The place to show on a list that has just loaded, by a navigation of this
   * type. As in `SearchTrail`, the state says nothing after following a link.
   */
  arrive(path: string, type: string, state: unknown): Kept | null {
    const { places, next, from } = this.#read();
    if (next !== null || from !== null) {
      this.#write({ places, next: null, from: null });
    }
    const id = type === "navigate" || state === null ? next : placeId(state);
    return places.find((place) => place.id === id && place.path === path) ?? null;
  }

  #read(): Stored {
    try {
      const stored = JSON.parse(this.#open().getItem(KEY) ?? "null") as Partial<Stored> | null;
      return {
        places: Array.isArray(stored?.places) ? stored.places.filter(isKept) : [],
        next: typeof stored?.next === "string" ? stored.next : null,
        from: typeof stored?.from === "string" ? stored.from : null,
      };
    } catch {
      return { places: [], next: null, from: null };
    }
  }

  #write(stored: Stored): void {
    try {
      this.#open().setItem(KEY, JSON.stringify(stored));
    } catch {}
  }
}

export function isSameView(one: View, other: View): boolean {
  return (
    one.width === other.width &&
    Math.abs(one.height - other.height) <= TOOLBARS &&
    one.covers === other.covers
  );
}

/**
 * Where a card starts in a room, along one axis: where it was, even if partly
 * out of sight, unless the layout is another one. Then all of it has to be seen.
 */
export function startFor(before: number, size: number, room: number, sameView: boolean): number {
  if (sameView && before < room && before + size > 0) {
    return before;
  }
  return Math.max(MARGIN, Math.min(before, room - size - MARGIN));
}
