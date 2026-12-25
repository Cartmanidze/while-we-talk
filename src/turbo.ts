import { costs, gigabytes, tenths, view, type CardView, type Size } from './card-view.ts';
import type { TurboView } from './types';

/** What comes from the net and what stays on the disk, for the states that carry no numbers: Files::of in turbo_files.rs. */
const DOWNLOAD = '2,2 ГБ';
const ON_DISK = '2,4 ГБ';
const RETRY = { turbo: 'retry', label: 'Повторить', main: true } as const;
const AGAIN = { turbo: 'downloadAgain', label: 'Скачать заново', main: true } as const;
const REMOVE = { turbo: 'remove', label: `Удалить · ${ON_DISK}` } as const;
const LICENSE = { before: 'Вместе с Turbo скачаются библиотеки по ', text: 'лицензии NVIDIA', after: '.' };
const install = (size: Size) => ({ turbo: 'install', label: `Установить Turbo${costs(tenths(size), amount => `${gigabytes(amount)} ГБ`)}`, main: true }) as const;

/** What the card and the row say in the same words. */
function shared(turbo: TurboView): CardView | null {
  switch (turbo.stage) {
    case 'downloading': {
      const { done, whole } = tenths(turbo);
      // The bar moves by megabytes: between two tenths of a gigabyte a slow download would look stuck.
      const [loaded, total] = [turbo.saved, turbo.total].map(bytes => Math.floor(bytes / 1e6));
      return view('Скачиваю Turbo', {
        lines: turbo.retrying ? ['Связь прервалась, пробую снова…'] : [],
        progress: { label: 'Загрузка Turbo', done: loaded, total, text: `${gigabytes(done)} из ${gigabytes(whole)} ГБ` },
        actions: [{ turbo: 'cancel', label: 'Отменить' }],
      });
    }
    case 'checking': return view('Проверяю скачанное…');
    case 'checkingCard': return view('Проверяю видеокарту…');
    case 'starting': return view('Включаю Turbo…');
    case 'downloadFailed': {
      const { done, whole } = tenths(turbo);
      return view('Не удалось скачать Turbo', {
        lines: [turbo.reason, ...(done ? [`Скачано ${gigabytes(done)} из ${gigabytes(whole)} ГБ, эта часть сохранена.`] : [])],
        trouble: true, actions: [RETRY],
      });
    }
    // Everything works as before, so this is no trouble.
    case 'refused': return view('Turbo не подошла к этой видеокарте', { lines: [turbo.reason], actions: [RETRY] });
    case 'failed': return view('Turbo сейчас не работает', { lines: [turbo.reason], trouble: true, actions: [turbo.again ? AGAIN : RETRY] });
    default: return null;
  }
}

/** The card at the top of the main window, for a computer where recognition works. null: Turbo has nothing to say there. */
export function turboCard(turbo: TurboView): CardView | null {
  if (!turbo.card) return null;
  if (turbo.stage === 'offer') {
    return view('Расшифровка может быть точнее', {
      lines: [`В этом компьютере есть видеокарта NVIDIA. На ней работает модель Turbo: она реже ошибается в словах, и текст появляется быстрее. Нужно один раз скачать ${DOWNLOAD}. Приложением в это время можно пользоваться.`],
      link: LICENSE,
      actions: [{ turbo: 'dismiss', label: 'Не сейчас' }, install(turbo)],
    });
  }
  const card = shared(turbo);
  if (!card) return null;
  switch (turbo.stage) {
    case 'downloadFailed': return { ...card, actions: [{ turbo: 'dismiss', label: 'Не сейчас' }, ...card.actions] };
    case 'refused': return { ...card, lines: [...card.lines, 'Расшифровка идёт на процессоре, как раньше.'], actions: [{ turbo: 'dismiss', label: 'Понятно' }, ...card.actions] };
    case 'failed': return { ...card, lines: [...card.lines, 'Расшифровка идёт на процессоре.'], actions: [{ turbo: 'switchOff', label: 'Выключить Turbo' }, ...card.actions] };
    default: return card;
  }
}

/** The row of Turbo beside the usual model: it says how Turbo is in every state. `usual`: that model is not here yet, and
    it comes first. */
export function turboRow(turbo: TurboView, usual: Size | null): CardView {
  const row = (lines: string[], more: Partial<CardView> = {}) => view('Turbo', { lines, ...more });
  switch (turbo.stage) {
    case 'offer':
      return row([
        `Реже ошибается в словах, и текст появляется быстрее. Работает на видеокарте ${turbo.name}.`,
        ...(usual ? ['Сначала скачается обычная модель, она останется запасной.'] : []),
      ], { link: LICENSE, actions: [install(usual ? { saved: turbo.saved + usual.saved, total: turbo.total + usual.total } : turbo)] });
    case 'queued': return row(['Скачается сразу после обычной модели.']);
    case 'waiting': return row(['Включится, когда закончится расшифровка.']);
    case 'resting': return row(['Установлена. Включится вместе с распознаванием.']);
    case 'working': return row([`На видеокарте ${turbo.name ?? 'NVIDIA'}.`], { mark: 'Работает', actions: [REMOVE] });
    case 'off': return row(['Установлена, но выключена.'], { actions: [REMOVE, { turbo: 'switchOn', label: 'Включить', main: true }] });
    case 'noCard': return row(['Реже ошибается в словах, но работает только на видеокарте NVIDIA. В этом компьютере Windows её не видит.']);
    case 'oldCard': return row(['Реже ошибается в словах, но для неё нужна видеокарта NVIDIA GTX 16, RTX 20 или новее, с памятью от 4 ГБ.']);
    case 'oldDriver': return row(['Реже ошибается в словах, но для неё нужно обновить драйвер NVIDIA: подойдёт версия 528.33 или новее.']);
    default: {
      const { title, lines, actions, ...rest } = shared(turbo)!;
      return { ...rest, title: 'Turbo', lines: [title, ...lines], actions: turbo.stage === 'failed' ? [REMOVE, { turbo: 'switchOff', label: 'Выключить' }, ...actions] : actions };
    }
  }
}

/** Asked once before the files go. */
export const removalQuestion: CardView = view('Удалить Turbo?', {
  lines: [`Чтобы вернуть её, придётся снова скачать ${DOWNLOAD}.`],
  actions: [{ turbo: 'remove', label: 'Удалить', main: true }, { turbo: 'keep', label: 'Отмена' }],
});
