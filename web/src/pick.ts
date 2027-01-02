import { Changes, authorOn, labelOf, reportOf } from "./hiding.ts";

const FOCUS = "volans.picked";
const PATIENCE = 15_000;

const root = document.documentElement;
const mode = document.getElementById("mode");
const help = document.getElementById("help");
const told = document.getElementById("told");
const changes = new Changes(() => localStorage);
const pending = new Map<string, Promise<void>>();
let isChanged = false;

function setMode(on: boolean): void {
  root.classList.toggle("picking", on);
  if (mode) {
    mode.textContent = on ? "Done" : (mode.dataset["start"] ?? "");
  }
  if (help) {
    help.hidden = !on;
  }
  tell("");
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
  const isAway = card.classList.toggle("away");
  // Not the card: the button is in it, and takes this back.
  for (const part of card.querySelectorAll<HTMLElement>(".name, .sub")) {
    part.inert = isAway;
  }
  return isAway;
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
  const card = button.closest(".work");
  const isAway = card ? change(card, isHidden) : false;
  button.setAttribute("aria-label", labelOf(isHidden, isAway, button.dataset["name"]));
  button.title = labelOf(isHidden, isAway);
}

/** The author of this page, with all of its books. */
function setWhole(button: HTMLElement, isHidden: boolean): void {
  const list = button.closest("section")?.querySelector("ul");
  const isAway = button.toggleAttribute("data-away");
  button.textContent = labelOf(isHidden, isAway, "this author");
  for (const book of list?.querySelectorAll<HTMLElement>(".put") ?? []) {
    setHidden(book, isHidden);
  }
  if (list) {
    list.inert = isAway;
  }
}

async function ask(url: string, hidden: boolean): Promise<number> {
  try {
    const response = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ hidden }),
      // Somebody may leave the page right after the press.
      keepalive: true,
      // Cloudflare Access sends whoever is no longer signed in to another site.
      redirect: "manual",
      signal: AbortSignal.timeout(PATIENCE),
    });
    return response.type === "opaqueredirect" ? 302 : response.status;
  } catch {
    return 0;
  }
}

async function put(button: HTMLElement, url: string): Promise<void> {
  const hide = !button.hasAttribute("data-hidden");
  // Before the answer too, which may come when this page is gone. Without one,
  // nobody knows whether it was done.
  isChanged = true;
  changes.mark();
  for (const same of buttonsFor(url)) {
    same.setAttribute("aria-busy", "true");
  }
  const status = await ask(url, hide);
  changes.mark();
  for (const same of buttonsFor(url)) {
    same.removeAttribute("aria-busy");
    if (status === 204) {
      setHidden(same, hide);
    }
  }
  tell(reportOf(button.dataset["name"] ?? "", hide, status), status !== 204);
}

document.addEventListener("click", (event) => {
  const button = event.target instanceof Element ? event.target.closest(".put") : null;
  const url = button instanceof HTMLElement ? button.dataset["put"] : undefined;
  if (!(button instanceof HTMLElement) || !url || pending.has(url)) {
    return;
  }
  pending.set(
    url,
    put(button, url).finally(() => pending.delete(url)),
  );
});

mode?.addEventListener("click", async (event) => {
  if (!root.classList.contains("picking")) {
    setMode(true);
    return;
  }
  await Promise.all(pending.values());
  if (!isChanged) {
    setMode(false);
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
});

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
