export type Zoom = "whole" | "width";

export interface Box {
  width: number;
  height: number;
}

/**
 * Sizes pages of the given width-to-height ratios side by side, all equally
 * tall. Sizes are whole device pixels, or a drawn page would be resampled.
 */
export function fit(ratios: number[], view: Box, zoom: Zoom, density: number): Box[] {
  const snap = (length: number): number =>
    Math.max(Math.floor(length * density + 0.001), 1) / density;
  const total = ratios.reduce((sum, ratio) => sum + ratio, 0);
  const byWidth = view.width / total;
  const height = zoom === "width" ? byWidth : Math.min(byWidth, view.height);
  return ratios.map((ratio) => ({ width: snap(ratio * height), height: snap(height) }));
}

/** Browsers refuse or blank a canvas beyond a size; iOS has the lowest limit. */
const MAX_CANVAS_PIXELS = 16_777_216;

/** The number of canvas pixels per CSS pixel. */
export function canvasScale(box: Box, density: number): number {
  return Math.min(density, Math.sqrt(MAX_CANVAS_PIXELS / (box.width * box.height)));
}

/** The side of the visible area that a click at `x` is on. */
export function zoneAt(x: number, left: number, width: number): "left" | "right" | "middle" {
  const at = (x - left) / width;
  return at < 0.4 ? "left" : at >= 0.6 ? "right" : "middle";
}
