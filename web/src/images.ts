import type { Box } from "./layout.ts";
import type { Held } from "./pages.ts";
import type { Reach } from "./spread.ts";

export interface PageView extends Held {
  element: HTMLElement;
  /** Width divided by height. */
  ratio: number;
  /** Brings the picture to the size it is about to be shown at. */
  draw: (box: Box) => Promise<void>;
}

export interface Source {
  pageCount: number;
  reach: Reach;
  isWide: (page: number) => boolean;
  /** Finds out about wide pages that are not known yet; tells whether there are any. */
  survey: () => Promise<boolean>;
  open: (page: number, signal: AbortSignal) => Promise<PageView>;
}

export async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, init);
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`);
  }
  return response;
}

export function imageSource(api: string, pageCount: number, wide: number[]): Source {
  const isWide = new Set(wide);
  return {
    pageCount,
    reach: { ahead: 2, behind: 1 },
    isWide: (page) => isWide.has(page),
    survey: async () => false,
    // Not `<link rel="preload">` or a hidden `<img>`: under `no-store` the
    // browser would fetch the page again when it is shown.
    async open(page, signal) {
      const blob = await (await request(`${api}/pages/${page}`, { signal })).blob();
      const url = URL.createObjectURL(blob);
      const image = new Image();
      image.alt = `Page ${page}`;
      image.draggable = false;
      image.src = url;
      try {
        await image.decode();
      } catch (error) {
        URL.revokeObjectURL(url);
        throw error;
      }
      return {
        element: image,
        ratio: image.naturalWidth / image.naturalHeight,
        draw: async () => {},
        release: () => URL.revokeObjectURL(url),
      };
    },
  };
}
