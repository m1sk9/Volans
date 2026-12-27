import { actionForKey, actionForSide, targetPage } from "./nav.js";
import { PageCache } from "./pages.js";
import { ProgressSaver } from "./progress.js";
const SLIDER_DELAY = 150;
function element(id, type) {
    const found = document.getElementById(id);
    if (!(found instanceof type)) {
        throw new Error(`missing element: ${id}`);
    }
    return found;
}
const room = element("room", HTMLElement);
const sheet = element("sheet", HTMLElement);
const image = element("page", HTMLImageElement);
const message = element("message", HTMLElement);
const now = element("now", HTMLElement);
const slider = element("slider", HTMLInputElement);
const fullscreenButton = element("fullscreen", HTMLButtonElement);
const leftButton = element("left", HTMLButtonElement);
const rightButton = element("right", HTMLButtonElement);
const listLink = element("list", HTMLAnchorElement);
const api = `/api/works/${room.dataset["work"]}`;
async function request(path, init) {
    const response = await fetch(path, init);
    if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
    }
    return response;
}
async function save(page) {
    try {
        await request(`${api}/progress`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ page }),
            keepalive: true,
        });
    }
    catch (error) {
        message.textContent = "保存できませんでした．サーバーが動いているか確かめてください．";
        throw error;
    }
}
function toggleFullscreen() {
    // Undefined on iPhone, where only videos can fill the screen.
    if (!document.fullscreenEnabled) {
        return;
    }
    const change = document.fullscreenElement ? document.exitFullscreen() : room.requestFullscreen();
    change.catch(() => { });
}
function start(work) {
    let { page } = work;
    let sliding;
    const pages = new PageCache(work.pageCount, async (number, signal) => (await request(`${api}/pages/${number}`, { signal })).blob());
    const progress = new ProgressSaver(page, save);
    function showNumber(number) {
        now.textContent = String(number);
        slider.value = String(number);
        slider.setAttribute("aria-valuetext", `${work.pageCount} ページ中 ${number} ページ`);
    }
    async function show() {
        const wanted = page;
        showNumber(wanted);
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
        }
        catch {
            if (page === wanted) {
                image.hidden = true;
                message.textContent = `${wanted} ページを表示できません．`;
            }
        }
    }
    function goTo(target) {
        clearTimeout(sliding);
        if (target === page) {
            showNumber(page);
            return;
        }
        page = target;
        progress.turnedTo(page);
        void show();
    }
    async function leave() {
        await progress.flush();
        location.assign(listLink.href);
    }
    function run(action) {
        switch (action) {
            case "fullscreen":
                toggleFullscreen();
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
        if (event.isComposing) {
            return;
        }
        if (event.key === " " && event.target instanceof HTMLButtonElement) {
            return;
        }
        const action = actionForKey(event);
        if (!action) {
            return;
        }
        event.preventDefault();
        if (!event.repeat || (action !== "fullscreen" && action !== "list")) {
            run(action);
        }
    });
    function onClick(button, action) {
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
    onClick(fullscreenButton, "fullscreen");
    sheet.addEventListener("click", () => room.classList.toggle("quiet"));
    // Not every step of a drag: each would start loading pages nobody looks at.
    slider.addEventListener("input", () => {
        const target = Number(slider.value);
        showNumber(target);
        clearTimeout(sliding);
        sliding = setTimeout(() => goTo(target), SLIDER_DELAY);
    });
    slider.addEventListener("change", () => goTo(Number(slider.value)));
    fullscreenButton.hidden = !document.fullscreenEnabled;
    document.addEventListener("fullscreenchange", () => {
        const text = document.fullscreenElement ? "全画面をやめる" : "全画面にする";
        fullscreenButton.title = `${text}（F）`;
        fullscreenButton.setAttribute("aria-label", text);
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
    void show();
}
try {
    start((await (await request(api)).json()));
}
catch {
    message.textContent = "作品を開けませんでした．一覧に戻って再スキャンしてください．";
}
