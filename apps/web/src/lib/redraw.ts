/** The canvas is drawn when the engine's state changes. This covers what the
 * engine doesn't know about: pictures and fonts that arrive. */
let count = 0;

export const drawAgain = () => void count++;

/** Goes up when the canvas has to be drawn again. */
export const drawings = () => count;

document.fonts.addEventListener("loadingdone", drawAgain);
