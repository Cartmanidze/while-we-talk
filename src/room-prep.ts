import type { RoomPrep } from './types';

export type PrepField = keyof RoomPrep;
/** The same limits as `MAX_PREP_*_CHARS` in Rust. */
export const prepLimits: Record<PrepField, number> = { goal: 500, context: 8000, answerStyle: 2000, terms: 400 };
export const emptyPrep: RoomPrep = { goal: '', context: '', answerStyle: '', terms: '' };
const fields: PrepField[] = ['goal', 'context', 'answerStyle', 'terms'];

/** Letters as Rust counts them (`char`), so an emoji is one letter and not two halves. */
export function letterCount(text: string): number { return [...text].length; }

export function prepIsEmpty(prep: RoomPrep): boolean { return fields.every(field => !prep[field].trim()); }

export function samePrep(a: RoomPrep, b: RoomPrep): boolean { return fields.every(field => a[field] === b[field]); }

export function fieldsOverLimit(prep: RoomPrep): PrepField[] {
  return fields.filter(field => letterCount(prep[field]) > prepLimits[field]);
}

/**
 * Text pasted from a PDF may carry invisible control characters or half of a broken emoji (a lone surrogate).
 * Saving refuses both, so they become spaces; whole emoji stay.
 */
export function cleanPrep(prep: RoomPrep): RoomPrep {
  const clean = (text: string) => text.replace(/\r\n?/g, '\n').replace(/[\p{Cc}\p{Cs}]/gu, letter => letter === '\n' || letter === '\t' ? letter : ' ');
  return { goal: clean(prep.goal), context: clean(prep.context), answerStyle: clean(prep.answerStyle), terms: clean(prep.terms) };
}

export function encodePrepDraft(prep: RoomPrep): string {
  return JSON.stringify({ goal: prep.goal, context: prep.context, answerStyle: prep.answerStyle, terms: prep.terms });
}

/** A draft is used only as a whole preparation; anything else counts as no draft. One written before rooms had terms has none. */
export function decodePrepDraft(text: string): RoomPrep | null {
  try {
    const value: unknown = JSON.parse(text);
    if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
    const { goal, context, answerStyle, terms = '' } = value as Record<string, unknown>;
    if (typeof goal !== 'string' || typeof context !== 'string' || typeof answerStyle !== 'string' || typeof terms !== 'string') return null;
    return { goal, context, answerStyle, terms };
  } catch {
    return null;
  }
}
