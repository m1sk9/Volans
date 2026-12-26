export type Direction = "rtl" | "ltr";

export type Action =
  | "next"
  | "previous"
  | "first"
  | "last"
  | "fullscreen"
  | "direction"
  | "list";

export interface Key {
  key: string;
  shiftKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
}

export function actionForSide(side: "left" | "right", direction: Direction): Action {
  return (side === "left") === (direction === "rtl") ? "next" : "previous";
}

export function actionForKey(key: Key, direction: Direction): Action | null {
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

export function opposite(direction: Direction): Direction {
  return direction === "rtl" ? "ltr" : "rtl";
}

export function clampPage(page: number, pageCount: number): number {
  return Math.min(Math.max(page, 1), pageCount);
}

export function targetPage(action: Action, page: number, pageCount: number): number {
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

export function parsePage(input: string, pageCount: number): number | null {
  const digits = input.normalize("NFKC").trim();
  return /^\d+$/.test(digits) ? clampPage(Number(digits), pageCount) : null;
}

export function pagesToKeep(page: number, pageCount: number): number[] {
  return [page, page + 1, page + 2, page - 1].filter(
    (candidate) => candidate >= 1 && candidate <= pageCount,
  );
}
