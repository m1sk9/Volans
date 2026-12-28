import { type Place, type View, isSameView, startFor } from "./place.ts";

/** More than rounding can make of a position. */
const MOVED = 2;

let held = new AbortController();

function currentView(): View {
  return {
    width: innerWidth,
    height: innerHeight,
    covers: !document.documentElement.classList.contains("no-thumbs"),
  };
}

function cardLink(card: Element): HTMLAnchorElement | null {
  return card.querySelector<HTMLAnchorElement>(".open");
}

function targetOf(card: Element): string {
  const link = cardLink(card);
  return link ? link.pathname + link.hash : "";
}

function sectionOf(card: Element): string {
  return card.closest("section")?.getAttribute("aria-labelledby") ?? "";
}

function shelfOf(list: HTMLElement): HTMLElement | null {
  return list.querySelector<HTMLElement>(".resume ul");
}

/** Where a card is in the window, and in its row. */
function position(card: Element): { top: number; left: number } {
  const { top, left } = card.getBoundingClientRect();
  return { top, left: left - (card.parentElement?.getBoundingClientRect().left ?? 0) };
}

function placeAt(list: HTMLElement, card: Element | null, opened: string): Place {
  return {
    ...currentView(),
    path: location.pathname,
    opened,
    card: card ? targetOf(card) : "",
    section: card ? sectionOf(card) : "",
    ...(card ? position(card) : { top: 0, left: 0 }),
    scroll: scrollY,
    shelf: shelfOf(list)?.scrollLeft ?? 0,
  };
}

/** Where the list is while `link` is being opened, if that leads to a book or an author. */
export function placeOf(list: HTMLElement, link: HTMLAnchorElement): Place | null {
  const card = link.closest("li");
  return card && cardLink(card) ? placeAt(list, card, link.pathname) : null;
}

/** Where the list is when nothing is opened from it. */
export function placeOfList(list: HTMLElement): Place {
  // Not a card under "Continue reading", where reading changes the order.
  const cards = scrollY > 0 ? [...list.querySelectorAll("section:not(.resume) li")] : [];
  const card = cards.find((card) => card.getBoundingClientRect().bottom > 0);
  const isInSight = card && card.getBoundingClientRect().top < innerHeight;
  return placeAt(list, isInSight ? card : null, "");
}

/** Shows a list as it was left, and keeps it there until somebody scrolls. */
export function comeBack(list: HTMLElement, place: Place): void {
  held.abort();
  const shelf = shelfOf(list);
  if (shelf) {
    shelf.scrollLeft = place.shelf;
  }
  const card = [...list.querySelectorAll("li")].find(
    (card) => targetOf(card) === place.card && sectionOf(card) === place.section,
  );
  const row = card?.parentElement;
  if (!card || !row) {
    scrollTo(0, place.scroll);
    return;
  }

  held = new AbortController();
  const { signal } = held;
  let reached = position(card);
  const align = (): void => {
    if (signal.aborted) {
      return;
    }
    if (list.hidden || !card.isConnected) {
      held.abort();
      return;
    }
    const sameView = isSameView(place, currentView());
    const { width, height } = card.getBoundingClientRect();
    const { top, left } = position(card);
    if (row === shelf) {
      row.scrollLeft += left - startFor(place.left, width, row.clientWidth, sameView);
    }
    scrollTo(0, scrollY + top - startFor(place.top, height, innerHeight, sameView));
    reached = position(card);
  };

  align();
  const link = cardLink(card);
  if (place.opened) {
    const opened = link?.pathname === place.opened ? link : card.querySelector<HTMLElement>(".by");
    opened?.focus({ preventScroll: true });
  }

  const observer = new ResizeObserver(align);
  observer.observe(list);
  signal.addEventListener("abort", () => observer.disconnect());
  // A cover that fails becomes a card of another width, and can move the rows.
  // Not at once: somebody may have scrolled just before, which is told only with
  // the next frame.
  list.addEventListener("error", () => requestAnimationFrame(align), { capture: true, signal });
  // Before the scrolling that a change of the window causes by itself.
  window.addEventListener("resize", align, { signal });
  document.addEventListener(
    "scroll",
    () => {
      const { top, left } = position(card);
      if (Math.abs(top - reached.top) > MOVED || Math.abs(left - reached.left) > MOVED) {
        held.abort();
      }
    },
    { capture: true, signal },
  );
}
