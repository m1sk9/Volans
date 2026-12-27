/** Groups the pages that are shown together, each group in reading order. */
export function spreads(pageCount, arrangement) {
    const { double, coverAlone, isWide } = arrangement;
    const groups = [];
    let page = 1;
    while (page <= pageCount) {
        const paired = double &&
            !(page === 1 && coverAlone) &&
            page < pageCount &&
            !isWide(page) &&
            !isWide(page + 1);
        groups.push(paired ? [page, page + 1] : [page]);
        page += paired ? 2 : 1;
    }
    return groups;
}
export function indexOfPage(groups, page) {
    const found = groups.findIndex((group) => group.includes(page));
    return Math.max(found, 0);
}
/** The groups worth having ready, the most likely one first. */
export function neighbours(groups, index, reach) {
    const take = (from, step, pages) => {
        const taken = [];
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
export function pageToSave(group, pageCount) {
    return group.includes(pageCount) ? pageCount : (group[0] ?? 1);
}
