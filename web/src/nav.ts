export type Action = "next" | "previous" | "first" | "last" | "fullscreen" | "list";

export interface Key {
  key: string;
  shiftKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
}

/** Works are right-bound, so the left side is where the story goes on. */
export function actionForSide(side: "left" | "right"): Action {
  return side === "left" ? "next" : "previous";
}

export function actionForKey(key: Key): Action | null {
  if (key.ctrlKey || key.metaKey || key.altKey) {
    return null;
  }
  switch (key.key) {
    case "ArrowLeft":
      return actionForSide("left");
    case "ArrowRight":
      return actionForSide("right");
    case " ":
      return key.shiftKey ? "previous" : "next";
    case "Home":
      return "first";
    case "End":
      return "last";
    case "f":
    case "F":
      return "fullscreen";
    case "Escape":
      return "list";
    default:
      return null;
  }
}

export function targetPage(action: Action, page: number, pageCount: number): number {
  switch (action) {
    case "next":
      return Math.min(page + 1, pageCount);
    case "previous":
      return Math.max(page - 1, 1);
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
  return /^\d+$/.test(digits) ? Math.min(Math.max(Number(digits), 1), pageCount) : null;
}

export function pagesToKeep(page: number, pageCount: number): number[] {
  return [page, page + 1, page + 2, page - 1].filter(
    (candidate) => candidate >= 1 && candidate <= pageCount,
  );
}
