import { useSyncExternalStore } from "react";
import { engineReady } from "../engine/ready";
import type { PdfReader } from "./pdfReader";

/** A question that `PagesDialog` shows: which pages of a file to open. */
export interface PagesQuestion {
  name: string;
  reader: PdfReader;
  sizes: { w: number; h: number }[];
  /** Takes the pages, counted from 0, or null when the user gives up. */
  answer: (pages: number[] | null) => void;
}

let question: PagesQuestion | null = null;
const listeners = new Set<() => void>();

function show(next: PagesQuestion | null) {
  question = next;
  listeners.forEach((l) => l());
}

/** Asks which pages of a file to open. */
export async function choosePages(about: Omit<PagesQuestion, "answer">) {
  await engineReady(); // it reads page numbers
  question?.answer(null);
  return new Promise<number[] | null>((resolve) => {
    show({
      ...about,
      answer: (pages) => {
        show(null);
        resolve(pages);
      },
    });
  });
}

export function usePagesQuestion() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => question,
  );
}
