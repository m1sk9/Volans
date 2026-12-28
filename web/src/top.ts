import { letGo } from "./comeback.ts";

/** Longer than between the two presses of a double click. */
const LINGER = 500;

const button = document.getElementById("to-top");
const header = document.getElementById("header");
let isPressed = false;
let timer: ReturnType<typeof setTimeout> | undefined;

function passFocus(): void {
  // Not to a link of the header, which a second press of the key would follow.
  header?.focus({ preventScroll: true });
}

function hide(button: HTMLElement): void {
  isPressed = false;
  timer = undefined;
  if (document.activeElement === button) {
    passFocus();
  }
  button.hidden = true;
}

function update(): void {
  if (!button) {
    return;
  }
  if (scrollY > innerHeight) {
    clearTimeout(timer);
    timer = undefined;
    button.hidden = false;
  } else if (!button.hidden) {
    // Not at once after a press, or a second one would open the book below.
    if (isPressed) {
      timer ??= setTimeout(() => hide(button), LINGER);
    } else {
      hide(button);
    }
  }
}

button?.addEventListener("pointerdown", () => {
  isPressed = true;
  clearTimeout(timer);
  timer = undefined;
  update();
});
button?.addEventListener("click", () => {
  // Not only when the button hides: Safari does not focus a button that is
  // pressed with a mouse.
  passFocus();
  // Not `scroll-behavior` in the style sheet, which would also animate the way
  // back to the place in a list.
  const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  letGo();
  scrollTo({ top: 0, behavior: isCalm ? "instant" : "smooth" });
});
document.addEventListener("scroll", update, { passive: true });
window.addEventListener("resize", update);
update();
