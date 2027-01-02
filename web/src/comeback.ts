import { type Place, type View, isSameView, startFor } from "./place.ts";

/** More than rounding can make of a position. */
const MOVED = 2;

let held = new AbortController();
let own = 0;
let isRising = false;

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
  if (isRising) {
    return { ...placeAt(list, null, ""), scroll: 0 };
  }
  // Not a card under "Continue reading", where reading changes the order.
  const cards = scrollY > 0 ? [...list.querySelectorAll("section:not(.resume) li:not(.away)")] : [];
  const card = cards.find((card) => card.getBoundingClientRect().bottom > 0);
  const isInSight = card && card.getBoundingClientRect().top < innerHeight;
  return placeAt(list, isInSight ? card : null, "");
}

function scrollHere(top: number): void {
  // WebKit drops a turn of the wheel that comes together with a call, even one
  // that changes nothing.
  if (Math.abs(top - scrollY) >= 1) {
    scrollTo(0, top);
  }
  own = scrollY;
}

/** Whether the page is where it was brought back to, and not where somebody scrolled. */
export function isOwnScroll(): boolean {
  return Math.abs(scrollY - own) <= MOVED;
}

function letGo(): void {
  held.abort();
}

/** Scrolls to the top, which counts as the place of the list from now on, unless somebody stops it. */
export function rise(behavior: ScrollBehavior): void {
  letGo();
  held = new AbortController();
  const { signal } = held;
  isRising = true;
  signal.addEventListener("abort", () => {
    isRising = false;
  });
  let last = scrollY;
  document.addEventListener(
    "scroll",
    () => {
      // Not only `scrollend`, which older versions of Safari do not have.
      if (scrollY > last) {
        letGo();
      }
      last = scrollY;
    },
    { signal },
  );
  document.addEventListener("scrollend", letGo, { signal });
  scrollTo({ top: 0, behavior });
}

/** Shows a list as it was left, and keeps it there until somebody scrolls. */
export function comeBack(list: HTMLElement, place: Place): void {
  letGo();
  const shelf = shelfOf(list);
  if (shelf) {
    shelf.scrollLeft = place.shelf;
  }
  const card = [...list.querySelectorAll("li")].find(
    (card) => targetOf(card) === place.card && sectionOf(card) === place.section,
  );
  const row = card?.parentElement;
  if (!card || !row) {
    scrollHere(place.scroll);
    return;
  }

  held = new AbortController();
  const { signal } = held;
  let reached = position(card);
  let laidOut = list.offsetHeight;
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
    scrollHere(scrollY + top - startFor(place.top, height, innerHeight, sameView));
    reached = position(card);
    laidOut = list.offsetHeight;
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
  // So slow that each step could pass for rounding.
  for (const type of ["wheel", "touchmove"]) {
    window.addEventListener(type, () => held.abort(), { passive: true, signal });
  }
  document.addEventListener(
    "scroll",
    () => {
      // Browsers scroll by themselves too, to make up for what changed above.
      if (list.offsetHeight !== laidOut) {
        align();
        return;
      }
      const { top, left } = position(card);
      if (Math.abs(top - reached.top) > MOVED || Math.abs(left - reached.left) > MOVED) {
        held.abort();
      }
    },
    { capture: true, signal },
  );
}
