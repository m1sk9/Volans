export function actionForSide(side, direction) {
    return (side === "left") === (direction === "rtl") ? "next" : "previous";
}
export function actionForKey(key, direction) {
    if (key.ctrlKey || key.metaKey || key.altKey) {
        return null;
    }
    switch (key.key) {
        case "ArrowLeft":
            return actionForSide("left", direction);
        case "ArrowRight":
            return actionForSide("right", direction);
        case " ":
            return key.shiftKey ? "previous" : "next";
        case "Home":
            return "first";
        case "End":
            return "last";
        case "f":
        case "F":
            return "fullscreen";
        case "d":
        case "D":
            return "direction";
        case "Escape":
            return "list";
        default:
            return null;
    }
}
export function opposite(direction) {
    return direction === "rtl" ? "ltr" : "rtl";
}
export function clampPage(page, pageCount) {
    return Math.min(Math.max(page, 1), pageCount);
}
export function targetPage(action, page, pageCount) {
    switch (action) {
        case "next":
            return clampPage(page + 1, pageCount);
        case "previous":
            return clampPage(page - 1, pageCount);
        case "first":
            return 1;
        case "last":
            return pageCount;
        default:
            return page;
    }
}
export function parsePage(input, pageCount) {
    const digits = input.normalize("NFKC").trim();
    return /^\d+$/.test(digits) ? clampPage(Number(digits), pageCount) : null;
}
export function pagesToKeep(page, pageCount) {
    return [page, page + 1, page + 2, page - 1].filter((candidate) => candidate >= 1 && candidate <= pageCount);
}
