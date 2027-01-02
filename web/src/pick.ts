import { type Changed, Changes, Line, authorOn, changedOf, labelOf, reportOf } from "./hiding.ts";

const FOCUS = "volans.picked";
const PATIENCE = 15_000;

const root = document.documentElement;
const mode = document.getElementById("mode");
const help = document.getElementById("help");
const told = document.getElementById("told");
const changes = new Changes(() => localStorage);
const results = document.getElementById("results");
const line = new Line();
/** The buttons that were pressed and not answered yet, with whether it was done. */
const pending = new Map<string, Promise<boolean>>();
/**
 * What the last press of a button changed, for the next one to take back. Not
 * the opposite request: showing an author again would show the books that were
 * hidden before it.
 */
const answers = new Map<string, Changed>();
/** The books that the button of their author turned with it. */
const turned = new Map<HTMLElement, HTMLElement[]>();
let isChanged = false;
/** A request got no answer, so the list may or may not be as the server has it. */
let isUnsure = false;
let isLeaving = false;

function setMode(on: boolean): void {
  root.classList.toggle("picking", on);
  if (mode) {
    mode.textContent = on ? "Done" : (mode.dataset["start"] ?? "");
  }
  if (help) {
    help.hidden = !on;
  }
  setLinks();
  tell("");
}

/**
 * The buttons are the only thing to press in this mode. Not a click that is
 * ignored: the keyboard and a screen reader would still find links that do
 * nothing.
 */
function setLinks(): void {
  const isPicking = root.classList.contains("picking");
  for (const part of document.querySelectorAll<HTMLElement>(":is(.work, .files) :is(.name, .sub)")) {
    part.inert = isPicking;
  }
}

function tell(text: string, isFailure = false): void {
  if (told) {
    told.textContent = text;
    told.classList.toggle("failure", isFailure);
  }
}

function buttonsFor(url: string): HTMLElement[] {
  const buttons = [...document.querySelectorAll<HTMLElement>(".put")];
  return buttons.filter((button) => button.dataset["put"] === url);
}

/** Returns whether the list will no longer have the card. */
function change(card: Element, isHidden: boolean): boolean {
  const tags = card.querySelectorAll<HTMLElement>(".tag");
  for (const tag of tags) {
    tag.hidden = !isHidden;
  }
  if (tags.length > 0) {
    const author = card.querySelector<HTMLAnchorElement>(".by");
    author?.setAttribute("href", authorOn(author.pathname, isHidden));
    return false;
  }
  return card.classList.toggle("away");
}

function setHidden(button: HTMLElement, isHidden: boolean): void {
  if (button.hasAttribute("data-hidden") === isHidden) {
    return;
  }
  button.toggleAttribute("data-hidden", isHidden);
  if (button.classList.contains("whole")) {
    setWhole(button, isHidden);
    return;
  }
  const card = button.closest(".work, .files li");
  const isAway = card ? change(card, isHidden) : false;
  button.setAttribute("aria-label", labelOf(isHidden, isAway, button.dataset["name"]));
  button.title = labelOf(isHidden, isAway);
}

/** The author of this page, with the books that change with it. */
function setWhole(button: HTMLElement, isHidden: boolean): void {
  const list = button.closest("section")?.querySelector("ul");
  const isAway = button.toggleAttribute("data-away");
  button.textContent = labelOf(isHidden, isAway, "this author");
  const books = [...(list?.querySelectorAll<HTMLElement>(".put") ?? [])];
  // Taken back, only those: one that was hidden before the author still is.
  const others = books.filter((book) => book.hasAttribute("data-hidden") !== isHidden);
  for (const book of turned.get(button) ?? others) {
    setHidden(book, isHidden);
  }
  if (turned.has(button)) {
    turned.delete(button);
  } else {
    turned.set(button, others);
  }
  if (list) {
    list.inert = isAway;
  }
}

interface Answer {
  /** 0 without an answer. */
  status: number;
  changed: Changed | null;
}

async function ask(url: string, hidden: boolean, back?: Changed): Promise<Answer> {
  try {
    const response = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ hidden, back }),
      // Somebody may leave the page right after the press.
      keepalive: true,
      // Cloudflare Access sends whoever is no longer signed in to another site.
      redirect: "manual",
      signal: AbortSignal.timeout(PATIENCE),
    });
    if (response.type === "opaqueredirect") {
      return { status: 302, changed: null };
    }
    const changed = response.ok ? changedOf(await response.json().catch(() => null)) : null;
    return { status: response.status, changed };
  } catch {
    return { status: 0, changed: null };
  }
}

/** Returns whether it was done. `hide` is what the button said when it was pressed. */
async function put(button: HTMLElement, url: string, hide: boolean): Promise<boolean> {
  // Another button did it in the meantime: the author, for one of its books.
  if (button.hasAttribute("data-hidden") === hide) {
    return true;
  }
  const back = answers.get(url);
  // Before the answer too, which may come when this page is gone.
  changes.mark();
  const { status, changed } = await ask(url, hide, back);
  changes.mark();
  const isDone = status === 200;
  if (isDone) {
    isChanged = true;
    answers.delete(url);
    if (!back && changed) {
      answers.set(url, changed);
    }
    for (const same of buttonsFor(url)) {
      setHidden(same, hide);
    }
  } else if (status === 0) {
    // Nobody knows whether it was done.
    isUnsure = true;
  }
  tell(reportOf(button.dataset["name"] ?? "", hide, status), !isDone);
  return isDone;
}

function press(button: HTMLElement, url: string): void {
  const hide = !button.hasAttribute("data-hidden");
  for (const same of buttonsFor(url)) {
    same.setAttribute("aria-busy", "true");
  }
  const done = line
    .add(() => put(button, url, hide))
    .catch(() => false)
    .finally(() => {
      pending.delete(url);
      for (const same of buttonsFor(url)) {
        same.removeAttribute("aria-busy");
      }
    });
  pending.set(url, done);
}

/** Whether the server answers at all, and with what. A page that is loaded again without one is lost. */
async function reach(): Promise<number | null> {
  try {
    const request = { method: "HEAD", redirect: "manual", signal: AbortSignal.timeout(PATIENCE) } as const;
    return (await fetch(location.pathname, request)).status;
  } catch {
    return null;
  }
}

document.addEventListener("click", (event) => {
  const button = event.target instanceof Element ? event.target.closest(".put") : null;
  const url = button instanceof HTMLElement ? button.dataset["put"] : undefined;
  // The second press of a double click would take back the first.
  if (!(button instanceof HTMLElement) || !url || pending.has(url) || event.detail > 1) {
    return;
  }
  press(button, url);
});
document.addEventListener("keydown", (event) => {
  // A key held down presses again and again, each time taking back the last.
  if (event.repeat && event.target instanceof Element && event.target.closest(".put, #mode")) {
    event.preventDefault();
  }
});

mode?.addEventListener("click", async (event) => {
  if (!root.classList.contains("picking")) {
    setMode(true);
    return;
  }
  if (isLeaving || event.detail > 1) {
    return;
  }
  isLeaving = true;
  try {
    const waited = await Promise.all(pending.values());
    // Its report stays to be read, with the mode to try again.
    if (waited.includes(false)) {
      return;
    }
    if (!isChanged && !isUnsure) {
      setMode(false);
      return;
    }
    if ((await reach()) === null) {
      tell("Failed to load the list again. Check that the server is running.", true);
      return;
    }
    // Only for the keyboard; after a press with a pointer nobody misses it.
    if (event.detail === 0) {
      try {
        sessionStorage.setItem(FOCUS, "true");
      } catch {}
    }
    // Not only the cards: numbers and headings changed with them.
    document.dispatchEvent(new Event("volans:renew"));
  } finally {
    isLeaving = false;
  }
});

if (results) {
  // A search made in this mode brings new cards.
  new MutationObserver(setLinks).observe(results, { childList: true });
}

window.addEventListener("pagehide", () => {
  // Kept by the browser, it would still be on after going back.
  setMode(false);
});

try {
  if (sessionStorage.getItem(FOCUS)) {
    sessionStorage.removeItem(FOCUS);
    mode?.focus({ preventScroll: true });
  }
} catch {}
