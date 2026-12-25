import { commandPending } from './command-pending.ts';
import { canRequestAnswer } from './ui-state.ts';
import type { AppState } from './types';

// Saving the preparation is not here: like the language of a room, it may happen during listening and answers.
const roomCommands = ['create_room', 'create_room_like', 'open_room', 'rename_room', 'pin_room', 'add_message', 'load_more_history', 'recover_room', 'trash_room', 'restore_room'];

/** Whether an answer is on its way, whether one can be asked for, and why not: the same in both windows of the app. */
export function answerControls(state: AppState, connected: boolean, pending: Set<string>) {
  const changingSettings = pending.has('update_settings') || pending.has('choose_service') || commandPending(pending, 'select_model', state.settings.provider);
  const roomPending = roomCommands.some(command => pending.has(command));
  const summaryBusy = state.summaryBusy || pending.has('summarize_room');
  const answerBusy = state.answer.streaming || pending.has('request_answer');
  const canAnswer = connected && canRequestAnswer(state) && !answerBusy && !summaryBusy && !changingSettings && !roomPending;
  const blockedReason = canAnswer ? ''
    : summaryBusy ? 'Модель ещё подводит итог.'
    : state.busy || roomPending || changingSettings ? 'Дождись окончания текущего действия.'
    : !state.activeRoomId ? 'Сначала открой комнату.'
    : 'Для ответа нужна хотя бы одна реплика. Включи расшифровку или добавь текст.';
  return { changingSettings, roomPending, summaryBusy, answerBusy, canAnswer, blockedReason };
}
