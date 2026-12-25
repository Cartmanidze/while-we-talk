import test from 'node:test';
import assert from 'node:assert/strict';
import { cardView, recognitionLine, transcriber, usualFirst, usualRow } from './recognition.ts';

const TOTAL = 486212372;
const NAME = 'NVIDIA GeForce RTX 5060';
const turbo = (stage, more = {}) => ({ stage, card: true, locked: false, ...more });
const turboOffer = turbo('offer', { name: NAME, saved: 0, total: 2174828879 });
const offer = (saved, unopened = false, manual = false) => ({ stage: 'offer', unopened, manual, saved, total: TOTAL });
const labels = view => view.actions.map(action => action.label);
const WHY = 'Нужно один раз скачать модель распознавания: это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере, вход в сервисы не нужен.';

test('where only the usual model works there is one button, with the size, the rest or neither', () => {
  const button = saved => cardView(offer(saved), null).actions;
  assert.deepEqual(button(0), [{ usual: 'install', label: 'Установить расшифровку · 486 МБ', main: true }]);
  // Less than a megabyte is not worth a word.
  assert.deepEqual(button(2370), button(0));
  assert.ok(!cardView(offer(2370), null).lines.some(line => line.startsWith('Скачано')));
  assert.deepEqual(button(212000000), [{ usual: 'install', label: 'Продолжить загрузку · 274 МБ', main: true }]);
  assert.ok(cardView(offer(212000000), null).lines.includes('Скачано 212 из 486 МБ.'));
  // All is here, only not checked yet.
  assert.equal(button(TOTAL)[0].label, 'Установить расшифровку');
  assert.equal(button(TOTAL - 1)[0].label, 'Установить расшифровку');
  // What is here and what is left always add up to the whole.
  assert.equal(button(212999999)[0].label, 'Продолжить загрузку · 274 МБ');
});

test('the offer says what is downloaded and what does not leave the computer', () => {
  const card = cardView(offer(0), null);
  assert.equal(card.title, 'Расшифровка ещё не установлена');
  assert.deepEqual(card.lines, [WHY]);
  assert.equal(card.trouble, false);
  assert.deepEqual(cardView(offer(0, true), null).lines, ['Модель на этом компьютере уже есть, но не открылась.', WHY]);
});

test('whoever set an earlier version up by hand reads what has changed', () => {
  const BY_HAND = 'Раньше модель ставили вручную. Теперь приложение ставит её само, а прежние файлы не использует.';
  const card = cardView(offer(0, false, true), null);
  assert.equal(card.title, 'Расшифровку нужно установить ещё раз');
  assert.deepEqual(card.lines, [BY_HAND, WHY]);
  assert.deepEqual(labels(card), ['Установить расшифровку · 486 МБ']);
  // Of the files that did not open it says enough.
  assert.deepEqual(cardView(offer(0, true, true), null).lines, [BY_HAND, WHY]);
  const choice = cardView(offer(0, false, true), turboOffer);
  assert.equal(choice.title, 'Выбери модель для расшифровки');
  assert.equal(choice.lines[0], BY_HAND);
});

test('where Turbo can work too the card asks to choose, and the buttons are in the rows', () => {
  const choice = { title: 'Выбери модель для расшифровки', lines: ['Модель - это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере.'], trouble: false, progress: null, actions: [] };
  // Also when Turbo is here already, but is switched off or lets down.
  for (const one of [turboOffer, turbo('off'), turbo('failed', { reason: 'x', again: false }), turbo('refused', { reason: 'x' })]) {
    assert.deepEqual(cardView(offer(0), one), choice, one.stage);
  }
  assert.deepEqual(cardView(offer(0, true), turboOffer).lines, ['Модель на этом компьютере уже есть, но не открылась.', ...choice.lines]);
  // There is nothing to choose from without a card for Turbo.
  for (const stage of ['noCard', 'oldCard']) assert.deepEqual(cardView(offer(0), turbo(stage)), cardView(offer(0), null), stage);
});

test('a driver that is too old is worth a word: the person can change that', () => {
  assert.deepEqual(cardView(offer(0), turbo('oldDriver')).lines, [WHY, 'Есть и более точная модель, Turbo. Для неё обнови драйвер NVIDIA: нужна версия 528.33 или новее.']);
  assert.deepEqual(labels(cardView(offer(0), turbo('oldDriver'))), ['Установить расшифровку · 486 МБ']);
});

test('a running download shows megabytes, and its words stay the same while they grow', () => {
  const running = (saved, retrying = false) => cardView({ stage: 'downloading', saved, total: TOTAL, retrying }, turboOffer);
  assert.deepEqual(running(212000000), { title: 'Скачиваю модель распознавания', lines: [], trouble: false,
    progress: { label: 'Загрузка модели', done: 212, total: 486, text: '212 из 486 МБ' }, actions: [{ usual: 'cancel', label: 'Отменить' }] });
  assert.deepEqual(running(213000000).lines, running(212000000).lines);
  assert.deepEqual(running(212000000, true).lines, ['Связь прервалась, пробую снова…']);
  assert.equal(running(TOTAL).progress.text, '486 из 486 МБ');
});

test('whoever has chosen Turbo reads that it comes after the usual model', () => {
  const running = (saved, retrying = false) => cardView({ stage: 'downloading', saved: 0, total: TOTAL, retrying }, turbo('queued', { saved, total: 2174828879 }));
  assert.equal(running(0).title, 'Скачиваю обычную модель');
  assert.deepEqual(running(0).lines, ['Turbo скачается сразу после неё: ещё 2,2 ГБ. Расшифровка к тому времени уже заработает.']);
  assert.deepEqual(running(950000000).lines, ['Turbo скачается сразу после неё: ещё 1,3 ГБ. Расшифровка к тому времени уже заработает.']);
  assert.equal(running(0, true).lines[0], 'Связь прервалась, пробую снова…');
});

test('there is nothing to press while the files are checked and recognition starts', () => {
  for (const [stage, title] of [['checking', 'Проверяю скачанное…'], ['starting', 'Включаю распознавание…']]) {
    assert.deepEqual(cardView({ stage }, null), { title, lines: [], trouble: false, progress: null, actions: [] });
  }
});

test('a failed download keeps what it has and says so', () => {
  const failed = saved => cardView({ stage: 'downloadFailed', reason: 'Связь прервалась.', saved, total: TOTAL }, null);
  assert.equal(failed(0).title, 'Не удалось скачать модель');
  assert.equal(failed(0).trouble, true);
  assert.deepEqual(failed(0).lines, ['Связь прервалась.']);
  assert.deepEqual(failed(212000000).lines, ['Связь прервалась.', 'Скачано 212 из 486 МБ, эта часть сохранена.']);
  assert.deepEqual(failed(212000000).actions, [{ usual: 'install', label: 'Повторить', main: true }]);
});

test('a failed start has "Повторить" and the button that helps with this reason', () => {
  const failed = remedy => cardView({ stage: 'startFailed', reason: 'Причина словами.', remedy }, null);
  assert.equal(failed(null).title, 'Не удалось включить распознавание');
  assert.equal(failed(null).trouble, true);
  assert.deepEqual(failed(null).lines, ['Причина словами.']);
  // The main button of every card stands on the right.
  const retry = { usual: 'retry', label: 'Повторить', main: true };
  assert.deepEqual(failed(null).actions, [retry]);
  assert.deepEqual(failed('downloadAgain').actions, [{ usual: 'downloadAgain', label: 'Скачать модель заново' }, retry]);
  assert.deepEqual(failed('journal').actions, [{ usual: 'journal', label: 'Открыть журнал' }, retry]);
});

test('the row of the usual model has its own button to install', () => {
  const row = (saved, beside) => usualRow({ recognition: offer(saved), audioReady: false, turbo: beside });
  // Beside Turbo its button is the second one.
  assert.deepEqual(row(0, turboOffer), { title: 'Обычная модель', lines: ['Работает на любом компьютере, но ошибается в словах чаще.'], trouble: false, progress: null,
    actions: [{ usual: 'install', label: 'Установить обычную · 486 МБ' }] });
  assert.deepEqual(row(0, turbo('noCard')).actions, [{ usual: 'install', label: 'Установить обычную · 486 МБ', main: true }]);
  assert.deepEqual(labels(row(212000000, turboOffer)), ['Установить обычную · ещё 274 МБ']);
  assert.deepEqual(labels(row(TOTAL, turboOffer)), ['Установить обычную']);
});

test('the row says that the usual model works, or that it waits behind Turbo', () => {
  const row = (audioReady, beside, recognition = null) => usualRow({ recognition, audioReady, turbo: beside });
  const works = { title: 'Обычная модель', mark: 'Работает', lines: ['На процессоре этого компьютера.'], trouble: false, progress: null, actions: [] };
  for (const beside of [null, turboOffer, turbo('off'), turbo('waiting'), turbo('failed', { reason: 'x', again: false })]) assert.deepEqual(row(true, beside), works, beside?.stage);
  // Not that this very model takes over: it may have gone from the disk, and then a talk goes on with Turbo on the processor.
  const spare = { title: 'Обычная модель', lines: ['Запасная: если видеокарта подведёт, расшифровка продолжится на процессоре.'], trouble: false, progress: null, actions: [] };
  assert.deepEqual(row(true, turbo('working', { name: NAME })), { ...spare, actions: [{ turbo: 'switchOff', label: 'Включить' }] });
  // It is Turbo that starts, and the card of recognition is about Turbo then.
  assert.deepEqual(row(false, turbo('starting')), spare);
  assert.deepEqual(row(false, turbo('starting'), { stage: 'starting' }), spare);
  assert.deepEqual(row(false, turbo('off')), { ...spare, lines: ['Включаю распознавание…'] });
});

test('the row has the words and the buttons of the card for everything else', () => {
  const row = recognition => usualRow({ recognition, audioReady: false, turbo: turboOffer });
  const failed = { stage: 'startFailed', reason: 'Файлы модели повреждены.', remedy: 'downloadAgain' };
  assert.deepEqual(row(failed), { ...cardView(failed, turboOffer), title: 'Обычная модель', lines: ['Не удалось включить распознавание', 'Файлы модели повреждены.'] });
  const running = { stage: 'downloading', saved: 212000000, total: TOTAL, retrying: false };
  assert.deepEqual(row(running), { ...cardView(running, turboOffer), title: 'Обычная модель', lines: ['Скачиваю модель распознавания'] });
});

test('Turbo comes after the usual model wherever that one is missing or torn', () => {
  assert.deepEqual(usualFirst(offer(212000000)), { saved: 212000000, total: TOTAL });
  assert.deepEqual(usualFirst({ stage: 'downloadFailed', reason: 'x', saved: 212000000, total: TOTAL }), { saved: 212000000, total: TOTAL });
  // A torn one comes whole.
  assert.deepEqual(usualFirst({ stage: 'startFailed', reason: 'x', remedy: 'downloadAgain' }), { saved: 0, total: TOTAL });
  for (const card of [null, { stage: 'startFailed', reason: 'x', remedy: 'journal' }, { stage: 'checking' }, { stage: 'starting' }]) assert.equal(usualFirst(card), null);
});

test('the first window of the settings says what transcribes now', () => {
  const now = (beside, audioReady = true, recognition = null) => transcriber({ recognition, audioReady, turbo: beside });
  assert.deepEqual(now(null), { text: 'Обычная модель', hint: null });
  assert.deepEqual(now(turbo('working', { name: NAME })), { text: 'Модель Turbo', hint: null });
  // Also when the main window offers Turbo no more.
  assert.deepEqual(now(turbo('offer', { name: NAME, saved: 0, total: 1, card: false })), { text: 'Обычная модель', hint: 'Можно поставить более точную, Turbo.' });
  for (const stage of ['off', 'noCard', 'oldCard', 'oldDriver', 'waiting', 'downloading']) assert.deepEqual(now(turbo(stage)), { text: 'Обычная модель', hint: null }, stage);
  assert.deepEqual(now(turbo('starting'), false), { text: 'Включаю распознавание…', hint: null });
  // What is wrong is said in the words of the line under the button.
  assert.deepEqual(now(turboOffer, false, offer(0)), { text: 'Расшифровка не установлена', hint: null });
  assert.deepEqual(now(null, false, { stage: 'startFailed', reason: 'x', remedy: null }), { text: 'Не удалось включить распознавание', hint: null });
});

test('the line under the button says the same in short', () => {
  assert.deepEqual(recognitionLine(offer(0)), { text: 'Расшифровка не установлена' });
  // The percent stands apart: a screen reader would read out every change of it.
  assert.deepEqual(recognitionLine({ stage: 'downloading', saved: 212000000, total: TOTAL, retrying: false }), { text: 'Скачиваю модель', percent: '44 %' });
  assert.deepEqual(recognitionLine({ stage: 'checking' }), { text: 'Проверяю скачанное…' });
  assert.deepEqual(recognitionLine({ stage: 'starting' }), { text: 'Включаю распознавание…' });
  assert.deepEqual(recognitionLine({ stage: 'downloadFailed', reason: 'x', saved: 0, total: 1 }), { text: 'Расшифровка не установлена' });
  assert.deepEqual(recognitionLine({ stage: 'startFailed', reason: 'x', remedy: null }), { text: 'Не удалось включить распознавание' });
});
