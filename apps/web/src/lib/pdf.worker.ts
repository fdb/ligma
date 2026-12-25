import init, { import_pdf } from "../engine/formats/ligma_formats";

/** What the worker answers with: the file's pages as JSON layers and what
 * goes with them, or a message for the user. */
export type PdfAnswer =
  | {
      pages: string;
      /** `{ skipped, missingFonts }` as JSON. */
      report: string;
      images: { mime: string; bytes: Uint8Array<ArrayBuffer> }[];
    }
  | { error: string };

// `self` is typed as a window here, whose messages need an address.
const answer = (message: PdfAnswer) => (self as unknown as { postMessage(m: PdfAnswer): void }).postMessage(message);

self.onmessage = async (e: MessageEvent<{ bytes: Uint8Array; families: string[] }>) => {
  await init();
  try {
    const pdf = import_pdf(e.data.bytes, e.data.families);
    const images = [];
    for (let image = pdf.next_image(); image; image = pdf.next_image()) {
      images.push({ mime: image.mime(), bytes: image.bytes() as Uint8Array<ArrayBuffer> });
      image.free();
    }
    answer({ pages: pdf.pages(), report: pdf.report(), images });
  } catch (error) {
    // A crash of the reader says nothing a user could use.
    const crashed = error instanceof WebAssembly.RuntimeError || !(error instanceof Error);
    answer({ error: crashed ? "This PDF is damaged." : error.message });
  }
};
