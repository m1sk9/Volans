import { letGo } from "./comeback.ts";

const button = document.getElementById("to-top");
const header = document.getElementById("header");

function update(): void {
  const isFarDown = scrollY > innerHeight;
  if (!button || button.hidden === !isFarDown) {
    return;
  }
  // Hiding the button would drop the focus. Not on a link of the header, which
  // a second press of the key would follow.
  if (!isFarDown && document.activeElement === button) {
    header?.focus({ preventScroll: true });
  }
  button.hidden = !isFarDown;
}

button?.addEventListener("click", () => {
  letGo();
  // Not `scroll-behavior` in the style sheet, which would also animate the way
  // back to the place in a list.
  const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  scrollTo({ top: 0, behavior: isCalm ? "instant" : "smooth" });
});
document.addEventListener("scroll", update, { passive: true });
window.addEventListener("resize", update);
update();
