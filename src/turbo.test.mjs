import test from 'node:test';
import assert from 'node:assert/strict';
import { turboRow, turboCard, removalQuestion } from './turbo.ts';

const TOTAL = 2174828879;
const NAME = 'NVIDIA GeForce RTX 5060 Laptop GPU';
const REASON = 'Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают.';
const state = (stage, more = {}) => ({ stage, card: true, locked: false, ...more });
const offer = saved => state('offer', { name: NAME, saved, total: TOTAL });
const row = (turbo, usual = null) => turboRow(turbo, usual);
/** The buttons in their order on the screen; the main one is in brackets. */
const buttons = view => view.actions.map(({ label, main }) => main ? `[${label}]` : label);
const ABOUT = 'В этом компьютере есть видеокарта NVIDIA. На ней работает модель Turbo: она реже ошибается в словах, и текст появляется быстрее. Нужно один раз скачать 2,2 ГБ. Приложением в это время можно пользоваться.';
const GIVES = `Реже ошибается в словах, и текст появляется быстрее. Работает на видеокарте ${NAME}.`;
const FIRST = 'Сначала скачается обычная модель, она останется запасной.';
const LICENSE = { before: 'Вместе с Turbo скачаются библиотеки по ', text: 'лицензии NVIDIA', after: '.' };
const REMOVE = { turbo: 'remove', label: 'Удалить · 2,4 ГБ' };

test('the card says what Turbo gives, what it costs and whose licence comes with it', () => {
  const card = turboCard(offer(0));
  assert.equal(card.title, 'Расшифровка может быть точнее');
  assert.deepEqual(card.lines, [ABOUT]);
  assert.deepEqual(card.link, LICENSE);
  assert.equal(card.trouble, false);
  assert.deepEqual(card.actions, [{ turbo: 'dismiss', label: 'Не сейчас' }, { turbo: 'install', label: 'Установить Turbo · 2,2 ГБ', main: true }]);
});

test('the row says the same in short, and there is nothing to put off', () => {
  assert.deepEqual(row(offer(0)), { title: 'Turbo', lines: [GIVES], link: LICENSE, trouble: false, progress: null,
    actions: [{ turbo: 'install', label: 'Установить Turbo · 2,2 ГБ', main: true }] });
});

test('without the usual model the button counts both', () => {
  const usual = saved => ({ saved, total: 486212372 });
  assert.deepEqual(row(offer(0), usual(0)).lines, [GIVES, FIRST]);
  assert.deepEqual(buttons(row(offer(0), usual(0))), ['[Установить Turbo · 2,7 ГБ]']);
  assert.deepEqual(buttons(row(offer(0), usual(212000000))), ['[Установить Turbo · ещё 2,5 ГБ]']);
  assert.deepEqual(buttons(row(offer(950000000), usual(212000000))), ['[Установить Turbo · ещё 1,6 ГБ]']);
});

test('the button names the size, the rest or neither', () => {
  for (const label of [saved => turboCard(offer(saved)).actions.at(-1).label, saved => row(offer(saved)).actions[0].label]) {
    // Less than a tenth of a gigabyte is not worth a word.
    assert.equal(label(99000000), 'Установить Turbo · 2,2 ГБ');
    assert.equal(label(950000000), 'Установить Turbo · ещё 1,3 ГБ');
    // What is here and what is left always add up to the whole.
    assert.equal(label(1999999999), 'Установить Turbo · ещё 0,3 ГБ');
    assert.equal(label(2100000000), 'Установить Turbo · ещё 0,1 ГБ');
    assert.equal(label(TOTAL - 1), 'Установить Turbo · ещё 0,1 ГБ');
    // All is here, only not checked yet.
    assert.equal(label(TOTAL), 'Установить Turbo');
  }
});

test('a running download shows gigabytes, and the bar moves between them', () => {
  const running = (saved, retrying = false) => state('downloading', { saved, total: TOTAL, retrying });
  const progress = { label: 'Загрузка Turbo', done: 950, total: 2174, text: '0,9 из 2,2 ГБ' };
  assert.deepEqual(turboCard(running(950000000)), { title: 'Скачиваю Turbo', lines: [], trouble: false, progress, actions: [{ turbo: 'cancel', label: 'Отменить' }] });
  assert.deepEqual(row(running(950000000)), { title: 'Turbo', lines: ['Скачиваю Turbo'], trouble: false, progress, actions: [{ turbo: 'cancel', label: 'Отменить' }] });
  for (const view of [turboCard, row]) {
    assert.deepEqual(view(running(951000000)).lines, view(running(950000000)).lines);
    assert.equal(view(running(0, true)).lines.at(-1), 'Связь прервалась, пробую снова…');
  }
});

test('there is nothing to press while the app is at work', () => {
  for (const [stage, title] of [['checking', 'Проверяю скачанное…'], ['checkingCard', 'Проверяю видеокарту…'], ['starting', 'Включаю Turbo…']]) {
    assert.deepEqual(turboCard(state(stage)), { title, lines: [], trouble: false, progress: null, actions: [] });
    assert.deepEqual(row(state(stage)), { title: 'Turbo', lines: [title], trouble: false, progress: null, actions: [] });
  }
});

test('a failed download tells why and keeps what it has', () => {
  const failed = saved => state('downloadFailed', { reason: 'Связь прервалась.', saved, total: TOTAL });
  const card = turboCard(failed(0));
  assert.deepEqual([card.title, card.lines, card.trouble], ['Не удалось скачать Turbo', ['Связь прервалась.'], true]);
  assert.deepEqual(turboCard(failed(950000000)).lines, ['Связь прервалась.', 'Скачано 0,9 из 2,2 ГБ, эта часть сохранена.']);
  assert.deepEqual(buttons(card), ['Не сейчас', '[Повторить]']);
  assert.deepEqual(row(failed(0)).lines, ['Не удалось скачать Turbo', 'Связь прервалась.']);
  assert.deepEqual(buttons(row(failed(0))), ['[Повторить]']);
});

test('a card that does not suit is told calmly: everything works as before', () => {
  const refused = state('refused', { reason: REASON });
  assert.equal(turboCard(refused).title, 'Turbo не подошла к этой видеокарте');
  assert.equal(turboCard(refused).trouble, false);
  assert.deepEqual(turboCard(refused).lines, [REASON, 'Расшифровка идёт на процессоре, как раньше.']);
  assert.deepEqual(turboCard(refused).actions, [{ turbo: 'dismiss', label: 'Понятно' }, { turbo: 'retry', label: 'Повторить', main: true }]);
  assert.deepEqual(row(refused).lines, ['Turbo не подошла к этой видеокарте', REASON]);
  assert.deepEqual(buttons(row(refused)), ['[Повторить]']);
});

test('a card that let down offers one more try, or the files anew', () => {
  const failed = again => state('failed', { reason: again ? 'Файлы Turbo повреждены.' : REASON, again });
  assert.equal(turboCard(failed(false)).title, 'Turbo сейчас не работает');
  assert.equal(turboCard(failed(false)).trouble, true);
  assert.deepEqual(turboCard(failed(false)).lines, [REASON, 'Расшифровка идёт на процессоре.']);
  assert.deepEqual(turboCard(failed(false)).actions, [{ turbo: 'switchOff', label: 'Выключить Turbo' }, { turbo: 'retry', label: 'Повторить', main: true }]);
  assert.deepEqual(turboCard(failed(true)).actions, [{ turbo: 'switchOff', label: 'Выключить Turbo' }, { turbo: 'downloadAgain', label: 'Скачать заново', main: true }]);
  assert.deepEqual(row(failed(false)).lines, ['Turbo сейчас не работает', REASON]);
  assert.deepEqual(row(failed(false)).actions, [REMOVE, { turbo: 'switchOff', label: 'Выключить' }, { turbo: 'retry', label: 'Повторить', main: true }]);
  assert.deepEqual(buttons(row(failed(true))), ['Удалить · 2,4 ГБ', 'Выключить', '[Скачать заново]']);
});

test('the row says how Turbo is and has every button for it', () => {
  // The other model has the button that puts it in the place of Turbo.
  assert.deepEqual(row(state('working', { name: NAME })), { title: 'Turbo', mark: 'Работает', lines: [`На видеокарте ${NAME}.`], trouble: false, progress: null, actions: [REMOVE] });
  // The driver has not named the card yet.
  assert.deepEqual(row(state('working', { name: null })).lines, ['На видеокарте NVIDIA.']);
  assert.deepEqual(row(state('off')).lines, ['Установлена, но выключена.']);
  assert.deepEqual(row(state('off')).actions, [REMOVE, { turbo: 'switchOn', label: 'Включить', main: true }]);
  for (const [stage, line] of [['waiting', 'Включится, когда закончится расшифровка.'], ['resting', 'Установлена. Включится вместе с распознаванием.'], ['queued', 'Скачается сразу после обычной модели.']]) {
    const { lines, actions } = row(state(stage, { saved: 0, total: TOTAL }));
    assert.deepEqual([lines, actions], [[line], []]);
  }
});

test('the row says why Turbo cannot be installed here', () => {
  for (const [stage, line] of [
    ['noCard', 'Реже ошибается в словах, но работает только на видеокарте NVIDIA. В этом компьютере Windows её не видит.'],
    ['oldCard', 'Реже ошибается в словах, но для неё нужна видеокарта NVIDIA GTX 16, RTX 20 или новее, с памятью от 4 ГБ.'],
    ['oldDriver', 'Реже ошибается в словах, но для неё нужно обновить драйвер NVIDIA: подойдёт версия 528.33 или новее.'],
  ]) assert.deepEqual(row(state(stage)), { title: 'Turbo', lines: [line], trouble: false, progress: null, actions: [] });
});

test('the main window has a card only for what the person has to know or to press', () => {
  for (const [stage, more] of [['waiting'], ['resting'], ['working', { name: null }], ['off'], ['queued', { saved: 0, total: TOTAL }], ['noCard'], ['oldDriver'], ['oldCard']]) {
    assert.equal(turboCard(state(stage, more)), null, stage);
  }
  // The app decides when: during a talk and beside the card of recognition itself there is none.
  assert.equal(turboCard({ ...offer(0), card: false }), null);
});

test('the removal says what it costs, and the way back stands where "Удалить" was', () => {
  assert.deepEqual(removalQuestion, { title: 'Удалить Turbo?', lines: ['Чтобы вернуть её, придётся снова скачать 2,2 ГБ.'], trouble: false, progress: null,
    actions: [{ turbo: 'remove', label: 'Удалить', main: true }, { turbo: 'keep', label: 'Отмена' }] });
});
