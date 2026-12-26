import test from 'node:test';
import assert from 'node:assert/strict';
import { lossOf, otherTranslator, translatingService, translationRoute, translatorGone } from './translator.ts';

const connections = [{ id: 1, code: 'api-1', name: 'DeepSeek', near: false }, { id: 2, code: 'api-2', name: 'Своя модель', near: true }];
/** `answers`: null is "Никто". `translates`: as in the settings, null is "the one that answers". */
const settings = (answers, translates = null) => ({ provider: answers ?? 'claude', onlyTranscription: answers === null, translationProvider: translates, connections });

test('the service that answers translates until another one is chosen', () => {
  assert.equal(translatingService(settings('claude')), 'claude');
  assert.equal(translatingService(settings('api-1')), 'api-1');
  assert.equal(translatingService(settings(null)), null);
  assert.equal(translatingService(settings('claude', 'api-2')), 'api-2');
  assert.equal(translatingService(settings(null, 'api-2')), 'api-2');
  // The settings of 0.14.0 know nothing of a translator.
  const { translationProvider, ...older } = settings('claude');
  assert.equal(translatingService(older), 'claude');
  assert.equal(translatorGone(older), false);
});

test('once the translator is removed nobody translates until another one is chosen', () => {
  for (const answers of ['claude', null]) {
    assert.equal(translatingService(settings(answers, 'nobody')), null);
    assert.equal(translatorGone(settings(answers, 'nobody')), true);
  }
  assert.deepEqual([settings('claude'), settings(null), settings('claude', 'api-2')].map(translatorGone), [false, false, false]);
});

test('the translator is named only when it is not the one that answers', () => {
  assert.equal(otherTranslator(settings('claude', 'api-2')), 'Своя модель');
  assert.equal(otherTranslator(settings('api-2', 'claude')), 'Claude Code');
  assert.equal(otherTranslator(settings(null, 'chatgpt')), 'ChatGPT');
  for (const same of [settings('claude'), settings('claude', 'claude'), settings(null), settings('claude', 'nobody')]) assert.equal(otherTranslator(same), null);
});

test('the words under the choice say where the phrases and the answers go', () => {
  // The names stand in quotes: without them the sentence would read "уходит в Своя модель".
  const phrases = name => `Когда в комнате включён перевод, в "${name}" уходит каждая новая фраза и до шести предыдущих.`;
  const routes = [
    [settings('claude'), 'Фразы для перевода, ответы, итоги и сжатие уходят в "Claude Code".'],
    [settings('claude', 'claude'), 'Фразы для перевода, ответы, итоги и сжатие уходят в "Claude Code".'],
    [settings('api-2'), 'Фразы для перевода, ответы, итоги и сжатие уходят в "Своя модель".'],
    [settings(null), 'Отвечать некому, поэтому фразы не переводятся.'],
    [settings('claude', 'api-2'), `${phrases('Своя модель')} Ответы, итоги и сжатие - в "Claude Code".`],
    [settings('api-2', 'claude'), `${phrases('Claude Code')} Ответы, итоги и сжатие - в "Своя модель".`],
    [settings(null, 'api-2'), `${phrases('Своя модель')} Отвечать некому.`],
    [settings('claude', 'nobody'), 'Сервис, который переводил, отключён. Фразы не переводятся, пока не выбран другой.'],
    [settings(null, 'nobody'), 'Сервис, который переводил, отключён. Фразы не переводятся, пока не выбран другой.'],
  ];
  for (const [given, words] of routes) assert.equal(translationRoute(given), words);
});

test('the words warn of the price only by a paid key that was chosen to translate', () => {
  const price = 'Запросы могут быть платными: за час разговора их несколько сотен.';
  for (const paid of [settings('claude', 'api-1'), settings(null, 'api-1'), settings('api-1', 'api-1')]) assert.ok(translationRoute(paid).endsWith(` ${price}`));
  // At home, by a subscription, by the service that answers anyway.
  for (const free of [settings('claude', 'api-2'), settings('api-1', 'claude'), settings('api-1')]) assert.ok(!translationRoute(free).includes(price));
});

test('before a connection is removed the question says what stops with it', () => {
  const losses = [
    [settings('api-1'), 'Отвечать будет некому: останется только расшифровка.'],
    [settings('api-1', 'api-2'), 'Отвечать будет некому: останутся расшифровка и перевод.'],
    [settings('claude', 'api-1'), 'Переводить фразы будет некому, пока не выбран другой сервис.'],
    [settings(null, 'api-1'), 'Переводить фразы будет некому, пока не выбран другой сервис.'],
    [settings('api-1', 'api-1'), 'Отвечать и переводить будет некому: останется только расшифровка.'],
    // The translator was removed before.
    [settings('api-1', 'nobody'), 'Отвечать будет некому: останется только расшифровка.'],
    [settings('claude'), ''],
    [settings(null), ''],
    [settings('claude', 'api-2'), ''],
  ];
  for (const [given, words] of losses) assert.equal(lossOf(given, 'api-1'), words);
});
