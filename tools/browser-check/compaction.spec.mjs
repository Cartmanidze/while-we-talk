import { test, expect } from '@playwright/test';

const outside = new WeakMap();
test.beforeEach(async ({ page }) => {
  const requests = []; outside.set(page, requests);
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.hostname === '127.0.0.1') return route.continue();
    requests.push(url.origin); return route.abort();
  });
  await page.goto('/tools/browser-check/harness.html');
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const footer = page => page.locator('.context-footer span');

test('background compression shows under the conversation and does not hold the answer', async ({ page }) => {
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await harness(page, 'speech', 'system', 'Как вы оцените риски?');
  await harness(page, 'compactionState', 'Сжимаю начало разговора заранее…');
  await expect(footer(page)).toHaveText(['Сжимаю начало разговора заранее…']);

  const answer = page.getByRole('region', { name: 'Ответ', exact: true });
  const button = answer.getByRole('button', { name: /^Получить ответ/ });
  await expect(button).toBeEnabled();
  await button.click();
  // The answer of the test environment takes 450 ms: both lines are checked at once.
  await expect(footer(page)).toHaveText(['Собираю реплики для ответа…', 'Сжимаю начало разговора заранее…']);
  expect(await calls(page, 'request_answer')).toHaveLength(1);
});

test('a stopped compression shows its reason until it is cleared', async ({ page }) => {
  await harness(page, 'compactionState', 'Сжатие заранее остановлено: достигнут лимит подписки');
  await expect(footer(page)).toHaveText(['Сжатие заранее остановлено: достигнут лимит подписки']);
  await expect(page.getByText('Реплики сохраняются на этом компьютере', { exact: true })).toHaveCount(0);

  await harness(page, 'compactionState', null);
  await expect(footer(page)).toHaveText(['Реплики сохраняются на этом компьютере']);
});
