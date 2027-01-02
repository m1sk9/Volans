import { ListBefore } from "./before.ts";
import { comeBack, isOwnScroll, placeOf, placeOfList } from "./comeback.ts";
import { Changes } from "./hiding.ts";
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
const include = document.getElementById("include");
/** Not on the hidden side, where a search finds nothing else. */
const withHidden = include?.querySelector("input") ?? null;

let timer: ReturnType<typeof setTimeout> | undefined;
/** `null` after a failure, so that the same words can be tried again. */
let asked: { query: string; hidden: boolean } | null = { query: "", hidden: false };

const trail = new SearchTrail(new SearchMemory(() => sessionStorage), history, location.pathname);
const places = new PlaceMemory(() => sessionStorage);
const changes = new Changes(() => localStorage);
let settled = false;
let rescanning = false;
let leaving = false;
const before = new ListBefore();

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
  if (include) {
    include.hidden = content === null;
  }
  found.textContent = announcement;
}

function fail(reason: string): void {
  const notice = document.createElement("p");
  notice.className = "notice";
  notice.textContent = reason;
  display([notice], reason);
}

function setWithHidden(checked: boolean): void {
  if (withHidden) {
    withHidden.checked = checked;
  }
}

/** What the page shows without a search. */
function showLibrary(): void {
  clearTimeout(timer);
  settled = false;
  asked = { query: "", hidden: false };
  input.value = "";
  setWithHidden(false);
  history.scrollRestoration = "auto";
  display(null);
}

function look(): Place | null {
  return library.hidden ? null : placeOfList(library);
}

function isBoxInSight(): boolean {
  return input.getBoundingClientRect().bottom > 0;
}

function leaveSearch(): void {
  const place = trail.current ? trail.current.before : before.place;
  const isOnList = trail.end();
  showLibrary();
  if (isOnList) {
    history.back();
  }
  if (place) {
    comeBack(library, place);
  }
  before.ended(place);
}

/**
 * Somebody scrolled, so the place is no longer the one to return to. Not
 * earlier: browsers restore their own position some time after the page has
 * loaded, and WebKit right after `popstate`, unless they are told not to.
 */
function handOver(): void {
  if (!leaving && history.scrollRestoration === "manual") {
    history.replaceState({}, "");
    history.scrollRestoration = "auto";
  }
}

/** The list stays in the history below its first search. */
function leaveList(): void {
  const state = before.place && places.leave(before.place);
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
  const hidden = withHidden?.checked ?? false;
  if (query === asked?.query && hidden === asked.hidden) {
    return;
  }
  asked = { query, hidden };
  if (!query) {
    leaveSearch();
    return;
  }
  const { search, signal } = trail.ask(query, back, before.place, hidden);
  try {
    // In the body, because a URL ends up in histories and logs.
    const response = await fetch(form.action, {
      method: "POST",
      body: new URLSearchParams({ q: query, ...(hidden && { hidden: "1" }) }),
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
  // Not with the delay: what is typed next may come before, as a new search.
  if (!input.value.trim()) {
    setWithHidden(false);
  }
  timer = setTimeout(() => void ask(), DELAY);
});
withHidden?.addEventListener("change", () => {
  // A slow answer must not keep the hidden books on the screen.
  if (!withHidden.checked) {
    results.hidden = true;
  }
  void ask();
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
  // The keys belong to the question on top of the list.
  if (document.querySelector("dialog[open]")) {
    return;
  }
  // Safari ends a composition before the key that ended it, which then has only
  // this code to tell it from others.
  const isComposing = event.isComposing || event.keyCode === 229;
  if (isComposing || event.metaKey || event.ctrlKey || event.altKey) {
    return;
  }
  if (event.key === "/" && event.target !== input) {
    event.preventDefault();
    before.enter(look, isBoxInSight());
    input.focus();
  } else if (event.key === "Escape" && !event.repeat && (input.value || event.target === input)) {
    leaveSearch();
    // Out of sight it would still take the keys that scroll.
    if (!isBoxInSight()) {
      input.blur();
    }
  }
});
input.addEventListener("focus", () => before.enter(look, isBoxInSight()));
input.addEventListener("blur", () => {
  // Still the active element when it is the window that loses the focus.
  if (document.activeElement !== input) {
    before.exit();
  }
});
input.addEventListener("beforeinput", () => before.type(look, isBoxInSight()));
document.addEventListener("scroll", () => {
  if (!library.hidden && !isOwnScroll()) {
    before.scrolled(isBoxInSight());
    handOver();
  }
});

results.addEventListener("click", (event) => {
  const link = event.target instanceof Element ? event.target.closest("a") : null;
  if (!link) {
    return;
  }
  const book = bookOf(link.closest("li"));
  const author = link.classList.contains("by") ? link.pathname : null;
  const elsewhere = event.metaKey || event.ctrlKey || event.shiftKey || event.altKey;
  if (!elsewhere) {
    clearTimeout(timer);
    settled = false;
  }
  if (trail.open(book, author, scrollY, elsewhere, placeOf(results, link))) {
    event.preventDefault();
    showLibrary();
    scrollTo(0, 0);
    before.ended(null);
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
    leaving = true;
    history.replaceState(state, "");
    // The browser knows only how far it had scrolled, not to which book.
    history.scrollRestoration = "manual";
  }
});
window.addEventListener("popstate", () => {
  if (trail.isElsewhere()) {
    // The browser has already scrolled for the other one.
    settled = false;
    // An answer still on its way would be shown on the entry of the list.
    clearTimeout(timer);
    trail.stop();
    reload();
  } else if (!trail.current) {
    trail.returned();
    // The browser does not scroll to an entry whose place is kept here.
    const kept = places.arrive(location.pathname, "back_forward", history.state);
    if (kept) {
      comeBack(library, kept);
    }
  }
});
// Not `pagehide`, which does not tell going back from opening another address.
window.navigation?.addEventListener("navigate", (event) => {
  trail.leave(event);
  places.go(event, location.pathname);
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
function reload(): void {
  trail.reload();
  location.reload();
}

/** Loads the page again after books were hidden or shown. */
async function renew(): Promise<void> {
  const { up } = library.dataset;
  if (up) {
    // The page of an author is gone with its last book.
    const request = fetch(location.pathname, { method: "HEAD", redirect: "manual" });
    if ((await request.catch(() => null))?.status === 404) {
      location.replace(up);
      return;
    }
  }
  reload();
}

document.addEventListener("volans:renew", () => {
  const place = look();
  const state = place && places.leave(place);
  if (state) {
    history.replaceState(state, "");
    history.scrollRestoration = "manual";
  }
  leaving = true;
  void renew();
});
window.addEventListener("pageshow", (event) => {
  if (event.persisted && changes.isStale()) {
    // Not even until the new page is there: what was hidden since is on it.
    document.documentElement.classList.add("stale");
    void renew();
    return;
  }
  // Kept by the browser as it was: the library may have changed since.
  if (event.persisted && (trail.current || wasLeft(history.state))) {
    reload();
  } else if (event.persisted) {
    // Nobody else would take these, and a later list must not go there.
    places.arrive(location.pathname, "navigate", null);
    trail.returned();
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
  setWithHidden(left.hidden);
  void ask(left);
} else if (place) {
  history.replaceState({ place: place.id }, "");
  history.scrollRestoration = "manual";
  comeBack(library, place);
}
