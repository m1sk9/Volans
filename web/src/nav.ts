import { indexOfPage } from "./spread.ts";

export type Action =
  | "next"
  | "previous"
  | "first"
  | "last"
  | "fullscreen"
  | "spread"
  | "cover"
  | "zoom"
  | "list";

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
    case "s":
    case "S":
      return "spread";
    case "c":
    case "C":
      return "cover";
    case "z":
    case "Z":
      return "zoom";
    case "Escape":
      return "list";
    default:
      return null;
  }
}

/** The page to show next; `groups` are the pages shown together. */
export function targetPage(action: Action, page: number, groups: number[][]): number {
  const index = indexOfPage(groups, page);
  const firstOf = (at: number): number => groups[at]?.[0] ?? page;
  switch (action) {
    case "next":
      return firstOf(index + 1);
    case "previous":
      return firstOf(index - 1);
    case "first":
      return firstOf(0);
    case "last":
      return firstOf(groups.length - 1);
    default:
      return page;
  }
}
