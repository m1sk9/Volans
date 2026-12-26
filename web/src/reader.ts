import {
  type Action,
  type Direction,
  actionForKey,
  actionForSide,
  opposite,
  parsePage,
  targetPage,
} from "./nav.ts";
import { PageCache } from "./pages.ts";
import { ProgressSaver } from "./progress.ts";

interface Work {
  pageCount: number;
  page: number;
  direction: Direction;
}

function element<T extends HTMLElement>(id: string, type: new () => T): T {
  const found = document.getElementById(id);
  if (!(found instanceof type)) {
    throw new Error(`missing element: ${id}`);
  }
  return found;
}

const image = element("page", HTMLImageElement);
const message = element("message", HTMLElement);
const pageForm = element("page-form", HTMLFormElement);
const pageInput = element("page-input", HTMLInputElement);
const directionButton = element("direction", HTMLButtonElement);
const fullscreenButton = element("fullscreen", HTMLButtonElement);
const leftButton = element("left", HTMLButtonElement);
const rightButton = element("right", HTMLButtonElement);
const listLink = element("list", HTMLAnchorElement);

const api = `/api/works/${document.body.dataset["work"]}`;

async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, init);
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`);
  }
  return response;
}

async function save(body: { page: number } | { direction: Direction }): Promise<void> {
  try {
    await request(`${api}/progress`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      keepalive: true,
    });
  } catch (error) {
    message.textContent = "保存できませんでした．サーバーが動いているか確かめてください．";
    throw error;
  }
}

function start(work: Work): void {
  let { page, direction } = work;
  const pages = new PageCache(work.pageCount, async (number, signal) =>
    (await request(`${api}/pages/${number}`, { signal })).blob(),
  );
  const progress = new ProgressSaver(page, (number) => save({ page: number }));

  async function show(): Promise<void> {
    const wanted = page;
    pageInput.value = String(wanted);
    image.classList.add("loading");
    try {
      const url = await pages.open(wanted);
      if (page !== wanted) {
        return;
      }
      image.src = url;
      await image.decode();
      if (page === wanted) {
        image.alt = `${wanted} ページ`;
        image.hidden = false;
        image.classList.remove("loading");
        message.textContent = "";
      }
    } catch {
      if (page === wanted) {
        image.hidden = true;
        message.textContent = `${wanted} ページを表示できません．`;
      }
    }
  }

  function goTo(target: number): void {
    if (target !== page) {
      page = target;
      progress.turnedTo(page);
      void show();
    }
  }

  function showDirection(): void {
    directionButton.textContent = direction === "rtl" ? "右綴じ" : "左綴じ";
    for (const [button, side] of [[leftButton, "left"], [rightButton, "right"]] as const) {
      button.ariaLabel = actionForSide(side, direction) === "next" ? "次のページ" : "前のページ";
    }
  }

  async function leave(): Promise<void> {
    await progress.flush();
    location.assign(listLink.href);
  }

  function run(action: Action): void {
    switch (action) {
      case "direction":
        direction = opposite(direction);
        showDirection();
        save({ direction }).catch(() => {});
        break;
      case "fullscreen":
        (document.fullscreenElement
          ? document.exitFullscreen()
          : document.documentElement.requestFullscreen()
        ).catch(() => {});
        break;
      case "list":
        if (!document.fullscreenElement) {
          void leave();
        }
        break;
      default:
        goTo(targetPage(action, page, work.pageCount));
    }
  }

  document.addEventListener("keydown", (event) => {
    if (event.isComposing || event.target === pageInput) {
      return;
    }
    if (event.key === " " && event.target instanceof HTMLButtonElement) {
      return;
    }
    const action = actionForKey(event, direction);
    if (!action) {
      return;
    }
    event.preventDefault();
    const turnsPage = !["direction", "fullscreen", "list"].includes(action);
    if (!event.repeat || turnsPage) {
      run(action);
    }
  });

  function onClick(button: HTMLButtonElement, action: () => Action): void {
    button.addEventListener("click", (event) => {
      // Mouse clicks only: keyboard users need the focus to stay here, while
      // after a mouse click the space bar should turn pages again.
      if (event.detail > 0) {
        button.blur();
      }
      run(action());
    });
  }
  onClick(leftButton, () => actionForSide("left", direction));
  onClick(rightButton, () => actionForSide("right", direction));
  onClick(directionButton, () => "direction");
  onClick(fullscreenButton, () => "fullscreen");

  pageForm.addEventListener("submit", (event) => {
    event.preventDefault();
    goTo(parsePage(pageInput.value, work.pageCount) ?? page);
    pageInput.blur();
  });
  pageInput.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      pageInput.blur();
    }
  });
  pageInput.addEventListener("focus", () => pageInput.select());
  pageInput.addEventListener("blur", () => {
    pageInput.value = String(page);
  });

  listLink.addEventListener("click", (event) => {
    if (!event.metaKey && !event.ctrlKey && !event.shiftKey) {
      event.preventDefault();
      void leave();
    }
  });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") {
      void progress.flush();
    }
  });
  window.addEventListener("pagehide", () => void progress.flush());

  showDirection();
  void show();
}

try {
  start((await (await request(api)).json()) as Work);
} catch {
  message.textContent = "作品を開けませんでした．一覧に戻って再スキャンしてください．";
}
