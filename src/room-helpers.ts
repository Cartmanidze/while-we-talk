import type { HistorySource, ProviderId, RoomInfo, RoomSearchHit, RoomTrashInfo, SpeechLanguage, TranscriptEntry } from './types';

/** The languages a room can be spoken in, in the order the header offers them. */
export const speechLanguages: { value: SpeechLanguage; label: string }[] = [
  { value: 'ru', label: 'Русский' },
  { value: 'en', label: 'Английский' },
  { value: 'ru+en', label: 'Русский и английский' },
];
/** The translation checkbox says which language the speech goes into. */
export function translationLabel(language: SpeechLanguage): string {
  return { ru: 'Переводить на английский', en: 'Переводить на русский', 'ru+en': 'Переводить на другой язык' }[language];
}
/** The setting that keeps the translation model of `provider`. */
export function translationModelKey(provider: ProviderId): `${ProviderId}TranslationModel` {
  return `${provider}TranslationModel`;
}

/** The lines under the conversation: how the answer goes, under it the background compression. With neither,
 *  a note that the phrases stay on this computer; while listening the conversation needs the height, so nothing. */
export function footerLines(contextStatus: string, compaction: string | null, listening: boolean): string[] {
  const lines = [contextStatus, compaction ?? ''].filter(line => line);
  return lines.length || listening ? lines : ['Реплики сохраняются на этом компьютере'];
}

export const MAX_MESSAGE_BYTES = 1_000_000;
export function messageBytes(text: string): number { return new TextEncoder().encode(text).length; }

export function filterRooms(rooms: RoomInfo[], query: string): RoomInfo[] {
  const words = query.trim().toLocaleLowerCase('ru').split(/\s+/).filter(Boolean);
  return rooms.filter(room => {
    if (!words.length) return true;
    const text = `${room.title} ${room.summary}`.toLocaleLowerCase('ru');
    return words.every(word => text.includes(word));
  }).sort((a, b) => Number(b.pinned) - Number(a.pinned) || (Date.parse(b.updatedAt) || 0) - (Date.parse(a.updatedAt) || 0));
}
export function sourceLabel(source: HistorySource): string {
  return { microphone: 'Микрофон', system: 'Звук компьютера', user: 'Заметка', assistant: 'Ответ модели', screenshot: 'Снимок экрана' }[source];
}
/** How long one source may stay silent before its next phrase gets a heading of its own. */
const HEADING_GAP_MS = 120_000;
/** Long speech repeats its time on this grid of the clock. The copied text uses the same grid. */
const TIME_MARK_MS = 300_000;
/**
 * How a phrase is introduced in the history. Phrases that follow each other from one source
 * read as one block: only the first shows who spoke and when, and long speech repeats its time
 * every five minutes. A date line opens each day. A model answer and a screenshot are rows of
 * their own and never join a block.
 */
export function entryIntro(previous: Pick<TranscriptEntry, 'source' | 'at'> | undefined, entry: Pick<TranscriptEntry, 'source' | 'at'>): { newDay: boolean; heading: boolean } {
  const at = new Date(entry.at);
  const readable = !Number.isNaN(at.getTime());
  if (!previous) return { newDay: readable, heading: true };
  const before = new Date(previous.at);
  if (!readable || Number.isNaN(before.getTime())) return { newDay: false, heading: true };
  const newDay = at.toDateString() !== before.toDateString();
  return { newDay, heading: newDay || entry.source === 'assistant' || entry.source === 'screenshot' || previous.source !== entry.source
    || at.getTime() - before.getTime() >= HEADING_GAP_MS
    || Math.floor(at.getTime() / TIME_MARK_MS) !== Math.floor(before.getTime() / TIME_MARK_MS) };
}
export function historyWindow(total: number, loaded: number) {
  const remaining = Math.max(0, total - loaded);
  return { remaining, nextPage: Math.min(200, remaining) };
}

export function availableSearchHits(hits: RoomSearchHit[], trash: RoomTrashInfo[], deletionNotice: string | null): RoomSearchHit[] {
  const hidden = new Set(trash.map(room => room.id));
  if (deletionNotice) hidden.add(deletionNotice);
  return hits.filter(hit => !hidden.has(hit.room.id));
}
