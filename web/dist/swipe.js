const DISTANCE = 48;
const DURATION = 800;
/** Browsers take a swipe from the very edge as going back in the history. */
const EDGE = 20;
/** Works are right-bound, so the finger pushes the page to the right to go on. */
export function actionForSwipe(swipe) {
    const { dx, dy, duration, fingers, startX, width, zoomed } = swipe;
    if (zoomed ||
        fingers !== 1 ||
        duration > DURATION ||
        startX < EDGE ||
        startX > width - EDGE ||
        Math.abs(dx) < DISTANCE ||
        Math.abs(dx) < Math.abs(dy) * 2) {
        return null;
    }
    return dx > 0 ? "next" : "previous";
}
