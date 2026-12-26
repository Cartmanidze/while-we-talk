import { test, expect } from '@playwright/test';

const outside = new WeakMap();
test.beforeEach(async ({ page }) => {
  const requests = []; outside.set(page, requests);
  page.on('pageerror', error => requests.push(String(error)));
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.hostname === '127.0.0.1') return route.continue();
    requests.push(url.origin); return route.abort();
  });
  await page.goto('/tools/browser-check/harness.html');
  // Antigravity answers, and a model of this computer is connected.
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
  await harness(page, 'readyProviders');
  await harness(page, 'putConnection', 'ollama');
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const settings = async page => (await inspect(page)).state.settings;
const models = page => page.getByRole('dialog', { name: 'Модели', exact: true });
const translator = page => models(page).getByRole('combobox', { name: 'Кто переводит', exact: true });
const circle = (page, name) => models(page).getByRole('radio', { name, exact: true });
const button = (where, name) => where.getByRole('button', { name, exact: true });
const bar = page => page.getByRole('group', { name: 'Язык и перевод комнаты', exact: true });
const translate = page => bar(page).getByRole('checkbox');
const SAME = 'Тот же, кто отвечает';
const phrasesTo = name => `Когда в комнате включён перевод, в "${name}" уходит каждая новая фраза и до шести предыдущих.`;
async function openModels(page) {
  await button(page.getByRole('complementary', { name: 'Комнаты', exact: true }), 'Модели').click();
  await expect(models(page)).toBeVisible();
}
const closeModels = page => button(models(page), 'Закрыть модели').click();
const isOpen = page => translator(page).evaluate(list => list.matches(':open'));
/** Opens the list by a key, goes along it and takes the marked service. */
async function chooseByKeys(page, ...keys) {
  await page.keyboard.press('ArrowDown');
  await expect.poll(() => isOpen(page), { message: 'an arrow opens the list' }).toBe(true);
  for (const key of keys) await page.keyboard.press(key);
  await page.keyboard.press('Enter');
}
/** Chooses who translates in the window and closes it. */
async function chooseTranslator(page, name) {
  await openModels(page);
  await translator(page).selectOption({ label: name });
  await expect(translator(page).locator('option:checked')).toHaveText(name);
  await closeModels(page);
}

test('another service translates, and the person sees where the talk goes', async ({ page }) => {
  await openModels(page);
  await expect(translator(page).locator('option')).toHaveText([SAME, 'Claude Code', 'ChatGPT', 'Antigravity', 'Ollama']);
  await expect(translator(page).locator('option:checked')).toHaveText(SAME);
  await expect(models(page)).toContainText('Фразы для перевода, ответы, итоги и сжатие уходят в "Antigravity".');
  await translator(page).selectOption({ label: 'Ollama' });
  await expect(models(page)).toContainText(`${phrasesTo('Ollama')} Ответы, итоги и сжатие - в "Antigravity".`);
  expect(await calls(page, 'choose_translator')).toEqual([{ provider: 'api-1' }]);
  // Who answers has not changed.
  await expect(circle(page, 'Antigravity')).toBeChecked();
  expect(await calls(page, 'choose_service')).toEqual([]);
  await closeModels(page);
  await expect(page.getByRole('button', { name: /^Кто отвечает:/ })).toContainText('Antigravity');
  await expect(translate(page)).toHaveAccessibleName('Переводить на английский · Ollama');
  // Who answers changes, the translator stays.
  await openModels(page);
  await circle(page, 'Claude Code').check();
  await expect(models(page)).toContainText(`${phrasesTo('Ollama')} Ответы, итоги и сжатие - в "Claude Code".`);
  await translator(page).selectOption({ label: SAME });
  await expect(models(page)).toContainText('Фразы для перевода, ответы, итоги и сжатие уходят в "Claude Code".');
  expect(await calls(page, 'choose_translator')).toEqual([{ provider: 'api-1' }, { provider: null }]);
  await closeModels(page);
  await expect(translate(page)).toHaveAccessibleName('Переводить на английский');
});

test('the translator is chosen while a talk is heard and an answer is written', async ({ page }) => {
  await button(page, 'Начать расшифровку').click();
  await harness(page, 'speech', 'system', 'Вопрос к модели.');
  await harness(page, 'delayAnswer', 60_000);
  await page.getByRole('region', { name: 'Ответ', exact: true }).getByRole('button', { name: /^Получить ответ/ }).click();
  await openModels(page);
  await expect(circle(page, 'Claude Code')).toBeDisabled();
  await translator(page).selectOption({ label: 'Ollama' });
  await expect.poll(async () => (await settings(page)).translationProvider).toBe('api-1');
  const { state } = await inspect(page);
  expect([state.busy, state.listening]).toEqual([true, true]);
});

test('the keyboard stays in the list while a choice is being saved', async ({ page }) => {
  // Long enough for a look at the wait on a busy computer.
  await harness(page, 'delayCommand', 'choose_translator', 'claude', 1500);
  await openModels(page);
  await translator(page).focus();
  await chooseByKeys(page, 'ArrowDown');
  expect(await calls(page, 'choose_translator')).toEqual([{ provider: 'claude' }]);
  await expect(translator(page)).toHaveAttribute('aria-disabled', 'true');
  await expect(translator(page)).toBeFocused();
  await expect(translator(page).locator('option:checked')).toHaveText('Claude Code');
  await expect(translator(page)).not.toHaveAttribute('aria-disabled', 'true');
  await expect(translator(page)).toBeFocused();
  await chooseByKeys(page, 'ArrowDown');
  await expect.poll(() => calls(page, 'choose_translator')).toEqual([{ provider: 'claude' }, { provider: 'chatgpt' }]);
});

// Each choice hands the phrases of the talk over at once, and a service on the way to the wanted one may be a paid one.
test('a key opens the closed list, and no service gets the phrases on the way to another', async ({ page }) => {
  await openModels(page);
  await translator(page).selectOption({ label: 'ChatGPT' });
  await expect.poll(() => calls(page, 'choose_translator')).toEqual([{ provider: 'chatgpt' }]);
  await translator(page).focus();
  for (const key of ['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End', 'o']) {
    await page.keyboard.press(key);
    await expect.poll(() => isOpen(page), { message: `${key} opens the list` }).toBe(true);
    // Nothing is marked in it yet, so it closes with the same service.
    await page.keyboard.press('Escape');
    await expect.poll(() => isOpen(page), { message: `the list is closed after ${key}` }).toBe(false);
    await expect(translator(page), key).toBeFocused();
  }
  expect(await calls(page, 'choose_translator')).toEqual([{ provider: 'chatgpt' }]);
  // Antigravity is passed by.
  await chooseByKeys(page, 'ArrowDown', 'ArrowDown');
  await expect.poll(() => calls(page, 'choose_translator')).toEqual([{ provider: 'chatgpt' }, { provider: 'api-1' }]);
  await expect(translator(page).locator('option:checked')).toHaveText('Ollama');
});

test('a choice that was not saved is told, and the list stays as it was', async ({ page }) => {
  await openModels(page);
  await harness(page, 'failNext', 'choose_translator');
  await translator(page).selectOption({ label: 'Ollama' });
  await expect(models(page).getByRole('alert')).toContainText('Тест: операция не удалась');
  await expect(translator(page).locator('option:checked')).toHaveText(SAME);
});

test('a translator of its own works while nobody answers', async ({ page }) => {
  await chooseTranslator(page, 'Ollama');
  await harness(page, 'chooseNobody');
  await expect(translate(page)).toHaveAccessibleName('Переводить на английский · Ollama');
  await translate(page).check();
  await harness(page, 'translationState', { working: true });
  await expect(bar(page)).toContainText('Перевожу…');
  await openModels(page);
  await expect(models(page)).toContainText(`${phrasesTo('Ollama')} Отвечать некому.`);
  // Without a translator of its own the room waits for a model, as before.
  await translator(page).selectOption({ label: SAME });
  await expect(models(page)).toContainText('Отвечать некому, поэтому фразы не переводятся.');
  await closeModels(page);
  await expect(translate(page)).toHaveAccessibleName('Перевод: нужна модель');
  await expect(translate(page)).toBeDisabled();
  await expect(translate(page)).toBeChecked();
  await expect(bar(page).getByRole('button')).toHaveCount(0);
});

test('once the translator is removed the person chooses another one', async ({ page }) => {
  await chooseTranslator(page, 'Ollama');
  await translate(page).check();
  await harness(page, 'translationState', { missed: 2 });
  await openModels(page);
  await button(models(page), 'Подробнее: Ollama').click();
  await button(models(page), 'Отключить').click();
  const question = models(page).getByRole('group', { name: 'Отключить "Ollama"?', exact: true });
  await expect(question).toContainText('Приложение забудет это подключение. Переводить фразы будет некому, пока не выбран другой сервис.');
  await button(question, 'Отключить').click();
  await expect(translator(page).locator('option:checked')).toHaveText('Выбери, кто переводит');
  await expect(models(page)).toContainText('Сервис, который переводил, отключён. Фразы не переводятся, пока не выбран другой.');
  await expect(circle(page, 'Antigravity')).toBeChecked();
  await closeModels(page);
  await expect(translate(page)).toHaveAccessibleName('Перевод: выбери, кто переводит');
  await expect(translate(page)).toBeDisabled();
  // The room keeps its setting, and nothing in the header promises a translation.
  await expect(translate(page)).toBeChecked();
  await expect(bar(page)).not.toContainText('Без перевода');
  // The button leads to the list itself, also where the window is lower than its content.
  await page.setViewportSize({ width: 900, height: 480 });
  await button(bar(page), 'Открыть модели').click();
  await expect(translator(page)).toBeFocused();
  await expect(translator(page)).toBeInViewport({ ratio: 1 });
  await expect(models(page).getByText('Фразы не переводятся, пока не выбран другой.')).toBeInViewport({ ratio: 1 });
  await translator(page).selectOption({ label: 'Claude Code' });
  await closeModels(page);
  await expect(translate(page)).toHaveAccessibleName('Переводить на английский · Claude Code');
  await expect(translate(page)).toBeEnabled();
  await expect(bar(page)).toContainText('Без перевода: 2');
  await expect(button(bar(page), 'Открыть модели')).toHaveCount(0);
});

test('the header follows the service that translates and not the one that answers', async ({ page }) => {
  await chooseTranslator(page, 'Ollama');
  await translate(page).check();
  await harness(page, 'forcePhase', 'antigravity', 'signedOut');
  await harness(page, 'forcePhase', 'api-1', 'unavailable', 'Нет связи');
  await harness(page, 'translationState', { waiting: 'Перевод ждёт: Ollama не отвечает', missed: 1 });
  await expect(button(bar(page), 'Продолжить')).toBeEnabled();
  await expect(button(bar(page), 'Перевести')).toBeEnabled();
  // A key that is refused waits for the person, although the one that answers is well.
  await harness(page, 'forcePhase', 'antigravity', 'working');
  await harness(page, 'forcePhase', 'api-1', 'signedOut');
  await harness(page, 'translationState', { waiting: 'Перевод ждёт: ключ не принят (Ollama)' });
  await expect(button(bar(page), 'Продолжить')).toHaveCount(0);
  await expect(button(bar(page), 'Перевести')).toBeDisabled();
});

test('a long name of the translator fits the header and the window', async ({ page }) => {
  const name = 'Домашний-сервер-с-очень-длинным-именем-1';
  expect(name).toHaveLength(40);
  await harness(page, 'putConnection', 'deepseek', { name });
  await chooseTranslator(page, name);
  await expect(translate(page)).toHaveAccessibleName(`Переводить на английский · ${name}`);
  await translate(page).check();
  await harness(page, 'translationState', { working: true, missed: 12 });
  /** What reaches out of the element, or of the page. */
  const out = where => where.evaluate(element => {
    const edge = element.getBoundingClientRect();
    return [element, ...element.querySelectorAll(':not(option)')].filter(part => {
      const { left, right } = part.getBoundingClientRect();
      return right > Math.min(edge.right, innerWidth) + 1 || left < edge.left - 1;
    }).map(part => `${part.tagName}.${part.className}`);
  });
  for (const width of [1220, 900, 760, 480]) {
    await page.setViewportSize({ width, height: 700 });
    // The app keeps its window at 900, and below 720 the page itself is cut.
    if (width > 720) expect(await out(bar(page)), `header, ${width}`).toEqual([]);
    await openModels(page);
    await expect(models(page)).toContainText('Запросы могут быть платными: за час разговора их несколько сотен.');
    expect(await out(models(page)), `window, ${width}`).toEqual([]);
    await closeModels(page);
  }
});
