import type { Place } from "./place.ts";

/**
 * Remembers where the list was before a search. The browser scrolls to the
 * search box when it takes the focus or a letter, so by the time there is
 * something to search for, the list is no longer where somebody left it.
 */
export class ListBefore {
  #place: Place | null = null;
  #isInside = false;
  /** Whether the box is in sight only because the browser scrolled to it. */
  #isBrought = false;

  /** Nothing if somebody has scrolled the list since. */
  get place(): Place | null {
    return this.#place;
  }

  /**
   * The search box takes the focus. `look` finds where the list is, or nothing
   * while a search covers it. The focus comes again when the window does.
   */
  enter(look: () => Place | null, isBoxInSight: boolean): void {
    if (!this.#isInside) {
      this.#isInside = true;
      this.type(look, isBoxInSight);
    }
  }

  /** The focus moved on within the page. */
  exit(): void {
    this.#isInside = false;
  }

  /** The text in the box is about to change. */
  type(look: () => Place | null, isBoxInSight: boolean): void {
    this.#place ??= look();
    this.#isBrought ||= !isBoxInSight;
  }

  /** The list was scrolled, but not to bring it back. */
  scrolled(isBoxInSight: boolean): void {
    if (!this.#isBrought || !isBoxInSight) {
      this.#place = null;
      this.#isBrought = false;
    }
  }

  /** The list is shown again, at a place or at its top. */
  ended(place: Place | null): void {
    this.#place = place;
    this.#isBrought = false;
  }
}
