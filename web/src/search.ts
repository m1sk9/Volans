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
let settled = false;
let rescanning = false;

function returnTo({ scroll, chosen, followed }: Search): void {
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

function show(search: Search): void {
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
    trail.end();
    showLibrary();
    return;
  }
  const { search, signal } = trail.ask(query, back);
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
    input.focus();
  } else if (event.key === "Escape" && !event.repeat && input.value) {
    input.value = "";
    void ask();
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
  }
  if (trail.open(book, author, scrollY, elsewhere)) {
    event.preventDefault();
    showLibrary();
    scrollTo(0, 0);
  }
});
window.addEventListener("popstate", () => {
  if (trail.isElsewhere()) {
    // The browser has already scrolled for the other one.
    settled = false;
    location.reload();
  }
});
// Not `pagehide`, which does not tell going back from opening another address.
window.navigation?.addEventListener("navigate", (event) => trail.leave(event));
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
  if (event.persisted && trail.current) {
    location.reload();
  }
});

const [navigation] = performance.getEntriesByType("navigation");
const left = trail.arrive(
  navigation instanceof PerformanceNavigationTiming ? navigation.type : "navigate",
);
if (left) {
  library.hidden = true;
  history.scrollRestoration = "manual";
  input.value = left.query;
  void ask(left);
}
