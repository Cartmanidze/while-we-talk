import type { TurboAction } from './types';

/** What a button does. `usual`: with recognition itself and the model that works on every computer. `turbo`: with Turbo;
    "keep" leaves it as it is. */
export type CardAction = { usual: 'install' | 'cancel' | 'retry' | 'downloadAgain' | 'journal' } | { turbo: TurboAction | 'keep' };
/** What a card at the top of the window says and offers, or the row of a model. */
export type CardView = {
  title: string;
  /** Beside the title: this is the model that works now. */
  mark?: string;
  lines: string[];
  /** The last line, when a part of it is a link. */
  link?: { before: string; text: string; after: string };
  /** Something failed: the card is in the colours of errors. */
  trouble: boolean;
  /** `done` and `total` move the bar, `text` stands beside it. */
  progress: { label: string; done: number; total: number; text: string } | null;
  /** In their order on the screen. `main`: what the card is for. */
  actions: (CardAction & { label: string; main?: true })[];
};
/** A card with nothing but what is given. */
export const view = (title: string, more: Partial<CardView> = {}): CardView => ({ title, lines: [], trouble: false, progress: null, actions: [], ...more });

/** How much of a download is here, in bytes. */
export type Size = { saved: number; total: number };
/** Whole megabytes. Both are rounded down, so what is here and what is left always add up to the whole. */
export const megabytes = ({ saved, total }: Size) => ({ done: Math.floor(saved / 1e6), whole: Math.floor(total / 1e6) });
/** Tenths of a gigabyte. What is here is rounded down, so it and the rest always add up to the whole. */
export function tenths({ saved, total }: Size) {
  const whole = Math.round(total / 1e8);
  return { whole, done: saved >= total ? whole : Math.floor(saved / 1e8) };
}
export const gigabytes = (tenths: number) => (tenths / 10).toFixed(1).replace('.', ',');
/** What stands after the words of a button that installs a model: the size, the rest of it, or nothing when all is here. */
export const costs = ({ done, whole }: { done: number; whole: number }, words: (amount: number) => string) =>
  !done ? ` · ${words(whole)}` : done < whole ? ` · ещё ${words(whole - done)}` : '';
