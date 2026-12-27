export interface Arrangement {
  double: boolean;
  /** Whether the first page stands alone, which shifts all pairs by one page. */
  coverAlone: boolean;
  isWide: (page: number) => boolean;
}

/** Groups the pages that are shown together, each group in reading order. */
export function spreads(pageCount: number, arrangement: Arrangement): number[][] {
  const { double, coverAlone, isWide } = arrangement;
  const groups: number[][] = [];
  let page = 1;
  while (page <= pageCount) {
    const paired =
      double &&
      !(page === 1 && coverAlone) &&
      page < pageCount &&
      !isWide(page) &&
      !isWide(page + 1);
    groups.push(paired ? [page, page + 1] : [page]);
    page += paired ? 2 : 1;
  }
  return groups;
}

export function indexOfPage(groups: number[][], page: number): number {
  const found = groups.findIndex((group) => group.includes(page));
  return Math.max(found, 0);
}

export interface Reach {
  /** Whole groups are taken until this many pages are reached. */
  ahead: number;
  behind: number;
}

/** The groups worth having ready, the most likely one first. */
export function neighbours(groups: number[][], index: number, reach: Reach): number[][] {
  const take = (from: number, step: number, pages: number): number[][] => {
    const taken: number[][] = [];
    for (let at = from; taken.flat().length < pages; at += step) {
      const group = groups[at];
      if (!group) {
        break;
      }
      taken.push(group);
    }
    return taken;
  };
  return [...take(index + 1, 1, reach.ahead), ...take(index - 1, -1, reach.behind)];
}

/** What to remember, so that a work counts as finished once its last page was seen. */
export function pageToSave(group: number[], pageCount: number): number {
  return group.includes(pageCount) ? pageCount : (group[0] ?? 1);
}
