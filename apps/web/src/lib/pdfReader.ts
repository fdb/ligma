import type { PdfAnswer, PdfPages, PdfRequest } from "./pdf.worker";

/** A file that takes longer than this was made to. */
const TIME_LIMIT = 60_000;
const THUMBNAIL_LIMIT = 10_000;

/** Reads a PDF away from the page, where a hostile file can't freeze or crash
 * the editor. When it does so to the worker, the next request gets a new one.
 * All requests can reject with a message for the user. */
export class PdfReader {
  private worker: Worker | null = null;
  /** The last request: the worker answers one at a time. */
  private last: Promise<unknown> = Promise.resolve();

  constructor(private file: File) {}

  /** The size of every page. */
  async sizes(): Promise<{ w: number; h: number }[]> {
    const flat = (await this.queue(() => this.open())) as Float32Array;
    return Array.from({ length: flat.length / 2 }, (_, i) => ({ w: flat[2 * i], h: flat[2 * i + 1] }));
  }

  /** Draws a page to fit in a square of `side` pixels. */
  thumbnail(page: number, side: number) {
    return this.request({ do: "thumbnail", page, side }, THUMBNAIL_LIMIT) as Promise<ImageData | null>;
  }

  /** Turns pages into layers. */
  import(pages: number[], families: string[]) {
    return this.request({ do: "import", pages, families }, TIME_LIMIT) as Promise<PdfPages>;
  }

  close() {
    this.worker?.terminate();
    this.worker = null;
  }

  private queue<T>(run: () => Promise<T>): Promise<T> {
    const next = this.last.then(run);
    this.last = next.catch(() => {});
    return next;
  }

  private request(request: PdfRequest, limit: number) {
    return this.queue(async () => {
      if (!this.worker) await this.open();
      return this.send(request, limit);
    });
  }

  private async open() {
    const bytes = new Uint8Array(await this.file.arrayBuffer());
    this.close();
    this.worker = new Worker(new URL("./pdf.worker.ts", import.meta.url), { type: "module" });
    return this.send({ do: "open", bytes }, TIME_LIMIT, [bytes.buffer]);
  }

  private send(request: PdfRequest, limit: number, transfer: Transferable[] = []) {
    const worker = this.worker!;
    return new Promise<unknown>((resolve, reject) => {
      const fail = (why: string) => {
        this.close();
        reject(new Error(why));
      };
      const timer = setTimeout(() => fail("It is too complicated."), limit);
      worker.onmessage = (e: MessageEvent<PdfAnswer>) => {
        clearTimeout(timer);
        if ("ok" in e.data) resolve(e.data.ok);
        else if (e.data.crashed) fail(e.data.error);
        else reject(new Error(e.data.error));
      };
      worker.onerror = () => {
        clearTimeout(timer);
        fail("The PDF reader couldn't be loaded.");
      };
      worker.postMessage(request, transfer);
    });
  }
}
