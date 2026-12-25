import test from 'node:test';
import assert from 'node:assert/strict';
import { emptyState } from './types.ts';
import { answerControls, answerNote } from './answer-state.ts';

/** An open room with a phrase, and a service that answers. */
function ready(changes = {}) {
  const state = structuredClone(emptyState);
  Object.assign(state, { activeRoomId: 'room', historyTotal: 1, transcript: [{ id: '1', source: 'system', text: 'Вопрос', at: '' }] });
  Object.assign(state.providers.chatgpt, { connected: true, phase: 'working', budgetConfirmed: true, selectedModel: 'm', models: [{ id: 'm', name: 'M' }] });
  return Object.assign(state, changes);
}
const none = new Set();

test('an answer can be asked for when a phrase is there and a service works', () => {
  assert.deepEqual(answerControls(ready(), true, none), { changingSettings: false, roomPending: false, summaryBusy: false, answerBusy: false, canAnswer: true, blockedReason: '' });
});
test('the window says why it cannot be asked for', () => {
  const reason = (state, pending = none) => { const { canAnswer, blockedReason } = answerControls(state, true, pending); assert.equal(canAnswer, false); return blockedReason; };
  assert.equal(reason(ready({ activeRoomId: null })), 'Сначала открой комнату.');
  assert.equal(reason(ready({ transcript: [] })), 'Для ответа нужна хотя бы одна реплика. Включи расшифровку или добавь текст.');
  assert.equal(reason(ready({ busy: true, summaryBusy: true })), 'Модель ещё подводит итог.');
  assert.equal(reason(ready({ busy: true })), 'Дождись окончания текущего действия.');
  assert.equal(reason(ready(), new Set(['open_room'])), 'Дождись окончания текущего действия.');
  assert.equal(reason(ready(), new Set(['select_model:chatgpt'])), 'Дождись окончания текущего действия.');
});
test('an answer on its way and a request just sent are the same', () => {
  const state = ready({ busy: true });
  state.answer.streaming = true;
  for (const controls of [answerControls(state, true, none), answerControls(ready(), true, new Set(['request_answer']))])
    assert.deepEqual([controls.answerBusy, controls.canAnswer], [true, false]);
});
test('the note under an answer tells what its model did not see and which chats the answers go without', () => {
  const gone = { program: 'claudeCode', id: 'a', title: 'Оплата', project: 'shop', state: 'missing', bytes: 0, beginningLost: false, room: 0 };
  const unseen = 'Модель не видела часть разговора с 17:05 до 17:31: весь он не поместился.';
  const note = (leftOut, chats = [], canAsk = true) => answerNote({ ...emptyState.answer, leftOut }, chats, canAsk);
  assert.equal(note(undefined), '');
  assert.equal(note(unseen), unseen);
  assert.equal(note(unseen, [gone]), `${unseen} Ответы идут без чата "Оплата": он не найден или не читается.`);
  // Nobody to ask: no answers go, and the one on the screen stays as it was made.
  assert.equal(note(unseen, [gone], false), unseen);
  assert.equal(note(undefined, [gone], false), '');
});
test('before the app has answered nothing can be asked for', () => {
  assert.equal(answerControls(ready(), false, none).canAnswer, false);
});
