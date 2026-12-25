import test from 'node:test';
import assert from 'node:assert/strict';
import { turboBlock, turboCard, removalQuestion } from './turbo.ts';

const TOTAL = 2174828879;
const REASON = 'Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают.';
const state = (stage, more = {}) => ({ stage, card: true, locked: false, ...more });
const offer = saved => state('offer', { saved, total: TOTAL });
/** The buttons in their order on the screen; the main one is in brackets. */
const buttons = view => view.actions.map(({ label, main }) => main ? `[${label}]` : label);
const ABOUT = 'В этом компьютере есть видеокарта NVIDIA. На ней работает модель Turbo: она реже ошибается в словах, и текст появляется быстрее. Нужно один раз скачать 2,2 ГБ. Приложением в это время можно пользоваться.';
const LICENSE = { before: 'Вместе с моделью скачаются библиотеки NVIDIA. На них действует ', text: 'лицензия NVIDIA', after: '.' };

test('the offer says what Turbo gives, what it costs and whose licence comes with it', () => {
  const card = turboCard(offer(0));
  assert.equal(card.title, 'Расшифровка может быть точнее');
  assert.deepEqual(card.lines, [ABOUT]);
  assert.deepEqual(card.link, LICENSE);
  assert.equal(card.trouble, false);
  assert.deepEqual(card.actions, [{ action: 'dismiss', label: 'Не сейчас' }, { action: 'install', label: 'Скачать Turbo · 2,2 ГБ', main: true }]);
  // The settings say the same, and there is nothing to put off.
  assert.deepEqual(turboBlock(offer(0)), { ...card, actions: card.actions.slice(1) });
});

test('the button names the size, the rest or neither', () => {
  const label = saved => turboCard(offer(saved)).actions.at(-1).label;
  // Less than a tenth of a gigabyte is not worth a word.
  assert.equal(label(99000000), 'Скачать Turbo · 2,2 ГБ');
  assert.deepEqual(turboCard(offer(99000000)).lines, [ABOUT]);
  assert.equal(label(950000000), 'Продолжить загрузку · 1,3 ГБ');
  assert.deepEqual(turboCard(offer(950000000)).lines, [ABOUT, 'Скачано 0,9 из 2,2 ГБ.']);
  // What is here and what is left always add up to the whole.
  assert.equal(label(1999999999), 'Продолжить загрузку · 0,3 ГБ');
  assert.equal(label(2100000000), 'Продолжить загрузку · 0,1 ГБ');
  assert.equal(label(TOTAL - 1), 'Продолжить загрузку · 0,1 ГБ');
  // All is here, only not checked yet.
  assert.equal(label(TOTAL), 'Продолжить загрузку');
  assert.ok(turboCard(offer(TOTAL)).lines.includes('Скачано 2,2 из 2,2 ГБ.'));
});

test('a running download shows gigabytes, and the bar moves between them', () => {
  const running = (saved, retrying = false) => state('downloading', { saved, total: TOTAL, retrying });
  for (const view of [turboCard, turboBlock]) {
    assert.deepEqual(view(running(950000000)), { title: 'Скачиваю Turbo', lines: [], trouble: false,
      progress: { label: 'Загрузка Turbo', done: 950, total: 2174, text: '0,9 из 2,2 ГБ' }, actions: [{ action: 'cancel', label: 'Отменить' }] });
    assert.deepEqual(view(running(951000000)).lines, []);
    assert.deepEqual(view(running(0, true)).lines, ['Связь прервалась, пробую снова…']);
  }
});

test('there is nothing to press while the app is at work', () => {
  for (const [stage, title] of [['checking', 'Проверяю скачанное…'], ['checkingCard', 'Проверяю видеокарту…'], ['starting', 'Включаю Turbo…']]) {
    for (const view of [turboCard, turboBlock]) assert.deepEqual(view(state(stage)), { title, lines: [], trouble: false, progress: null, actions: [] });
  }
});

test('a failed download tells why and keeps what it has', () => {
  const failed = saved => turboCard(state('downloadFailed', { reason: 'Связь прервалась.', saved, total: TOTAL }));
  assert.equal(failed(0).title, 'Не удалось скачать Turbo');
  assert.equal(failed(0).trouble, true);
  assert.deepEqual(failed(0).lines, ['Связь прервалась.']);
  assert.deepEqual(failed(950000000).lines, ['Связь прервалась.', 'Скачано 0,9 из 2,2 ГБ, эта часть сохранена.']);
  assert.deepEqual(buttons(failed(0)), ['Не сейчас', '[Повторить]']);
  assert.deepEqual(buttons(turboBlock(state('downloadFailed', { reason: 'Связь прервалась.', saved: 0, total: TOTAL }))), ['[Повторить]']);
});

test('a card that does not suit is told calmly: everything works as before', () => {
  const refused = state('refused', { reason: REASON });
  assert.equal(turboCard(refused).title, 'Turbo не подошла к этой видеокарте');
  assert.equal(turboCard(refused).trouble, false);
  assert.deepEqual(turboCard(refused).lines, [REASON, 'Расшифровка идёт на процессоре, как раньше.']);
  assert.deepEqual(turboCard(refused).actions, [{ action: 'dismiss', label: 'Понятно' }, { action: 'retry', label: 'Повторить', main: true }]);
  assert.equal(turboBlock(refused).title, 'Turbo не подошла к этой видеокарте');
  assert.deepEqual(turboBlock(refused).lines, [REASON]);
  assert.deepEqual(buttons(turboBlock(refused)), ['[Повторить]']);
});

test('a card that let down offers one more try, or the files anew', () => {
  const failed = again => state('failed', { reason: again ? 'Файлы Turbo повреждены.' : REASON, again });
  assert.equal(turboCard(failed(false)).title, 'Turbo сейчас не работает');
  assert.equal(turboCard(failed(false)).trouble, true);
  assert.deepEqual(turboCard(failed(false)).lines, [REASON, 'Расшифровка идёт на процессоре.']);
  assert.deepEqual(turboCard(failed(false)).actions, [{ action: 'switchOff', label: 'Выключить Turbo' }, { action: 'retry', label: 'Повторить', main: true }]);
  assert.deepEqual(turboCard(failed(true)).actions, [{ action: 'switchOff', label: 'Выключить Turbo' }, { action: 'downloadAgain', label: 'Скачать заново', main: true }]);
  assert.deepEqual(turboBlock(failed(false)).actions, [{ action: 'retry', label: 'Повторить', main: true }, { action: 'switchOff', label: 'Выключить' }, { action: 'remove', label: 'Удалить · 2,4 ГБ' }]);
  assert.deepEqual(buttons(turboBlock(failed(true))), ['[Скачать заново]', 'Выключить', 'Удалить · 2,4 ГБ']);
});

test('the settings say how Turbo is and have every button for it', () => {
  const working = turboBlock(state('working', { name: 'NVIDIA GeForce RTX 5060 Laptop GPU' }));
  assert.equal(working.title, 'Turbo работает на видеокарте NVIDIA GeForce RTX 5060 Laptop GPU.');
  assert.deepEqual(working.actions, [{ action: 'switchOff', label: 'Выключить' }, { action: 'remove', label: 'Удалить · 2,4 ГБ' }]);
  // The driver has not named the card yet.
  assert.equal(turboBlock(state('working', { name: null })).title, 'Turbo работает на видеокарте NVIDIA.');
  const off = turboBlock(state('off'));
  assert.equal(off.title, 'Turbo выключена, расшифровка идёт на процессоре.');
  assert.deepEqual(off.actions, [{ action: 'switchOn', label: 'Включить', main: true }, { action: 'remove', label: 'Удалить · 2,4 ГБ' }]);
  assert.equal(turboBlock(state('waiting')).title, 'Turbo включится, когда закончится расшифровка');
  assert.deepEqual(turboBlock(state('waiting')).actions, []);
});

test('the settings say what Turbo lacks', () => {
  const said = (stage, more) => { const { title, lines, actions } = turboBlock(state(stage, more)); assert.deepEqual([title, actions], ['', []]); return lines; };
  assert.deepEqual(said('otherSettings', { fields: ['Модель распознавания', 'Папка с библиотеками NVIDIA'] }),
    ['Чтобы приложение само поставило Turbo, впиши "auto" в поля: Модель распознавания, Папка с библиотеками NVIDIA.']);
  assert.deepEqual(said('otherSettings', { fields: ['Python для Whisper'] }), ['Чтобы приложение само поставило Turbo, впиши "auto" в поле: Python для Whisper.']);
  assert.deepEqual(said('oldDriver'), ['Для Turbo обнови драйвер NVIDIA: нужна версия 528.33 или новее.']);
  assert.deepEqual(said('oldCard'), ['Для Turbo нужна видеокарта GTX 16, RTX 20 или новее, с памятью от 4 ГБ.']);
});

test('the main window has a card only for what the person has to know or to press', () => {
  for (const [stage, more] of [['waiting'], ['working', { name: null }], ['off'], ['otherSettings', { fields: ['Python для Whisper'] }], ['oldDriver'], ['oldCard']]) {
    assert.equal(turboCard(state(stage, more)), null, stage);
  }
  // The app decides when: during a talk and beside the card of recognition itself there is none.
  assert.equal(turboCard({ ...offer(0), card: false }), null);
});

test('the removal says what it costs', () => {
  assert.deepEqual(removalQuestion, { title: 'Удалить Turbo?', lines: ['Чтобы вернуть её, придётся снова скачать 2,2 ГБ.'], trouble: false, progress: null,
    actions: [{ action: 'remove', label: 'Удалить', main: true }, { action: 'keep', label: 'Отмена' }] });
});
