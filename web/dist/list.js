"use strict";
// A classic script in <head>, not a module: it must run before the first
// picture is parsed, or hidden thumbnails would flash and be requested.
{
    const KEY = "volans.thumbnails";
    const root = document.documentElement;
    const label = () => {
        const button = document.getElementById("thumbs");
        if (button) {
            const text = root.classList.contains("no-thumbs") ? "サムネイルを表示する" : "サムネイルを隠す";
            button.title = text;
            button.setAttribute("aria-label", text);
        }
    };
    // Storage can be blocked by the browser; the switch then lasts for this page.
    try {
        root.classList.toggle("no-thumbs", localStorage.getItem(KEY) === "hidden");
    }
    catch { }
    document.addEventListener("DOMContentLoaded", label);
    document.addEventListener("click", (event) => {
        const button = event.target instanceof Element ? event.target.closest("#thumbs") : null;
        if (!button) {
            return;
        }
        const hidden = root.classList.toggle("no-thumbs");
        label();
        if (event.detail > 0 && button instanceof HTMLElement) {
            button.blur();
        }
        try {
            localStorage.setItem(KEY, hidden ? "hidden" : "shown");
        }
        catch { }
    });
    // `error` does not bubble, so it is caught on the way down.
    document.addEventListener("error", (event) => {
        const image = event.target;
        if (!(image instanceof HTMLImageElement) || !image.classList.contains("art")) {
            return;
        }
        const paper = document.createElement("span");
        paper.className = "paper";
        paper.ariaHidden = "true";
        const title = document.createElement("b");
        title.textContent = image.closest("a")?.querySelector(".name")?.textContent ?? "";
        const note = document.createElement("i");
        note.textContent = "表紙なし";
        paper.append(title, note);
        image.closest(".work")?.classList.remove("is-wide", "is-banner", "is-strip");
        image.replaceWith(paper);
    }, true);
}
