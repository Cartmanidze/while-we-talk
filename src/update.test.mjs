import test from 'node:test';
import assert from 'node:assert/strict';
import { closingWaits, isNewer, updateWords } from './update.ts';

const BYTES = 133136133;
const state = (stage, more = {}) => ({ stage, byHand: false, ...more });
const newer = (stage, more = {}) => state(stage, { version: '0.16.0', bytes: BYTES, ...more });
const REASON = 'GitHub не отвечает. Проверь интернет.';
/** The words, and what the button says and does. */
const says = update => { const { text, button } = updateWords(update); return [text, button?.label ?? null, button?.action ?? null]; };

test('without a newer version only the settings speak', () => {
  assert.deepEqual(says(state('quiet')), ['', 'Проверить обновления', 'check']);
  assert.deepEqual(says(state('checking')), ['Проверяю обновления…', null, null]);
  assert.deepEqual(says(state('latest')), ['Это последняя версия', 'Проверить обновления', 'check']);
  assert.deepEqual(says(state('checkFailed', { reason: REASON })), [REASON, 'Повторить', 'check']);
  for (const stage of ['quiet', 'checking', 'latest', 'checkFailed']) assert.equal(isNewer(state(stage)), false, stage);
});

test('a newer version is offered, brought and installed', () => {
  assert.deepEqual(says(newer('offer')), ['', 'Обновить до 0.16.0', 'install']);
  assert.equal(updateWords(newer('offer')).button.title, 'Скачать 133 МБ. Работать можно дальше.');
  assert.deepEqual(says(newer('downloading', { saved: 0, retrying: false })), ['Скачиваю обновление', 'Отменить', 'cancel']);
  assert.deepEqual(says(newer('downloading', { saved: 0, retrying: true })), ['Связь прервалась, пробую снова', 'Отменить', 'cancel']);
  assert.deepEqual(says(newer('verifying')), ['Проверяю обновление…', null, null]);
  assert.deepEqual(says(newer('ready')), ['', 'Перезапустить и обновить', 'restart']);
  assert.equal(updateWords(newer('ready')).note, 'Или закрой приложение: обновление поставится само.');
  for (const stage of ['offer', 'verifying', 'ready', 'notInstalled']) assert.equal(isNewer(newer(stage)), true, stage);
});

test('a screen reader says what others see from the button', () => {
  const aloud = update => updateWords(update).aloud;
  assert.equal(aloud(newer('offer')), 'Вышла версия 0.16.0');
  assert.equal(aloud(newer('offer', { byHand: true })), 'Вышла версия 0.16.0');
  assert.equal(aloud(newer('ready')), 'Обновление скачано');
  for (const update of [state('quiet'), state('latest'), newer('verifying'), newer('notInstalled', { reason: '' })]) assert.equal(aloud(update), '', update.stage);
});

test('a hundred percent means that all of it is here', () => {
  const percent = saved => updateWords(newer('downloading', { saved, retrying: false })).percent;
  assert.deepEqual([0, 1, BYTES * 0.459, BYTES - 1, BYTES].map(percent), [0, 0, 45, 99, 100]);
  assert.equal(updateWords(newer('offer')).percent, null);
});

test('a failure says what happened and offers another try', () => {
  assert.deepEqual(says(newer('downloadFailed', { reason: REASON })), ['Обновление не скачалось.', 'Повторить', 'install']);
  assert.equal(updateWords(newer('downloadFailed', { reason: REASON })).note, REASON);
  assert.deepEqual(says(newer('notInstalled', { reason: REASON })), ['Обновление до 0.16.0 не поставилось.', 'Повторить', 'install']);
  assert.equal(updateWords(newer('notInstalled', { reason: REASON })).note, REASON);
  // Nobody knows why, and it may fail again: there is another way.
  assert.match(updateWords(newer('notInstalled', { reason: '' })).note, /скачай установщик/);
  const troubles = [state('checkFailed', { reason: REASON }), newer('downloadFailed', { reason: REASON }), newer('notInstalled', { reason: '' })];
  assert.deepEqual(troubles.map(update => updateWords(update).trouble), [true, true, true]);
  assert.equal(updateWords(newer('ready')).trouble, false);
});

test('a copy that does not replace itself sends to the page of the release', () => {
  const words = updateWords(newer('offer', { byHand: true }));
  assert.deepEqual([words.text, words.button], ['', { action: 'install', label: 'Вышла версия 0.16.0', title: 'Открыть страницу выпуска' }]);
});

test('during a talk and an answer the app does not close by itself', () => {
  assert.equal(closingWaits({ listening: false, busy: false }), '');
  assert.equal(closingWaits({ listening: true, busy: true }), 'Сначала останови расшифровку');
  assert.equal(closingWaits({ listening: false, busy: true }), 'Дождись ответа или отмени запрос');
});
