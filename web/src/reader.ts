import { type PageView, type Source, imageSource, request } from "./images.ts";
import { type Zoom, fit, zoneAt } from "./layout.ts";
import { type Action, actionForKey, actionForSide, targetPage } from "./nav.ts";
import { PageCache } from "./pages.ts";
import { PdfError, pdfSource } from "./pdf.ts";
import { PlaceMemory } from "./place.ts";
import { ProgressSaver } from "./progress.ts";
import { SearchMemory } from "./remember.ts";
import { indexOfPage, neighbours, pageToSave, spreads } from "./spread.ts";
import { actionForSwipe } from "./swipe.ts";
import { goesBackTo } from "./trail.ts";

interface Work {
  kind: "images" | "pdf";
  /** Unknown for a PDF until it is opened. */
  pageCount: number | null;
  page: number;
  spread: boolean;
  coverAlone: boolean;
  wide: number[];
}

type Change = Partial<Pick<Work, "page" | "spread" | "coverAlone"> & { pageCount: number }>;

const SLIDER_DELAY = 150;
const REDRAW_DELAY = 150;
const PATIENCE = 500;
const SCROLL_STEP = 120;
const DRAG_START = 4;

function element<T extends HTMLElement>(id: string, type: new () => T): T {
  const found = document.getElementById(id);
  if (!(found instanceof type)) {
    throw new Error(`missing element: ${id}`);
  }
  return found;
}

const room = element("room", HTMLElement);
const sheet = element("sheet", HTMLElement);
const frame = element("pages", HTMLElement);
const message = element("message", HTMLElement);
const count = element("count", HTMLElement);
const slider = element("slider", HTMLInputElement);
const coverButton = element("cover", HTMLButtonElement);
const spreadButton = element("spread", HTMLButtonElement);
const zoomButton = element("zoom", HTMLButtonElement);
const fullscreenButton = element("fullscreen", HTMLButtonElement);
const leftButton = element("left", HTMLButtonElement);
const rightButton = element("right", HTMLButtonElement);
const listLink = element("list", HTMLAnchorElement);

const api = `/api/works/${room.dataset["work"]}`;

const memory = new SearchMemory(() => sessionStorage);
const searchId = new URLSearchParams(location.search).get("search");
const search = memory.load(searchId);
const places = new PlaceMemory(() => sessionStorage);
const [navigation] = performance.getEntriesByType("navigation");
const place = places.open(
  location.pathname,
  navigation instanceof PerformanceNavigationTiming ? navigation.type : "navigate",
  history.state,
);
history.replaceState(place && { place: place.id }, "");
if (search) {
  listLink.href = search.path;
  // Going back can lead through a sign-in, which loses what the results had in
  // the history. Not `pagehide`, which does not tell this from opening another
  // address, where the search must not come back.
  window.navigation?.addEventListener("navigate", (event) => {
    if (goesBackTo(search.path, event)) {
      memory.returnTo(search.id);
    }
  });
} else if (place) {
  window.navigation?.addEventListener("navigate", (event) => {
    places.go(event, location.pathname);
  });
  // Not on `navigate`, which does not tell when the browser itself reloads.
  window.addEventListener("pagehide", () => places.reopen(place.id));
}

function toList(): void {
  if (search) {
    memory.returnTo(search.id);
  } else if (place) {
    places.returnTo(place.id);
  }
  location.assign(listLink.href);
}

async function save(change: Change): Promise<void> {
  try {
    await request(`${api}/progress`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(change),
      keepalive: true,
    });
  } catch (error) {
    message.textContent = "Failed to save. Check that the server is running.";
    throw error;
  }
}

function toggleFullscreen(): void {
  // Undefined on iPhone, where only videos can fill the screen.
  if (!document.fullscreenEnabled) {
    return;
  }
  const change = document.fullscreenElement ? document.exitFullscreen() : room.requestFullscreen();
  change.catch(() => {});
}

function name(button: HTMLButtonElement, label: string, key: string): void {
  button.title = `${label} (${key})`;
  button.setAttribute("aria-label", label);
}

function onListLink(leave: () => void): void {
  listLink.addEventListener("click", (event) => {
    if (!event.metaKey && !event.ctrlKey && !event.shiftKey) {
      event.preventDefault();
      leave();
    }
  });
}

/** The page asked for by a search result, which must not stay in the history. */
function takeRequestedPage(): number | null {
  const requested = /^#page=(\d+)$/.exec(location.hash)?.[1];
  if (location.hash) {
    history.replaceState(history.state, "", location.pathname + location.search);
  }
  return requested ? Number(requested) : null;
}

function placeholder(page: number): PageView {
  const text = document.createElement("p");
  text.className = "broken";
  text.textContent = `Failed to show page ${page}.`;
  return { element: text, ratio: 0.7, draw: async () => {}, release: () => {} };
}

function start(work: Work, source: Source, requested: number | null): void {
  const { pageCount } = source;
  const progress = new ProgressSaver(work.page, (number) =>
    save(work.kind === "pdf" ? { page: number, pageCount } : { page: number }),
  );
  const cache = new PageCache<PageView>(source.open);
  let page = Math.min(Math.max(requested ?? work.page, 1), pageCount);
  let { spread, coverAlone } = work;
  let zoom: Zoom = "whole";
  let groups: number[][] = [];
  let shown: PageView[] = [];
  let shownPages: number[] = [];
  let sliding: ReturnType<typeof setTimeout> | undefined;
  let redrawing: ReturnType<typeof setTimeout> | undefined;
  let surveyed = false;
  let turn = 0;

  const isLandscape = (): boolean => sheet.clientWidth > sheet.clientHeight;
  const group = (): number[] => groups[indexOfPage(groups, page)] ?? [page];
  const isScrolling = (): boolean => sheet.scrollHeight > sheet.clientHeight + 1;

  function arrange(): void {
    const double = spread && isLandscape();
    groups = spreads(pageCount, { double, coverAlone, isWide: source.isWide });
    spreadButton.hidden = !isLandscape() || pageCount === 1;
    coverButton.hidden = !double || pageCount === 1;
    spreadButton.toggleAttribute("data-on", spread);
    name(spreadButton, spread ? "Show single pages" : "Show spreads", "S");
    if (double && !surveyed) {
      surveyed = true;
      void survey();
    }
  }

  /** Wide pages of a PDF move the pairs after them, but show up only one by one. */
  async function survey(): Promise<void> {
    if (await source.survey()) {
      const before = group().join();
      arrange();
      if (group().join() !== before) {
        await show();
      }
    }
  }

  function showNumber(pages: number[]): void {
    const text = pages.join("–");
    count.textContent = `${text} / ${pageCount}`;
    slider.value = String(pages[0]);
    slider.setAttribute("aria-valuetext", `${pages.length > 1 ? "Pages" : "Page"} ${text} of ${pageCount}`);
  }

  function place(views: PageView[]): void {
    const view = { width: sheet.clientWidth, height: sheet.clientHeight };
    const boxes = fit(views.map(({ ratio }) => ratio), view, zoom, devicePixelRatio);
    views.forEach(({ element: { style } }, at) => {
      style.width = `${boxes[at]?.width}px`;
      style.height = `${boxes[at]?.height}px`;
    });
  }

  async function draw(views: PageView[]): Promise<void> {
    const view = { width: sheet.clientWidth, height: sheet.clientHeight };
    const boxes = fit(views.map(({ ratio }) => ratio), view, zoom, devicePixelRatio);
    await Promise.all(views.map((page, at) => page.draw(boxes[at] ?? view)));
  }

  /** Opens and draws pages; one that fails is replaced by a note about it. */
  async function prepare(pages: number[], isWanted: () => boolean): Promise<PageView[]> {
    const views = await Promise.all(
      pages.map((number) => cache.get(number).catch(() => placeholder(number))),
    );
    if (!isWanted()) {
      return views;
    }
    try {
      await draw(views);
      return views;
    } catch {
      const drawn = await Promise.allSettled(views.map((view) => draw([view])));
      return views.map((view, at) =>
        drawn[at]?.status === "rejected" ? placeholder(pages[at] ?? 0) : view,
      );
    }
  }

  async function show(): Promise<void> {
    turn += 1;
    const wanted = turn;
    const isWanted = (): boolean => turn === wanted;
    const pages = group();
    const next = neighbours(groups, indexOfPage(groups, page), source.reach);
    showNumber(pages);
    const inReach = [...pages, ...next.flat()];
    // What is on the screen stays until its successor is ready.
    cache.keepOnly([...inReach, ...shownPages]);
    frame.classList.add("loading");
    const patience = setTimeout(() => {
      message.textContent = "Loading…";
    }, PATIENCE);
    const views = await prepare(pages, isWanted);
    clearTimeout(patience);
    if (!isWanted()) {
      return;
    }
    shown = views;
    shownPages = pages;
    place(views);
    frame.replaceChildren(...views.map((view) => view.element));
    frame.classList.remove("loading");
    cache.keepOnly(inReach);
    message.textContent = "";
    sheet.scrollTop = 0;
    for (const pages of next) {
      if (isWanted()) {
        await prepare(pages, isWanted);
      }
    }
  }

  function goTo(target: number): void {
    clearTimeout(sliding);
    if (group().includes(target)) {
      showNumber(group());
      return;
    }
    page = target;
    progress.turnedTo(pageToSave(group(), pageCount));
    void show();
  }

  /** After the window or the zoom changed. */
  function resize(): void {
    const before = group().join();
    arrange();
    if (group().join() !== before) {
      void show();
      return;
    }
    place(shown);
    clearTimeout(redrawing);
    redrawing = setTimeout(() => {
      draw(shown).catch(() => {});
    }, REDRAW_DELAY);
  }

  function setZoom(value: Zoom): void {
    zoom = value;
    room.classList.toggle("by-width", zoom === "width");
    zoomButton.toggleAttribute("data-on", zoom === "width");
    name(zoomButton, zoom === "width" ? "Show the whole page" : "Fit the width", "Z");
  }

  async function leave(): Promise<void> {
    await progress.flush();
    toList();
  }

  function run(action: Action): void {
    switch (action) {
      case "fullscreen":
        toggleFullscreen();
        break;
      case "zoom":
        setZoom(zoom === "whole" ? "width" : "whole");
        resize();
        break;
      case "spread":
        if (!spreadButton.hidden) {
          spread = !spread;
          resize();
          save({ spread }).catch(() => {});
        }
        break;
      case "cover":
        if (!coverButton.hidden) {
          coverAlone = !coverAlone;
          resize();
          save({ coverAlone }).catch(() => {});
        }
        break;
      case "list":
        if (!document.fullscreenElement) {
          void leave();
        }
        break;
      default:
        goTo(targetPage(action, page, groups));
    }
  }

  document.addEventListener("keydown", (event) => {
    if (event.isComposing) {
      return;
    }
    if (event.key === " " && event.target instanceof HTMLButtonElement) {
      return;
    }
    const up = event.key === "ArrowUp";
    if ((up || event.key === "ArrowDown") && event.target !== slider && isScrolling()) {
      event.preventDefault();
      sheet.scrollBy({ top: up ? -SCROLL_STEP : SCROLL_STEP });
      return;
    }
    const action = actionForKey(event);
    if (!action) {
      return;
    }
    event.preventDefault();
    if (!event.repeat || ["next", "previous"].includes(action)) {
      run(action);
    }
  });

  function onClick(button: HTMLButtonElement, action: Action): void {
    button.addEventListener("click", (event) => {
      // Mouse clicks only: keyboard users need the focus to stay here, while
      // after a mouse click a ring over the picture would be in the way.
      if (event.detail > 0) {
        button.blur();
      }
      run(action);
    });
  }
  onClick(leftButton, actionForSide("left"));
  onClick(rightButton, actionForSide("right"));
  onClick(coverButton, "cover");
  onClick(spreadButton, "spread");
  onClick(zoomButton, "zoom");
  onClick(fullscreenButton, "fullscreen");
  listenToPointer(run, isScrolling);

  // Not every step of a drag: each would start loading pages nobody looks at.
  slider.addEventListener("input", () => {
    const target = Number(slider.value);
    showNumber(groups[indexOfPage(groups, target)] ?? [target]);
    slider.value = String(target);
    clearTimeout(sliding);
    sliding = setTimeout(() => goTo(target), SLIDER_DELAY);
  });
  slider.addEventListener("change", () => goTo(Number(slider.value)));

  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") {
      void progress.flush();
    }
  });
  window.addEventListener("pagehide", () => void progress.flush());

  slider.max = String(pageCount);
  setZoom("whole");
  zoomButton.hidden = false;
  arrange();
  onListLink(() => void leave());
  void show().then(() => new ResizeObserver(resize).observe(sheet));
}

function listenToPointer(run: (action: Action) => void, isScrolling: () => boolean): void {
  const viewport = window.visualViewport;
  const isPinched = (): boolean => (viewport?.scale ?? 1) > 1.01;
  const zone = (x: number): "left" | "right" | "middle" =>
    zoneAt(x, viewport?.offsetLeft ?? 0, viewport?.width ?? innerWidth);

  // The buttons on both sides leave the pointer to the sheet below, or they
  // would keep the wheel and the fingers from scrolling an enlarged page.
  let dragged = false;
  sheet.addEventListener("click", (event) => {
    if (dragged) {
      return;
    }
    const side = zone(event.clientX);
    if (side === "middle") {
      room.classList.toggle("quiet");
    } else {
      run(actionForSide(side));
    }
  });
  sheet.addEventListener("pointermove", (event) => {
    room.dataset["side"] = event.pointerType === "mouse" ? zone(event.clientX) : "";
  });
  sheet.addEventListener("pointerleave", () => {
    room.dataset["side"] = "";
  });

  sheet.addEventListener("pointerdown", (event) => {
    dragged = false;
    if (event.pointerType !== "mouse" || event.button !== 0 || !isScrolling()) {
      return;
    }
    const startY = event.clientY;
    const startTop = sheet.scrollTop;
    const move = (event: PointerEvent): void => {
      const dy = event.clientY - startY;
      if (dragged || Math.abs(dy) > DRAG_START) {
        dragged = true;
        room.classList.add("dragging");
        sheet.scrollTop = startTop - dy;
      }
    };
    const stop = (): void => {
      window.removeEventListener("pointermove", move);
      room.classList.remove("dragging");
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop, { once: true });
    window.addEventListener("pointercancel", stop, { once: true });
  });

  let swipe: { x: number; y: number; time: number; fingers: number; zoomed: boolean } | undefined;
  sheet.addEventListener(
    "touchstart",
    (event) => {
      const touch = event.touches[0];
      if (event.touches.length > 1 && swipe) {
        swipe.fingers = event.touches.length;
      } else if (touch) {
        swipe = {
          x: touch.clientX,
          y: touch.clientY,
          time: event.timeStamp,
          fingers: event.touches.length,
          zoomed: isPinched() || isScrolling(),
        };
      }
    },
    { passive: true },
  );
  sheet.addEventListener("touchend", (event) => {
    const touch = event.changedTouches[0];
    if (!swipe || !touch || event.touches.length > 0) {
      return;
    }
    const action = actionForSwipe({
      dx: touch.clientX - swipe.x,
      dy: touch.clientY - swipe.y,
      duration: event.timeStamp - swipe.time,
      fingers: swipe.fingers,
      startX: swipe.x,
      width: innerWidth,
      zoomed: swipe.zoomed || isPinched(),
    });
    swipe = undefined;
    if (action) {
      run(action);
    }
  });
  sheet.addEventListener("touchcancel", () => {
    swipe = undefined;
  });
  // While pinched, a finger must be able to move the page in every direction.
  viewport?.addEventListener("resize", () => room.classList.toggle("pinched", isPinched()));
}

fullscreenButton.hidden = !document.fullscreenEnabled;
document.addEventListener("fullscreenchange", () => {
  name(fullscreenButton, document.fullscreenElement ? "Exit full screen" : "Enter full screen", "F");
});

const patience = setTimeout(() => {
  message.textContent = "Loading…";
}, PATIENCE);
try {
  const work = (await (await request(api)).json()) as Work;
  const source =
    work.kind === "pdf"
      ? await pdfSource(`${api}/file`)
      : imageSource(api, work.pageCount ?? 1, work.wide);
  clearTimeout(patience);
  start(work, source, takeRequestedPage());
} catch (error) {
  clearTimeout(patience);
  room.classList.add("failed");
  message.textContent =
    error instanceof PdfError
      ? error.message
      : "Failed to open the book. Return to the list and rescan.";
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !document.fullscreenElement) {
      toList();
    }
  });
  onListLink(toList);
}
