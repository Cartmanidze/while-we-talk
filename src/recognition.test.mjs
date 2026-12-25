import test from 'node:test';
import assert from 'node:assert/strict';
import { cardView, recognitionLine } from './recognition.ts';

const TOTAL = 486212372;
const offer = (saved, unopened = null) => cardView({ stage: 'offer', unopened, saved, total: TOTAL });
const labels = view => view.actions.map(action => action.label);

test('the button names the size, the rest or neither', () => {
  assert.deepEqual(offer(0).actions, [{ action: 'install', label: 'Установить расшифровку · 486 МБ', main: true }]);
  // Less than a megabyte is not worth a word.
  assert.deepEqual(labels(offer(2370)), ['Установить расшифровку · 486 МБ']);
  assert.ok(!offer(2370).lines.some(line => line.startsWith('Скачано')));
  assert.deepEqual(offer(212000000).actions, [{ action: 'install', label: 'Продолжить загрузку · 274 МБ', main: true }]);
  assert.ok(offer(212000000).lines.includes('Скачано 212 из 486 МБ.'));
  // All is here, only not checked yet.
  assert.deepEqual(labels(offer(TOTAL)), ['Установить расшифровку']);
  assert.deepEqual(labels(offer(TOTAL - 1)), ['Установить расшифровку']);
  // What is here and what is left always add up to the whole.
  assert.deepEqual(labels(offer(212999999)), ['Продолжить загрузку · 274 МБ']);
});

test('the offer says what is downloaded and what does not leave the computer', () => {
  assert.equal(offer(0).title, 'Расшифровка ещё не установлена');
  assert.deepEqual(offer(0).lines, ['Нужно один раз скачать модель распознавания: это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере, вход в сервисы не нужен.']);
  assert.equal(offer(0).trouble, false);
  assert.ok(offer(0, 'large-v3-turbo').lines.includes('Модель large-v3-turbo на этом компьютере не открылась.'));
});

test('a running download shows megabytes, and its words stay the same while they grow', () => {
  const running = (saved, retrying = false) => cardView({ stage: 'downloading', saved, total: TOTAL, retrying });
  assert.deepEqual(running(212000000), { title: 'Скачиваю модель распознавания', lines: [], trouble: false,
    progress: { label: 'Загрузка модели', done: 212, total: 486, text: '212 из 486 МБ' }, actions: [{ action: 'cancel', label: 'Отменить' }] });
  assert.deepEqual(running(213000000).lines, running(212000000).lines);
  assert.deepEqual(running(212000000, true).lines, ['Связь прервалась, пробую снова…']);
  assert.equal(running(TOTAL).progress.text, '486 из 486 МБ');
});

test('there is nothing to press while the files are checked and recognition starts', () => {
  for (const [stage, title] of [['checking', 'Проверяю скачанное…'], ['starting', 'Включаю распознавание…']]) {
    assert.deepEqual(cardView({ stage }), { title, lines: [], trouble: false, progress: null, actions: [] });
  }
});

test('a failed download keeps what it has and says so', () => {
  const failed = saved => cardView({ stage: 'downloadFailed', reason: 'Связь прервалась.', saved, total: TOTAL });
  assert.equal(failed(0).title, 'Не удалось скачать модель');
  assert.equal(failed(0).trouble, true);
  assert.deepEqual(failed(0).lines, ['Связь прервалась.']);
  assert.deepEqual(failed(212000000).lines, ['Связь прервалась.', 'Скачано 212 из 486 МБ, эта часть сохранена.']);
  assert.deepEqual(failed(212000000).actions, [{ action: 'install', label: 'Повторить', main: true }]);
});

test('a failed start has "Повторить" and the button that helps with this reason', () => {
  const failed = remedy => cardView({ stage: 'startFailed', reason: 'Причина словами.', remedy });
  assert.equal(failed(null).title, 'Не удалось включить распознавание');
  assert.equal(failed(null).trouble, true);
  assert.deepEqual(failed(null).lines, ['Причина словами.']);
  // The main button of every card stands on the right.
  const retry = { action: 'retry', label: 'Повторить', main: true };
  assert.deepEqual(failed(null).actions, [retry]);
  assert.deepEqual(failed('builtInPython').actions, [{ action: 'builtInPython', label: 'Включить встроенный Python' }, retry]);
  assert.deepEqual(failed('settings').actions, [{ action: 'settings', label: 'Открыть настройки' }, retry]);
  assert.deepEqual(failed('downloadAgain').actions, [{ action: 'downloadAgain', label: 'Скачать модель заново' }, retry]);
  assert.deepEqual(failed('journal').actions, [{ action: 'journal', label: 'Открыть журнал' }, retry]);
});

test('the line under the button says the same in short', () => {
  assert.deepEqual(recognitionLine({ stage: 'offer', unopened: null, saved: 0, total: 1 }), { text: 'Расшифровка не установлена' });
  // The percent stands apart: a screen reader would read out every change of it.
  assert.deepEqual(recognitionLine({ stage: 'downloading', saved: 212000000, total: TOTAL, retrying: false }), { text: 'Скачиваю модель', percent: '44 %' });
  assert.deepEqual(recognitionLine({ stage: 'checking' }), { text: 'Проверяю скачанное…' });
  assert.deepEqual(recognitionLine({ stage: 'starting' }), { text: 'Включаю распознавание…' });
  assert.deepEqual(recognitionLine({ stage: 'downloadFailed', reason: 'x', saved: 0, total: 1 }), { text: 'Расшифровка не установлена' });
  assert.deepEqual(recognitionLine({ stage: 'startFailed', reason: 'x', remedy: null }), { text: 'Не удалось включить распознавание' });
});
