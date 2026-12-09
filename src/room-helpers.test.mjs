import test from 'node:test';
import assert from 'node:assert/strict';
import { entryIntro, filterRooms, footerLines, sourceLabel, historyWindow, messageBytes, MAX_MESSAGE_BYTES, speechLanguages, translationLabel, translationModelKey } from './room-helpers.ts';

function room(id, title, summary, pinned = false, updatedAt = '2026-11-16T10:00:00Z') {
  return { id, title, summary, pinned, updatedAt, createdAt: updatedAt, entryCount: 3, summaryStale: false };
}
test('room search matches all words across title and saved summary without mutating data', () => {
  const rooms = [room('a', 'Процессы Windows', 'Обсудили общую память'), room('b', 'Заметки', 'PostgreSQL')];
  assert.deepEqual(filterRooms(rooms, '  WINDOWS   память ').map(item => item.id), ['a']);
  assert.deepEqual(rooms.map(item => item.id), ['a', 'b']);
});
test('pinned rooms precede recent rooms and latest updates sort first', () => {
  const rooms = [room('old', 'Раньше', '', false), room('new', 'Позже', '', false, '2026-11-17T10:00:00Z'), room('pin', 'Важное', '', true, '2026-11-01T10:00:00Z')];
  assert.deepEqual(filterRooms(rooms, '').map(item => item.id), ['pin', 'new', 'old']);
});
test('history labels distinguish typed notes and model answers from audio', () => {
  assert.equal(sourceLabel('microphone'), 'Микрофон');
  // The same name as in the recording header and in the settings.
  assert.equal(sourceLabel('system'), 'Звук компьютера');
  assert.equal(sourceLabel('user'), 'Заметка');
  assert.equal(sourceLabel('assistant'), 'Ответ модели');
});
const phrase = (source, minute, second = 0, day = 4) => ({ source, at: new Date(2026, 11, day, 19, minute, second).toISOString() });
test('phrases of one source share a heading until the source changes or two minutes pass', () => {
  assert.deepEqual(entryIntro(undefined, phrase('system', 0)), { newDay: true, heading: true });
  assert.deepEqual(entryIntro(phrase('system', 0), phrase('system', 0, 30)), { newDay: false, heading: false });
  assert.deepEqual(entryIntro(phrase('system', 0), phrase('microphone', 0, 30)), { newDay: false, heading: true });
  assert.deepEqual(entryIntro(phrase('system', 0), phrase('system', 1, 59)), { newDay: false, heading: false });
  assert.deepEqual(entryIntro(phrase('system', 0), phrase('system', 2, 0)), { newDay: false, heading: true });
});
test('long speech repeats its time every five minutes, as the copied text does', () => {
  // A phrase every minute from 19:00 to 19:12 never pauses long enough for a heading of its own.
  const speech = Array.from({ length: 13 }, (_, minute) => phrase('system', minute));
  const headed = speech.filter((entry, index) => entryIntro(speech[index - 1], entry).heading);
  assert.deepEqual(headed.map(entry => new Date(entry.at).getMinutes()), [0, 5, 10]);
  // The marks follow the clock, not the length of the block.
  assert.deepEqual(entryIntro(phrase('system', 4, 50), phrase('system', 5, 10)), { newDay: false, heading: true });
});
test('the first phrase of a calendar day is introduced by its date', () => {
  assert.deepEqual(entryIntro(phrase('system', 0, 0, 4), phrase('system', 0, 30, 5)), { newDay: true, heading: true });
});
test('a model answer between two phrases gives the next phrase its heading back', () => {
  assert.deepEqual(entryIntro(phrase('assistant', 0), phrase('system', 0, 10)), { newDay: false, heading: true });
});
test('model answers never join a block: two in a row stay separate rows', () => {
  assert.deepEqual(entryIntro(phrase('assistant', 0), phrase('assistant', 0, 30)), { newDay: false, heading: true });
});
test('a screenshot is named in the history and always opens a row of its own', () => {
  assert.equal(sourceLabel('screenshot'), 'Снимок экрана');
  // Two screenshots in a row are two pictures, each with its time, as in the copied text.
  assert.deepEqual(entryIntro(phrase('screenshot', 0), phrase('screenshot', 0, 10)), { newDay: false, heading: true });
  assert.deepEqual(entryIntro(phrase('user', 0), phrase('screenshot', 0, 10)), { newDay: false, heading: true });
  assert.deepEqual(entryIntro(phrase('screenshot', 0), phrase('user', 0, 10)), { newDay: false, heading: true });
});
test('phrases with unreadable times keep their headings and add no date line', () => {
  assert.deepEqual(entryIntro({ source: 'system', at: 'old' }, { source: 'system', at: 'old' }), { newDay: false, heading: true });
  assert.deepEqual(entryIntro(undefined, { source: 'system', at: 'old' }), { newDay: false, heading: true });
});
test('history pagination requests at most 200 earlier records and ends at zero', () => {
  assert.deepEqual(historyWindow(730, 200), { remaining: 530, nextPage: 200 });
  assert.deepEqual(historyWindow(350, 200), { remaining: 150, nextPage: 150 });
  assert.deepEqual(historyWindow(80, 80), { remaining: 0, nextPage: 0 });
  assert.deepEqual(historyWindow(0, 0), { remaining: 0, nextPage: 0 });
});
test('the translation checkbox names the language the speech is translated into', () => {
  assert.equal(translationLabel('ru'), 'Переводить на английский');
  assert.equal(translationLabel('en'), 'Переводить на русский');
  assert.equal(translationLabel('ru+en'), 'Переводить на другой язык');
});
test('speech languages are offered as Russian, English, then both', () => {
  assert.deepEqual(speechLanguages.map(language => language.label), ['Русский', 'Английский', 'Русский и английский']);
  assert.deepEqual(speechLanguages.map(language => language.value), ['ru', 'en', 'ru+en']);
});
test('each service keeps its translation model in a setting of its own', () => {
  assert.deepEqual(['chatgpt', 'antigravity', 'claude'].map(translationModelKey), ['chatgptTranslationModel', 'antigravityTranslationModel', 'claudeTranslationModel']);
});
test('manual message limit counts UTF-8 bytes and allows long context', () => {
  assert.equal(messageBytes('Привет'), 12);
  assert.equal(messageBytes('😀'), 4);
  assert.ok(messageBytes('a'.repeat(250001)) < MAX_MESSAGE_BYTES);
  assert.ok(messageBytes('я'.repeat(500001)) > MAX_MESSAGE_BYTES);
});

test('the footer shows the answer and the background compression one under the other', () => {
  assert.deepEqual(footerLines('', null, false), ['Реплики сохраняются на этом компьютере']);
  assert.deepEqual(footerLines('', null, true), []);
  assert.deepEqual(footerLines('Собираю реплики для ответа…', 'Сжимаю начало разговора заранее…', true),
    ['Собираю реплики для ответа…', 'Сжимаю начало разговора заранее…']);
  assert.deepEqual(footerLines('', 'Сжатие заранее остановлено: достигнут лимит подписки', false),
    ['Сжатие заранее остановлено: достигнут лимит подписки']);
});
