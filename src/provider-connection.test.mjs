import test from 'node:test';
import assert from 'node:assert/strict';
import { canCheckNow, chatgptLimit, connectionPhase } from './provider-connection.ts';
import { providerReady } from './ui-state.ts';

const account = change => ({ connected: true, loading: false, authPending: false, models: [{ id: 'model', name: 'Model' }], selectedModel: 'model', status: '', budgetConfirmed: true, phase: 'working', ...change });
/** The label, whether the service may be chosen for answers, whether an answer may be asked. */
const phases = {
  working: ['Работает', true, true], checking: ['Проверяю…', true, true], unavailable: ['Не отвечает, пробую снова', true, true],
  limits: ['Осталось проверить лимит', true, false], extraUsage: ['Включена доплата сверх подписки', true, false], model: ['Выбери модель', true, false],
  auth: ['Жду входа в браузере…', false, false], signedOut: ['Нужен вход', false, false], missing: ['Не найден', false, false], unsuitable: ['Не подходит', false, false],
};

test('every state has one label and its own rules', () => {
  for (const [phase, expected] of Object.entries(phases)) {
    const { label, canChoose, canAnswer } = connectionPhase('chatgpt', account({ phase }));
    assert.deepEqual([label, canChoose, canAnswer], expected, phase);
    assert.equal(providerReady('chatgpt', account({ phase })), expected[2], phase);
  }
  assert.equal(connectionPhase('claude', account({ phase: 'limits' })).label, 'Осталось проверить доплату');
});
test('the state comes from the app: the window does not guess it from the card', () => {
  const bare = { connected: false, budgetConfirmed: false, models: [], selectedModel: null };
  for (const provider of ['chatgpt', 'antigravity', 'claude']) {
    assert.equal(providerReady(provider, account({ ...bare, phase: 'checking' })), true);
    assert.equal(providerReady(provider, account({ phase: 'signedOut' })), false);
  }
});
test('the link to the limits goes only with the words about the limit of ChatGPT', () => {
  const limit = 'Достигнут лимит подписки ChatGPT';
  for (const text of [limit, `Перевод остановлен: ${limit}`]) assert.equal(chatgptLimit(text, limit), true, text);
  for (const text of [null, undefined, '', 'Claude не ответил']) assert.equal(chatgptLimit(text, limit), false, String(text));
  assert.equal(chatgptLimit('Любой текст', ''), false, 'пока приложение не сказало своих слов');
});
test('a check waits only for another change of the connection, and ChatGPT has nothing to check without a login', () => {
  for (const phase of Object.keys(phases).filter(phase => phase !== 'auth')) {
    for (const provider of ['chatgpt', 'antigravity', 'claude']) assert.equal(canCheckNow(provider, account({ phase })), true, `${provider}: ${phase}`);
  }
  assert.equal(canCheckNow('claude', account({ phase: 'auth', authPending: true })), false);
  assert.equal(canCheckNow('claude', account({ loading: true })), false);
  for (const provider of ['antigravity', 'claude']) assert.equal(canCheckNow(provider, account({ phase: 'signedOut', connected: false })), true, 'вход мог быть выполнен в другой программе');
  assert.equal(canCheckNow('chatgpt', account({ phase: 'signedOut', connected: false })), false);
});
