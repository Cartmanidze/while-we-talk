import { costs, gigabytes, megabytes, tenths, view, type CardView, type Size } from './card-view.ts';
import type { AppState, RecognitionCard, TurboView } from './types';

const WHY = 'Нужно один раз скачать модель распознавания: это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере, вход в сервисы не нужен.';
const BY_HAND = 'Раньше модель ставили вручную. Теперь приложение ставит её само, а прежние файлы не использует.';
/** The usual model as a whole, in bytes: small() in model_download.rs. */
const USUAL = 486_212_372;
const REMEDIES = { downloadAgain: 'Скачать модель заново', journal: 'Открыть журнал' };

/** Turbo is for this computer, whether it is here already or not. */
export const suits = (turbo: TurboView | null) => turbo !== null && turbo.stage !== 'noCard' && turbo.stage !== 'oldDriver' && turbo.stage !== 'oldCard';
/** The card asks which of the two models to install, and the buttons are in their rows. */
export const asksToChoose = (card: RecognitionCard | null, turbo: TurboView | null) => card?.stage === 'offer' && suits(turbo);

/** What is still to come of the usual model before Turbo can. null: recognition does not lack it. */
export function usualFirst(card: RecognitionCard | null): Size | null {
  switch (card?.stage) {
    case 'offer':
    case 'downloadFailed': return { saved: card.saved, total: card.total };
    // A torn one comes whole.
    case 'startFailed': return card.remedy === 'downloadAgain' ? { saved: 0, total: USUAL } : null;
    default: return null;
  }
}

/** What the card at the top of the window says and offers. */
export function cardView(card: RecognitionCard, turbo: TurboView | null): CardView {
  switch (card.stage) {
    case 'offer': {
      const before = card.manual ? [BY_HAND] : card.unopened ? ['Модель на этом компьютере уже есть, но не открылась.'] : [];
      if (asksToChoose(card, turbo)) return view('Выбери модель для расшифровки', { lines: [...before, 'Модель - это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере.'] });
      const { done, whole } = megabytes(card);
      const label = !done ? `Установить расшифровку · ${whole} МБ` : done < whole ? `Продолжить загрузку · ${whole - done} МБ` : 'Установить расшифровку';
      return view(card.manual ? 'Расшифровку нужно установить ещё раз' : 'Расшифровка ещё не установлена', {
        lines: [
          ...before, WHY,
          ...(turbo?.stage === 'oldDriver' ? ['Есть и более точная модель, Turbo. Для неё обнови драйвер NVIDIA: нужна версия 528.33 или новее.'] : []),
          ...(done ? [`Скачано ${done} из ${whole} МБ.`] : []),
        ],
        actions: [{ usual: 'install', label, main: true }],
      });
    }
    case 'downloading': {
      const { done, whole } = megabytes(card);
      const next = turbo?.stage === 'queued' ? tenths(turbo) : null;
      // The megabytes are not among the lines: a screen reader reads out every change of those.
      return view(next ? 'Скачиваю обычную модель' : 'Скачиваю модель распознавания', {
        lines: [
          ...(card.retrying ? ['Связь прервалась, пробую снова…'] : []),
          ...(next ? [`Turbo скачается сразу после неё${next.done < next.whole ? `: ещё ${gigabytes(next.whole - next.done)} ГБ` : ''}. Расшифровка к тому времени уже заработает.`] : []),
        ],
        progress: { label: 'Загрузка модели', done, total: whole, text: `${done} из ${whole} МБ` },
        actions: [{ usual: 'cancel', label: 'Отменить' }],
      });
    }
    case 'checking': return view('Проверяю скачанное…');
    case 'starting': return view('Включаю распознавание…');
    case 'downloadFailed': {
      const { done, whole } = megabytes(card);
      return view('Не удалось скачать модель', {
        lines: [card.reason, ...(done ? [`Скачано ${done} из ${whole} МБ, эта часть сохранена.`] : [])],
        trouble: true,
        actions: [{ usual: 'install', label: 'Повторить', main: true }],
      });
    }
    case 'startFailed':
      return view('Не удалось включить распознавание', {
        lines: [card.reason],
        trouble: true,
        actions: [...(card.remedy ? [{ usual: card.remedy, label: REMEDIES[card.remedy] }] : []), { usual: 'retry', label: 'Повторить', main: true }],
      });
  }
}

/** The row of the model that works on every computer. */
export function usualRow({ recognition, audioReady, turbo }: Pick<AppState, 'recognition' | 'audioReady' | 'turbo'>): CardView {
  const row = (more: Partial<CardView>) => view('Обычная модель', more);
  // True also when this model has gone from the disk: `Turbo::start` in turbo.rs.
  const spare = 'Запасная: если видеокарта подведёт, расшифровка продолжится на процессоре.';
  // What the card of recognition says is about Turbo then.
  if (turbo?.stage === 'starting') return row({ lines: [spare] });
  if (turbo?.stage === 'working') return row({ lines: [spare], actions: [{ turbo: 'switchOff', label: 'Включить' }] });
  if (!recognition) return row(audioReady ? { mark: 'Работает', lines: ['На процессоре этого компьютера.'] } : { lines: ['Включаю распознавание…'] });
  if (recognition.stage === 'offer') {
    const label = `Установить обычную${costs(megabytes(recognition), amount => `${amount} МБ`)}`;
    // Beside Turbo it is the second choice.
    return row({ lines: ['Работает на любом компьютере, но ошибается в словах чаще.'], actions: [suits(turbo) ? { usual: 'install', label } : { usual: 'install', label, main: true }] });
  }
  const card = cardView(recognition, turbo);
  return { ...card, title: 'Обычная модель', lines: [card.title, ...card.lines] };
}

/** What transcribes now, for the first window of the settings. */
export function transcriber({ recognition, audioReady, turbo }: Pick<AppState, 'recognition' | 'audioReady' | 'turbo'>): { text: string; hint: string | null } {
  if (recognition) return { text: recognitionLine(recognition).text, hint: null };
  if (!audioReady) return { text: 'Включаю распознавание…', hint: null };
  if (turbo?.stage === 'working') return { text: 'Модель Turbo', hint: null };
  return { text: 'Обычная модель', hint: turbo?.stage === 'offer' ? 'Можно поставить более точную, Turbo.' : null };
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
    case 'startFailed': return { text: cardView(card, null).title };
  }
}
