export async function request(path, init) {
    const response = await fetch(path, init);
    if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
    }
    return response;
}
export function imageSource(api, pageCount, wide) {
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
            image.alt = `${page} ページ`;
            image.draggable = false;
            image.src = url;
            try {
                await image.decode();
            }
            catch (error) {
                URL.revokeObjectURL(url);
                throw error;
            }
            return {
                element: image,
                ratio: image.naturalWidth / image.naturalHeight,
                draw: async () => { },
                release: () => URL.revokeObjectURL(url),
            };
        },
    };
}
