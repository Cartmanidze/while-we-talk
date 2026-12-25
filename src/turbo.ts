import { view, type CardView } from './recognition.ts';
import type { TurboAction, TurboView } from './types';

/** What comes from the net and what stays on the disk, for the states that carry no numbers: Files::of in turbo_files.rs. */
const DOWNLOAD = '2,2 ГБ';
const ON_DISK = '2,4 ГБ';
const RETRY = { action: 'retry', label: 'Повторить', main: true } as const;
const AGAIN = { action: 'downloadAgain', label: 'Скачать заново', main: true } as const;
const REMOVE = { action: 'remove', label: `Удалить · ${ON_DISK}` } as const;

/** Tenths of a gigabyte. What is here is rounded down, so it and the rest always add up to the whole. */
function tenths({ saved, total }: { saved: number; total: number }) {
  const whole = Math.round(total / 1e8);
  return { whole, done: saved >= total ? whole : Math.floor(saved / 1e8) };
}
const gigabytes = (tenths: number) => (tenths / 10).toFixed(1).replace('.', ',');

/** What both places say in the same words. */
function shared(turbo: TurboView): CardView<TurboAction> | null {
  switch (turbo.stage) {
    case 'offer': {
      const { done, whole } = tenths(turbo);
      const label = !done ? `Скачать Turbo · ${gigabytes(whole)} ГБ` : done < whole ? `Продолжить загрузку · ${gigabytes(whole - done)} ГБ` : 'Продолжить загрузку';
      return view('Расшифровка может быть точнее', {
        lines: [
          `В этом компьютере есть видеокарта NVIDIA. На ней работает модель Turbo: она реже ошибается в словах, и текст появляется быстрее. Нужно один раз скачать ${gigabytes(whole)} ГБ. Приложением в это время можно пользоваться.`,
          ...(done ? [`Скачано ${gigabytes(done)} из ${gigabytes(whole)} ГБ.`] : []),
        ],
        link: { before: 'Вместе с моделью скачаются библиотеки NVIDIA. На них действует ', text: 'лицензия NVIDIA', after: '.' },
        actions: [{ action: 'install', label, main: true }],
      });
    }
    case 'downloading': {
      const { done, whole } = tenths(turbo);
      // The bar moves by megabytes: between two tenths of a gigabyte a slow download would look stuck.
      const [loaded, total] = [turbo.saved, turbo.total].map(bytes => Math.floor(bytes / 1e6));
      return view('Скачиваю Turbo', {
        lines: turbo.retrying ? ['Связь прервалась, пробую снова…'] : [],
        progress: { label: 'Загрузка Turbo', done: loaded, total, text: `${gigabytes(done)} из ${gigabytes(whole)} ГБ` },
        actions: [{ action: 'cancel', label: 'Отменить' }],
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

/** The card at the top of the main window. null: Turbo has nothing to say there. */
export function turboCard(turbo: TurboView): CardView<TurboAction> | null {
  const card = turbo.card ? shared(turbo) : null;
  if (!card) return null;
  switch (turbo.stage) {
    case 'offer':
    case 'downloadFailed': return { ...card, actions: [{ action: 'dismiss', label: 'Не сейчас' }, ...card.actions] };
    case 'refused': return { ...card, lines: [...card.lines, 'Расшифровка идёт на процессоре, как раньше.'], actions: [{ action: 'dismiss', label: 'Понятно' }, ...card.actions] };
    case 'failed': return { ...card, lines: [...card.lines, 'Расшифровка идёт на процессоре.'], actions: [{ action: 'switchOff', label: 'Выключить Turbo' }, ...card.actions] };
    default: return card;
  }
}

/** The block in the settings of recognition: it says how Turbo is in every state. */
export function turboBlock(turbo: TurboView): CardView<TurboAction> {
  const switchOff = { action: 'switchOff', label: 'Выключить' } as const;
  const note = (line: string) => view<TurboAction>('', { lines: [line] });
  switch (turbo.stage) {
    case 'waiting': return view('Turbo включится, когда закончится расшифровка');
    case 'working': return view(`Turbo работает на видеокарте ${turbo.name ?? 'NVIDIA'}.`, { actions: [switchOff, REMOVE] });
    case 'off': return view('Turbo выключена, расшифровка идёт на процессоре.', { actions: [{ action: 'switchOn', label: 'Включить', main: true }, REMOVE] });
    case 'otherSettings': return note(`Чтобы приложение само поставило Turbo, впиши "auto" в ${turbo.fields.length === 1 ? 'поле' : 'поля'}: ${turbo.fields.join(', ')}.`);
    case 'oldDriver': return note('Для Turbo обнови драйвер NVIDIA: нужна версия 528.33 или новее.');
    case 'oldCard': return note('Для Turbo нужна видеокарта GTX 16, RTX 20 или новее, с памятью от 4 ГБ.');
    case 'failed': { const block = shared(turbo)!; return { ...block, actions: [...block.actions, switchOff, REMOVE] }; }
    default: return shared(turbo)!;
  }
}

/** Asked once before the files go. */
export const removalQuestion: CardView<TurboAction | 'keep'> = view('Удалить Turbo?', {
  lines: [`Чтобы вернуть её, придётся снова скачать ${DOWNLOAD}.`],
  actions: [{ action: 'remove', label: 'Удалить', main: true }, { action: 'keep', label: 'Отмена' }],
});
