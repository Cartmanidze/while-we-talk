import type { AppState, UpdateAction, UpdateView } from './types';

type Newer = Extract<UpdateView, { version: string }>;
/** There is a newer version, so the main window speaks of it too. */
export const isNewer = (update: UpdateView): update is Newer => 'version' in update;

export type UpdateWords = {
  text: string;
  /** Without a text: what a screen reader says instead. The others see it from the button. */
  aloud: string;
  /** Stands after the text: how much of the installer is here. */
  percent: number | null;
  /** The second line. In a low window it is no more than a hint, so that the rooms keep their place. */
  note: string;
  /** Something failed: the text is in the colour of errors. */
  trouble: boolean;
  button: { action: UpdateAction; label: string; title?: string } | null;
};
const words = (text: string, button: UpdateWords['button'], more: Partial<UpdateWords> = {}): UpdateWords => ({ text, aloud: '', button, percent: null, note: '', trouble: false, ...more });

/** What is said of the update and what can be done, beside the rooms and in the settings alike. */
export function updateWords(update: UpdateView): UpdateWords {
  switch (update.stage) {
    case 'quiet': return words('', { action: 'check', label: 'Проверить обновления' });
    case 'checking': return words('Проверяю обновления…', null);
    case 'latest': return words('Это последняя версия', { action: 'check', label: 'Проверить обновления' });
    case 'checkFailed': return words(update.reason, { action: 'check', label: 'Повторить' }, { trouble: true });
    case 'offer': return words('', update.byHand
      ? { action: 'install', label: `Вышла версия ${update.version}`, title: 'Открыть страницу выпуска' }
      : { action: 'install', label: `Обновить до ${update.version}`, title: `Скачать ${Math.round(update.bytes / 1e6)} МБ. Работать можно дальше.` },
      { aloud: `Вышла версия ${update.version}` });
    case 'downloading': return words(update.retrying ? 'Связь прервалась, пробую снова' : 'Скачиваю обновление', { action: 'cancel', label: 'Отменить' },
      { percent: Math.floor(100 * update.saved / update.bytes) });
    case 'verifying': return words('Проверяю обновление…', null);
    case 'downloadFailed': return words('Обновление не скачалось.', { action: 'install', label: 'Повторить' }, { note: update.reason, trouble: true });
    case 'ready': return words('', { action: 'restart', label: 'Перезапустить и обновить' }, { aloud: 'Обновление скачано', note: 'Или закрой приложение: обновление поставится само.' });
    case 'notInstalled': return words(`Обновление до ${update.version} не поставилось.`, { action: 'install', label: 'Повторить' },
      { note: update.reason || 'Если снова не поставится, скачай установщик сам: "Что нового" в "Настройках".', trouble: true });
  }
}

/** Why the app cannot close by itself now. Empty: it can. */
export const closingWaits = ({ listening, busy }: Pick<AppState, 'listening' | 'busy'>) =>
  listening ? 'Сначала останови расшифровку' : busy ? 'Дождись ответа или отмени запрос' : '';
