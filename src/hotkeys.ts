import type { AppState } from './types';

export type KeyLike = { key: string; ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean; repeat: boolean; isComposing: boolean };
export type WindowShortcut = 'answer' | 'detailedAnswer' | 'hotkeys';
export type Hotkey = { keys: string; action: string };

export const GLOBAL_TITLE = 'Работают везде, даже когда окно свёрнуто или позади';
export const WINDOW_TITLE = 'Работают в окне приложения';
export const HOTKEYS_NOTE = 'Сочетания с Ctrl+Alt работают, пока приложение запущено.';

/** Must match the combinations registered in src-tauri/src/hotkeys.rs (a test compares them). */
export const GLOBAL_HOTKEYS: readonly Hotkey[] = [
  { keys: 'Ctrl+Alt+W', action: 'Показать окно' },
  { keys: 'Ctrl+Alt+S', action: 'Снимок экрана в открытую комнату' },
  { keys: 'Ctrl+Alt+N', action: 'Новая комната' },
  { keys: 'Ctrl+Alt+M', action: 'Настройки' },
];

export const WINDOW_HOTKEYS: readonly Hotkey[] = [
  { keys: 'Ctrl+Enter', action: 'Быстрый ответ' },
  { keys: 'Ctrl+Shift+Enter', action: 'Подробный ответ' },
  { keys: 'Ctrl+Enter в поле заметки', action: 'Сохранить заметку' },
  { keys: 'F1', action: 'Этот список' },
  { keys: 'Esc', action: 'Закрыть открытое окно' },
  { keys: '← → Home End', action: 'Переключить «Разговор», «Итог», «Подготовку», когда выбрана вкладка' },
];

/** Pressed on their own, see lone-key.ts. */
export const LONE_HOTKEYS: readonly Hotkey[] = [
  { keys: 'Ctrl', action: 'Быстрый ответ' },
  { keys: 'Alt', action: 'Подробный ответ' },
];
/** In Linux the app does not hear the keys of other programs. */
export const loneTitle = (platform: AppState['platform']) => platform === 'linux'
  ? 'Одна клавиша: нажать коротко в окне приложения'
  : 'Одна клавиша: нажать коротко, во время расшифровки - в любой программе';

/** Ctrl+Enter: a fast answer; Ctrl+Shift+Enter: a detailed one; F1: the list of hotkeys. Not with Alt or Meta, not a repeat, not while composing. */
export function windowShortcut(event: KeyLike): WindowShortcut | null {
  if (event.repeat || event.isComposing || event.altKey || event.metaKey) return null;
  if (event.key === 'F1') return event.ctrlKey || event.shiftKey ? null : 'hotkeys';
  if (event.key !== 'Enter' || !event.ctrlKey) return null;
  return event.shiftKey ? 'detailedAnswer' : 'answer';
}
