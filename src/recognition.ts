import type { RecognitionCard } from './types';

export type CardAction = 'install' | 'cancel' | 'retry' | 'builtInPython' | 'settings' | 'downloadAgain' | 'journal';
export type CardView<Action extends string = CardAction> = {
  title: string;
  lines: string[];
  /** The last line, when a part of it is a link. */
  link?: { before: string; text: string; after: string };
  /** Something failed: the card is in the colours of errors. */
  trouble: boolean;
  /** `done` and `total` move the bar, `text` stands beside it. */
  progress: { label: string; done: number; total: number; text: string } | null;
  /** In their order on the screen. `main`: what the card is for. */
  actions: { action: Action; label: string; main?: true }[];
};
/** A card with nothing but what is given. */
export const view = <Action extends string>(title: string, more: Partial<CardView<Action>> = {}): CardView<Action> =>
  ({ title, lines: [], trouble: false, progress: null, actions: [], ...more });

const WHY = 'Нужно один раз скачать модель распознавания: это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере, вход в сервисы не нужен.';
const REMEDIES = {
  builtInPython: 'Включить встроенный Python',
  settings: 'Открыть настройки',
  downloadAgain: 'Скачать модель заново',
  journal: 'Открыть журнал',
};

/** Whole megabytes. Both are rounded down, so what is here and what is left always add up to the whole. */
const megabytes = ({ saved, total }: { saved: number; total: number }) => ({ done: Math.floor(saved / 1e6), total: Math.floor(total / 1e6) });

/** What the card at the top of the window says and offers. */
export function cardView(card: RecognitionCard): CardView {
  switch (card.stage) {
    case 'offer': {
      const { done, total } = megabytes(card);
      const label = !done ? `Установить расшифровку · ${total} МБ` : done < total ? `Продолжить загрузку · ${total - done} МБ` : 'Установить расшифровку';
      return view('Расшифровка ещё не установлена', {
        lines: [
          ...(card.unopened ? [`Модель ${card.unopened} на этом компьютере не открылась.`] : []),
          WHY,
          ...(done ? [`Скачано ${done} из ${total} МБ.`] : []),
        ],
        actions: [{ action: 'install', label, main: true }],
      });
    }
    case 'downloading': {
      const { done, total } = megabytes(card);
      // The megabytes are not among the lines: a screen reader reads out every change of those.
      return view('Скачиваю модель распознавания', {
        lines: card.retrying ? ['Связь прервалась, пробую снова…'] : [],
        progress: { label: 'Загрузка модели', done, total, text: `${done} из ${total} МБ` },
        actions: [{ action: 'cancel', label: 'Отменить' }],
      });
    }
    case 'checking': return view('Проверяю скачанное…');
    case 'starting': return view('Включаю распознавание…');
    case 'downloadFailed': {
      const { done, total } = megabytes(card);
      return view('Не удалось скачать модель', {
        lines: [card.reason, ...(done ? [`Скачано ${done} из ${total} МБ, эта часть сохранена.`] : [])],
        trouble: true,
        actions: [{ action: 'install', label: 'Повторить', main: true }],
      });
    }
    case 'startFailed':
      return view('Не удалось включить распознавание', {
        lines: [card.reason],
        trouble: true,
        actions: [...(card.remedy ? [{ action: card.remedy, label: REMEDIES[card.remedy] }] : []), { action: 'retry', label: 'Повторить', main: true }],
      });
  }
}

/** The line under the listening button while recognition does not work. `percent` stands apart: a screen reader reads out
    every change of the words. */
export function recognitionLine(card: RecognitionCard): { text: string; percent?: string } {
  switch (card.stage) {
    case 'offer':
    case 'downloadFailed': return { text: 'Расшифровка не установлена' };
    case 'downloading': return { text: 'Скачиваю модель', percent: `${Math.round(100 * card.saved / card.total)} %` };
    case 'checking':
    case 'starting':
    case 'startFailed': return { text: cardView(card).title };
  }
}
