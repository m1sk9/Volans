import { comeBack, placeOf, placeOfList } from "./comeback.ts";
import { type Place, PlaceMemory, wasLeft } from "./place.ts";
import { type Search, SearchMemory } from "./remember.ts";
import { SearchTrail } from "./trail.ts";

const DELAY = 200;

function element<T extends HTMLElement>(id: string, type: new () => T): T {
  const found = document.getElementById(id);
  if (!(found instanceof type)) {
    throw new Error(`missing element: ${id}`);
  }
  return found;
}

const form = element("search", HTMLFormElement);
const input = element("q", HTMLInputElement);
const results = element("results", HTMLElement);
const library = element("library", HTMLElement);
const found = element("found", HTMLElement);

let timer: ReturnType<typeof setTimeout> | undefined;
/** `null` after a failure, so that the same words can be tried again. */
let asked: string | null = "";

const trail = new SearchTrail(new SearchMemory(() => sessionStorage), history, location.pathname);
const places = new PlaceMemory(() => sessionStorage);
let settled = false;
let rescanning = false;
/** Where the list was before the search box took the focus, which scrolls to it. */
let before: Place | null = null;

function returnTo({ scroll, chosen, followed, place }: Search): void {
  if (place) {
    comeBack(results, place);
    return;
  }
  // By the book even for the link to its author, which other cards have too.
  const item = [...results.querySelectorAll("li")].find((item) => bookOf(item) === chosen);
  const link = item?.querySelector<HTMLElement>(followed ? ".by" : ".open");
  link?.focus({ preventScroll: true });
  scrollTo(0, scroll);
}

function bookOf(item: Element | null): string | null {
  return item?.querySelector(".open")?.getAttribute("href") ?? null;
}

function display(content: Node[] | null, announcement = ""): void {
  results.replaceChildren(...(content ?? []));
  results.hidden = content === null;
  library.hidden = content !== null;
  found.textContent = announcement;
}

function fail(reason: string): void {
  const notice = document.createElement("p");
  notice.className = "notice";
  notice.textContent = reason;
  display([notice], reason);
}

/** What the page shows without a search. */
function showLibrary(): void {
  clearTimeout(timer);
  settled = false;
  asked = "";
  input.value = "";
  history.scrollRestoration = "auto";
  display(null);
}

function noteList(): void {
  if (!library.hidden) {
    before = placeOfList(library);
  }
}

function leaveSearch(): void {
  const place = trail.current ? trail.current.before : before;
  const isOnList = trail.end();
  showLibrary();
  if (isOnList) {
    history.back();
  }
  if (place) {
    comeBack(library, place);
  }
  before = place;
}

/** From here on the browser can scroll by itself again. */
function handOver(): void {
  if (!trail.current && !wasLeft(history.state)) {
    history.scrollRestoration = "auto";
  }
}

/** The list stays in the history below its first search. */
function leaveList(): void {
  const state = before && places.leave(before);
  if (state) {
    history.replaceState(state, "");
    history.scrollRestoration = "manual";
  }
}

function show(search: Search): void {
  if (!trail.current) {
    leaveList();
  }
  trail.show(search);
  settled = false;
  // The browser would scroll before the results are there.
  history.scrollRestoration = "manual";
}

/** Tells the reader which search to return to. */
function addSearch(id: string): void {
  for (const link of results.querySelectorAll<HTMLAnchorElement>(".open")) {
    const { pathname, hash } = link;
    link.setAttribute("href", `${pathname}?search=${id}${hash}`);
  }
}

/** `back` is a search made before, to show as it was left. */
async function ask(back?: Search): Promise<void> {
  clearTimeout(timer);
  const query = input.value.trim();
  if (query === asked) {
    return;
  }
  asked = query;
  if (!query) {
    leaveSearch();
    return;
  }
  const { search, signal } = trail.ask(query, back, before);
  try {
    // In the body, because a URL ends up in histories and logs.
    const response = await fetch("/search", {
      method: "POST",
      body: new URLSearchParams({ q: query }),
      signal,
      // Cloudflare Access sends whoever is no longer signed in to another site.
      redirect: "manual",
    });
    if (signal.aborted) {
      return;
    }
    if (response.type === "opaqueredirect" || response.status === 403) {
      asked = null;
      show(search);
      // Signing in leads back here as if the page was opened anew.
      trail.comeBack();
      fail("Search failed. Your sign-in may have expired. Reload the page to sign in again.");
      return;
    }
    if (!response.ok) {
      throw new Error(`HTTP ${response.status}`);
    }
    const page = new DOMParser().parseFromString(await response.text(), "text/html");
    if (signal.aborted) {
      return;
    }
    const headings = [...page.querySelectorAll("h2, .notice")];
    show(search);
    display([...page.body.childNodes], headings.map((heading) => heading.textContent).join(" "));
    addSearch(search.id);
    settled = true;
    if (back) {
      returnTo(back);
    } else {
      scrollTo(0, 0);
    }
  } catch {
    if (!signal.aborted) {
      asked = null;
      show(search);
      fail("Failed to search. Check that the server is running.");
    }
  }
}

input.addEventListener("input", (event) => {
  // Half-typed kana would search for something nobody asked for.
  if (event instanceof InputEvent && event.isComposing) {
    return;
  }
  clearTimeout(timer);
  timer = setTimeout(() => void ask(), DELAY);
});
input.addEventListener("compositionend", () => {
  clearTimeout(timer);
  timer = setTimeout(() => void ask(), DELAY);
});
form.addEventListener("submit", (event) => {
  event.preventDefault();
  void ask();
});
document.addEventListener("keydown", (event) => {
  if (event.isComposing || event.metaKey || event.ctrlKey || event.altKey) {
    return;
  }
  if (event.key === "/" && event.target !== input) {
    event.preventDefault();
    noteList();
    const place = before;
    input.focus();
    before = place;
  } else if (event.key === "Escape" && !event.repeat && (input.value || event.target === input)) {
    leaveSearch();
    // Out of sight it would still take the keys that scroll.
    if (input.getBoundingClientRect().bottom < 0) {
      input.blur();
    }
  }
});
input.addEventListener("focus", noteList);
input.addEventListener("pointerdown", noteList);
input.addEventListener("keydown", () => {
  // Typing scrolls back to the box, from wherever the list is by now.
  if (input.getBoundingClientRect().bottom < 0) {
    noteList();
  }
});

results.addEventListener("click", (event) => {
  const link = event.target instanceof Element ? event.target.closest("a") : null;
  if (!link) {
    return;
  }
  const book = bookOf(link.closest("li"));
  const author = link.classList.contains("by") ? link.pathname : null;
  const elsewhere = event.metaKey || event.ctrlKey || event.shiftKey;
  if (!elsewhere) {
    clearTimeout(timer);
    settled = false;
  }
  if (trail.open(book, author, scrollY, elsewhere, placeOf(results, link))) {
    event.preventDefault();
    showLibrary();
    scrollTo(0, 0);
  }
});
library.addEventListener("click", (event) => {
  const link = event.target instanceof Element ? event.target.closest("a") : null;
  if (!link || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
    return;
  }
  const place = placeOf(library, link);
  const state = place && places.leave(place);
  if (state) {
    // An answer still on its way would take the place of the list.
    clearTimeout(timer);
    trail.stop();
    history.replaceState(state, "");
    // The browser knows only how far it had scrolled, not to which book.
    history.scrollRestoration = "manual";
  }
});
window.addEventListener("popstate", () => {
  if (trail.isElsewhere()) {
    // The browser has already scrolled for the other one.
    settled = false;
    location.reload();
  } else if (!trail.current) {
    trail.returned();
    handOver();
  }
});
// Not `pagehide`, which does not tell going back from opening another address.
window.navigation?.addEventListener("navigate", (event) => {
  trail.leave(event);
  places.goBack(event, location.pathname);
});
document.addEventListener("submit", (event) => {
  // The page comes back after a rescan, which is no reason to lose the search.
  if (event.target !== form) {
    rescanning = true;
  }
});
window.addEventListener("pagehide", () => {
  // Before the results are there, the place to return to is still ahead.
  if (settled) {
    trail.scrolled(scrollY);
  }
  if (rescanning) {
    trail.comeBack();
  }
});
window.addEventListener("pageshow", (event) => {
  // Kept by the browser as it was: the library may have changed since.
  if (event.persisted && (trail.current || wasLeft(history.state))) {
    location.reload();
  }
});

const [navigation] = performance.getEntriesByType("navigation");
const type = navigation instanceof PerformanceNavigationTiming ? navigation.type : "navigate";
// First, because the trail writes its own state.
const place = places.arrive(location.pathname, type, history.state);
const left = trail.arrive(type);
if (left) {
  library.hidden = true;
  history.scrollRestoration = "manual";
  input.value = left.query;
  void ask(left);
} else {
  if (place) {
    comeBack(library, place);
  }
  // Until then the browser would still scroll to where it was itself.
  if (document.readyState === "complete") {
    handOver();
  } else {
    window.addEventListener("load", () => setTimeout(handOver), { once: true });
  }
}
