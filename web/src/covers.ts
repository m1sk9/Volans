import type { Drawer, Outcome } from "./drawer.ts";
import { Undrawn, type Version, versionsIn } from "./undrawn.ts";

/** Cards this far from the window are drawn too, as parts of its height. */
const NEAR = "50%";
/** How long to keep the worker for somebody who goes on scrolling. */
const IDLE = 10_000;

const undrawn = new Undrawn(() => sessionStorage);
const near = new Set<HTMLElement>();
let current: { version: Version; stop: AbortController } | undefined;
let drawer: Drawer | undefined;
let isLeft = false;
let isAble: boolean | undefined;
let idle: ReturnType<typeof setTimeout> | undefined;

/** Some browsers give out noise instead of the pixels, to hide what they run on. */
function canReadPixels(): boolean {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 8;
  const context = canvas.getContext("2d");
  if (!context) {
    return false;
  }
  context.fillStyle = "rgb(40 120 200)";
  context.fillRect(0, 0, 8, 8);
  const { data } = context.getImageData(0, 0, 8, 8);
  return data.every((value, at) => Math.abs(value - [40, 120, 200, 255][at % 4]!) < 8);
}

function choose(card: HTMLElement): Version | undefined {
  return card.isConnected ? undrawn.choose(versionsIn(card.dataset["draw"])) : undefined;
}

/** What to draw next: the card in the window, or the one closest to it. */
function next(): Version | undefined {
  let best: { version: Version; distance: number; top: number; left: number } | undefined;
  for (const card of near) {
    const version = choose(card);
    if (!version) {
      continue;
    }
    const { top, bottom, left } = card.getBoundingClientRect();
    const distance = Math.max(top - innerHeight, -bottom, 0);
    const order = best && (distance - best.distance || top - best.top || left - best.left);
    if (order === undefined || order < 0) {
      best = { version, distance, top, left };
    }
  }
  return best?.version;
}

function update(): void {
  if (current) {
    const { version, stop } = current;
    if (![...near].some((card) => choose(card) === version)) {
      stop.abort();
    }
    return;
  }
  if (isLeft) {
    return;
  }
  const version = document.hidden ? undefined : next();
  if (!version) {
    idle ??= setTimeout(() => drawer?.rest(), IDLE);
    return;
  }
  // Not earlier, so that a list without such cards is not slowed down.
  // Without WebAssembly pdf.js converts colours only roughly.
  isAble ??= typeof WebAssembly !== "undefined" && canReadPixels();
  if (isAble) {
    clearTimeout(idle);
    idle = undefined;
    void work(version);
  }
}

/** At once, because the browser may freeze or discard the page without another word. */
function giveUp(): void {
  if (current) {
    undrawn.stop(current.version);
    current.stop.abort();
  }
}

async function work(version: Version): Promise<void> {
  const stop = new AbortController();
  current = { version, stop };
  undrawn.start(version);
  try {
    const [id] = version.split("/");
    const outcome = await draw(`/api/works/${id}/file`, stop.signal);
    undrawn.stop(version);
    await finish(version, outcome);
  } catch {
    // The card left the window, or somebody left the page.
  } finally {
    undrawn.stop(version);
    current = undefined;
    update();
  }
}

async function draw(url: string, signal: AbortSignal): Promise<Outcome> {
  if (!drawer) {
    // Only here, because most lists have all their covers.
    const module = await import("./drawer.ts").catch(() => null);
    signal.throwIfAborted();
    if (!module) {
      return { kind: "away" };
    }
    drawer = new module.Drawer();
  }
  return drawer.draw(url, signal);
}

async function finish(version: Version, outcome: Outcome): Promise<void> {
  if (outcome.kind === "failed" || outcome.kind === "blank") {
    undrawn.fail(version);
    return;
  }
  const status = outcome.kind === "away" ? 0 : await send(version, outcome);
  if (status === 204) {
    undrawn.settle(version);
    if (outcome.kind === "drawn") {
      await show(version);
    }
  } else if (status === 404 || status === 409) {
    // Changed or gone since the page was made; the next one will know.
    undrawn.settle(version);
  } else if (status === 400 || status === 413) {
    undrawn.fail(version);
  } else {
    undrawn.miss(version);
  }
}

/** The status of the answer, or 0 without one. Not stopped with the card: the work is done. */
async function send(
  version: Version,
  outcome: Extract<Outcome, { kind: "drawn" | "unreadable" }>,
): Promise<number> {
  const [id, digest = ""] = version.split("/");
  const query = new URLSearchParams({ version: digest });
  const request: RequestInit = { method: "POST", redirect: "manual" };
  if (outcome.kind === "drawn") {
    request.body = outcome.cover;
    request.headers = { "Content-Type": "image/jpeg" };
  } else {
    query.set("failed", "true");
  }
  try {
    return (await fetch(`/api/works/${id}/thumb?${query}`, request)).status;
  } catch {
    return 0;
  }
}

/**
 * Puts the cover on every card of the book, inside the title card. Not in the shape
 * of the page, which could move the rows around it. The next list has it.
 */
async function show(version: Version): Promise<void> {
  const [id] = version.split("/");
  const cards = [...document.querySelectorAll<HTMLElement>(".paper[data-draw]")].filter((card) =>
    versionsIn(card.dataset["draw"]).includes(version),
  );
  await Promise.all(
    cards.map(async (card) => {
      const image = new Image();
      image.alt = "";
      image.src = `/api/works/${id}/thumb`;
      try {
        await image.decode();
      } catch {
        return;
      }
      near.delete(card);
      observer.unobserve(card);
      delete card.dataset["draw"];
      card.classList.add("drawn");
      card.append(image);
    }),
  );
}

// Hidden covers and the list behind a search have no box, so they never count as
// near, and neither needs a rule of its own.
const observer = new IntersectionObserver(
  (entries) => {
    for (const { target, isIntersecting } of entries) {
      if (isIntersecting && target instanceof HTMLElement) {
        near.add(target);
      } else {
        near.delete(target as HTMLElement);
      }
    }
    update();
  },
  { rootMargin: `${NEAR} 0px` },
);

function watch(): void {
  for (const card of document.querySelectorAll("[data-draw]")) {
    observer.observe(card);
  }
}

watch();
const results = document.getElementById("results");
if (results) {
  new MutationObserver(watch).observe(results, { childList: true });
}
document.addEventListener("visibilitychange", () => {
  if (document.hidden) {
    // Browsers do not draw in the background, which would look like a failure.
    giveUp();
  } else {
    undrawn.retry();
    update();
  }
});
window.addEventListener("pagehide", () => {
  isLeft = true;
  giveUp();
  drawer?.rest();
});
window.addEventListener("pageshow", () => {
  isLeft = false;
  undrawn.retry();
  update();
});
