import test from 'node:test';
import assert from 'node:assert/strict';
import { chatStatus, filterChats, leftOutNote, MAX_LINKED_CHATS, programTitles, sizeLabel } from './linked-chats.ts';
import { commandKey } from './command-pending.ts';

const linked = (partial = {}) => ({ program: 'claudeCode', id: 'a', title: 'Оплата заказов', project: 'shop', state: 'ready', bytes: 20_000, beginningLost: false, room: 20_000, ...partial });
const info = (program, id, title, project) => ({ program, id, title, project, updatedAt: '2026-12-24T10:00:00Z' });

test('the size of a chat is told in kilobytes', () => {
  assert.equal(sizeLabel(1), '1 КБ');
  assert.equal(sizeLabel(1023), '1 КБ');
  assert.equal(sizeLabel(20_000), '20 КБ');
  assert.equal(sizeLabel(160_800), '157 КБ');
  assert.equal(sizeLabel(1_500_000), '1465 КБ');
});
test('the line of a chat says how much of it goes to the model', () => {
  assert.equal(chatStatus(linked()), '20 КБ, уходит целиком');
  assert.equal(chatStatus(linked({ bytes: 160_800, room: 68_608 })), '157 КБ, уходит новая часть, до 67 КБ');
  assert.equal(chatStatus(linked({ room: 0 })), '20 КБ, не помещается в модель');
});
test('without a model the line tells only the size', () => {
  assert.equal(chatStatus(linked({ room: null })), '20 КБ');
});
test('the line of a chat says that its beginning is lost', () => {
  const lost = (partial = {}) => chatStatus(linked({ beginningLost: true, ...partial }));
  assert.equal(lost(), '20 КБ, начало чата не найдено, остальное уходит целиком');
  assert.equal(lost({ bytes: 160_800, room: 68_608 }), '157 КБ, начало чата не найдено, уходит новая часть, до 67 КБ');
  assert.equal(lost({ room: 0 }), '20 КБ, начало чата не найдено, не помещается в модель');
  assert.equal(lost({ room: null }), '20 КБ, начало чата не найдено');
  // The answers go with the rest of it: nothing to say beside them.
  assert.equal(leftOutNote([linked({ beginningLost: true })]), '');
});
test('a chat that is being read or is gone says so, whatever its size', () => {
  assert.equal(chatStatus(linked({ state: 'reading', bytes: 0, room: 0 })), 'читаю…');
  assert.equal(chatStatus(linked({ state: 'missing', bytes: 0, room: 0 })), 'не найден или не читается');
});
test('the list is searched by every word: the title, the project and the program', () => {
  const chats = [info('claudeCode', 'a', 'Оплата заказов', 'shop'), info('codex', 'b', 'Оплата подписки', 'billing'), info('codex', 'c', 'Поиск', 'shop')];
  const found = query => filterChats(chats, query).map(chat => chat.id).join('');
  assert.equal(found(''), 'abc');
  assert.equal(found('   '), 'abc');
  assert.equal(found('ОПЛАТА'), 'ab');
  assert.equal(found('codex оплата'), 'b');
  assert.equal(found('shop codex'), 'c');
  assert.equal(found('claude'), 'a');
  assert.equal(found('оплата поиск'), '');
});
test('the answer panel names the chats the answers go without, and why', () => {
  assert.equal(leftOutNote([]), '');
  assert.equal(leftOutNote([linked(), linked({ state: 'reading', bytes: 0, room: 0 }), linked({ room: null })]), '');
  assert.equal(leftOutNote([linked(), linked({ title: 'Поиск', state: 'missing', room: 0 })]), 'Ответы идут без чата "Поиск": он не найден или не читается.');
  assert.equal(leftOutNote([linked({ room: 0 })]), 'Ответы идут без чата "Оплата заказов": он не помещается в модель.');
  assert.equal(
    leftOutNote([linked({ title: 'А', state: 'missing', room: 0 }), linked({ title: 'Б', state: 'missing', room: null }), linked({ title: 'В', room: 0 })]),
    'Ответы идут без чатов "А", "Б": они не найдены или не читаются. Ответы идут без чата "В": он не помещается в модель.',
  );
});
test('two chats can be linked at once, and the same one only once at a time', () => {
  const key = (command, program, id) => commandKey(command, { roomId: 'room', program, id });
  const keys = ['link_chat', 'unlink_chat'].flatMap(command => [key(command, 'claudeCode', 'a'), key(command, 'claudeCode', 'b'), key(command, 'codex', 'a')]);
  assert.equal(new Set(keys).size, 6);
  assert.equal(key('link_chat', 'codex', 'a'), key('link_chat', 'codex', 'a'));
});
test('the programs are called by their names, and the limit is the one of the app', () => {
  assert.deepEqual(programTitles, { claudeCode: 'Claude Code', codex: 'Codex' });
  assert.equal(MAX_LINKED_CHATS, 5);
});
