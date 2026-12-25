import init, { PdfFile } from "../engine/formats/ligma_formats";

/** What to do with the file. Pages count from 0. */
export type PdfRequest =
  | { do: "open"; bytes: Uint8Array }
  | { do: "thumbnail"; page: number; side: number }
  | { do: "import"; pages: number[]; families: string[] };

/** The chosen pages as JSON layers, and what goes with them. */
export interface PdfPages {
  pages: string;
  /** `{ skipped, missingFonts }` as JSON. */
  report: string;
  images: { mime: string; bytes: Uint8Array<ArrayBuffer> }[];
}

/** Answers come in the order of the requests. */
export type PdfAnswer = { ok: unknown } | { error: string; crashed: boolean };

let file: PdfFile | undefined;

async function handle(request: PdfRequest): Promise<unknown> {
  await init();
  if (request.do === "open") {
    file = new PdfFile(request.bytes);
    return file.sizes();
  }
  if (!file) throw new Error("No file is open.");
  if (request.do === "thumbnail") {
    const small = file.thumbnail(request.page, request.side);
    if (!small) return null;
    const rgba = new Uint8ClampedArray(small.rgba());
    const picture = new ImageData(rgba, small.width(), small.height());
    small.free();
    return picture;
  }
  const pdf = file.import(new Uint32Array(request.pages), request.families);
  const images: PdfPages["images"] = [];
  for (let image = pdf.next_image(); image; image = pdf.next_image()) {
    images.push({ mime: image.mime(), bytes: image.bytes() as Uint8Array<ArrayBuffer> });
    image.free();
  }
  return { pages: pdf.pages(), report: pdf.report(), images } satisfies PdfPages;
}

// `self` is typed as a window here, whose messages need an address.
const answer = (message: PdfAnswer) => (self as unknown as { postMessage(m: PdfAnswer): void }).postMessage(message);

self.onmessage = async (e: MessageEvent<PdfRequest>) => {
  try {
    answer({ ok: await handle(e.data) });
  } catch (error) {
    // A crash of the reader says nothing a user could use.
    const crashed = error instanceof WebAssembly.RuntimeError || !(error instanceof Error);
    answer({ error: crashed ? "This PDF is damaged." : error.message, crashed });
  }
};
