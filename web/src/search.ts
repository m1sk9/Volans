import { type Search, SearchMemory } from "./remember.ts";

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
let asking = new AbortController();
/** `null` after a failure, so that the same words can be tried again. */
let asked: string | null = "";

const memory = new SearchMemory(() => sessionStorage);
let current: Search | null = null;
let settled = false;

function remember(search: Search | null): void {
  current = search;
  settled = false;
  if (search) {
    memory.save(search);
  } else {
    memory.forget();
  }
  // Tells this page from earlier ones without a search. Never the words: the
  // browser may write this to its history.
  history.replaceState(search && { searched: true }, "");
  // The browser would scroll before the results are there.
  history.scrollRestoration = search ? "manual" : "auto";
}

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

/**
 * Leaves the results for the page they are on. The browser would replace the
 * page by itself then, and the results could not be reached by going back.
 */
function showLibrary(left: Search): void {
  memory.save({ ...left, scroll: scrollY });
  current = null;
  asked = "";
  input.value = "";
  history.pushState(null, "");
  history.scrollRestoration = "auto";
  display(null);
  scrollTo(0, 0);
}

/** `back` is a search made before, to show as it was left. */
async function search(back?: Search): Promise<void> {
  clearTimeout(timer);
  const query = input.value.trim();
  if (query === asked) {
    return;
  }
  asked = query;
  asking.abort();
  if (!query) {
    remember(null);
    display(null);
    return;
  }
  remember(
    back ?? { path: location.pathname, query, scroll: 0, chosen: null, followed: null, returning: false },
  );
  asking = new AbortController();
  const { signal } = asking;
  try {
    // In the body, because a URL ends up in histories and logs.
    const response = await fetch("/search", {
      method: "POST",
      body: new URLSearchParams({ q: query }),
      signal,
      // Cloudflare Access sends whoever is no longer signed in to another site.
      redirect: "manual",
    });
    if (response.type === "opaqueredirect" || response.status === 403) {
      asked = null;
      if (current) {
        // Signing in leads back here as if the page was opened anew.
        current.returning = true;
        memory.save(current);
      }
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
    display([...page.body.childNodes], headings.map((heading) => heading.textContent).join(" "));
    settled = true;
    if (back) {
      returnTo(back);
    } else {
      scrollTo(0, 0);
    }
  } catch {
    if (!signal.aborted) {
      asked = null;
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
  timer = setTimeout(() => void search(), DELAY);
});
input.addEventListener("compositionend", () => {
  clearTimeout(timer);
  timer = setTimeout(() => void search(), DELAY);
});
form.addEventListener("submit", (event) => {
  event.preventDefault();
  void search();
});
document.addEventListener("keydown", (event) => {
  if (event.isComposing || event.metaKey || event.ctrlKey || event.altKey) {
    return;
  }
  if (event.key === "/" && event.target !== input) {
    event.preventDefault();
    input.focus();
  } else if (event.key === "Escape" && input.value) {
    input.value = "";
    void search();
  }
});

results.addEventListener("click", (event) => {
  const link = event.target instanceof Element ? event.target.closest("a") : null;
  if (link && current) {
    current.chosen = bookOf(link.closest("li"));
    current.followed = link.classList.contains("by") ? link.getAttribute("href") : null;
    memory.save(current);
    const elsewhere = event.metaKey || event.ctrlKey || event.shiftKey;
    if (current.followed === location.pathname && !elsewhere) {
      event.preventDefault();
      showLibrary(current);
    }
  }
});
window.addEventListener("popstate", () => {
  // Between the results and the author shown by `showLibrary`.
  if ((history.state?.searched === true) !== (current !== null)) {
    // The browser has already scrolled for the other one.
    settled = false;
    location.reload();
  }
});
document.addEventListener("submit", (event) => {
  // The page comes back after a rescan, which is no reason to lose the search.
  if (event.target !== form && current) {
    current.returning = true;
  }
});
window.addEventListener("pagehide", () => {
  if (current) {
    // Before the results are there, the place to return to is still ahead.
    memory.save(settled ? { ...current, scroll: scrollY } : current);
  }
});
window.addEventListener("pageshow", (event) => {
  // Kept by the browser as it was: the library may have changed since.
  if (event.persisted && current) {
    location.reload();
  }
});

const [navigation] = performance.getEntriesByType("navigation");
const left = memory.resume({
  path: location.pathname,
  navigation: navigation instanceof PerformanceNavigationTiming ? navigation.type : "",
  searched: history.state?.searched === true,
});
if (left) {
  library.hidden = true;
  input.value = left.query;
  void search(left);
}
