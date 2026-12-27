"use strict";
const DELAY = 200;
function element(id, type) {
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
let timer;
let asking = new AbortController();
let asked = "";
function display(content, announcement = "") {
    results.replaceChildren(...(content ?? []));
    results.hidden = content === null;
    library.hidden = content !== null;
    found.textContent = announcement;
}
async function search() {
    clearTimeout(timer);
    const query = input.value.trim();
    if (query === asked) {
        return;
    }
    asked = query;
    asking.abort();
    if (!query) {
        display(null);
        return;
    }
    asking = new AbortController();
    const { signal } = asking;
    try {
        // In the body, because a URL ends up in histories and logs.
        const response = await fetch("/search", {
            method: "POST",
            body: new URLSearchParams({ q: query }),
            signal,
        });
        if (!response.ok) {
            throw new Error(`HTTP ${response.status}`);
        }
        const page = new DOMParser().parseFromString(await response.text(), "text/html");
        if (signal.aborted) {
            return;
        }
        const headings = [...page.querySelectorAll("h2, .notice")];
        display([...page.body.childNodes], headings.map((heading) => heading.textContent).join("　"));
        scrollTo(0, 0);
    }
    catch {
        if (!signal.aborted) {
            asked = "";
            const notice = document.createElement("p");
            notice.className = "notice";
            notice.textContent = "検索できませんでした．サーバーが動いているか確かめてください．";
            display([notice], notice.textContent);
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
    }
    else if (event.key === "Escape" && input.value) {
        input.value = "";
        void search();
    }
});
