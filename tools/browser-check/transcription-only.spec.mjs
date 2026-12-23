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
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const button = page => page.getByRole('button', { name: /^Кто отвечает:/ });
const list = page => page.getByRole('listbox', { name: 'Кто отвечает', exact: true });
const answer = page => page.getByRole('region', { name: 'Ответ', exact: true });
const models = page => page.getByRole('dialog', { name: 'Модели', exact: true });
const habit = page => page.evaluate(() => localStorage.getItem('wwt.answer-folded'));
async function choose(page, name) {
  await button(page).click();
  await list(page).getByRole('option', { name, exact: true }).click();
  await expect(list(page)).toHaveCount(0);
}
const nobody = page => choose(page, 'Никто, только расшифровка');
async function createRoom(page) {
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
}
/** A room in which Antigravity answers. */
async function readyRoom(page) { await createRoom(page); await harness(page, 'readyProviders'); }

test('a new person transcribes without choosing a model', async ({ page }) => {
  await harness(page, 'firstRun');
  await createRoom(page);
  await expect(button(page)).toHaveText('Только расшифровка');
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeVisible();
  await harness(page, 'speech', 'system', 'Первая фраза нового человека.');
  await expect(page.getByRole('log')).toContainText('Первая фраза нового человека.');
  await expect(page.locator('body')).not.toContainText(/нужен вход/i);
  await expect(page.getByRole('alert')).toHaveCount(0);
  // Nothing was asked of any service, and none of them was looked at.
  expect((await inspect(page)).calls.map(call => call.command)).toEqual(['create_room', 'start_listening']);
});

test('nobody folds the answer panel and gives the habit back', async ({ page }) => {
  await readyRoom(page);
  await harness(page, 'speech', 'system', 'Вопрос к модели.');
  await answer(page).getByRole('button', { name: /^Получить ответ/ }).click();
  await expect(answer(page)).toContainText('контекст разговоров');
  const show = answer(page).getByRole('button', { name: 'Показать ответ', exact: true });
  const hide = answer(page).getByRole('button', { name: 'Свернуть ответ', exact: true });
  // The panel was open, and nobody touched it: no habit is kept yet.
  await expect(hide).toBeVisible();
  const before = await habit(page);
  await nobody(page);
  await expect(show).toBeVisible();
  await expect(answer(page).getByRole('button', { name: /^Получить ответ/ })).toHaveCount(0);
  await show.click();
  await expect(answer(page)).toContainText('Модель не выбрана. Расшифровка работает и без неё');
  await expect(answer(page)).toContainText('контекст разговоров');
  await expect(answer(page).getByRole('button', { name: /^Получить ответ|^Подробно/ })).toHaveCount(0);
  expect(await habit(page)).toBe(before);
  // The button leads to the window, where the sign-in is too.
  await answer(page).getByRole('button', { name: 'Выбрать модель', exact: true }).click();
  await expect(models(page).getByRole('radio', { checked: true })).toHaveAccessibleName('Никто, только расшифровка');
  await expect(models(page).getByRole('button', { expanded: true })).toHaveCount(0);
  await models(page).getByRole('radio', { name: 'Claude Code', exact: true }).click();
  await models(page).getByRole('button', { name: 'Закрыть модели', exact: true }).click();
  await expect(hide).toBeVisible();
  await expect(answer(page).getByRole('button', { name: /^Получить ответ/ })).toBeEnabled();
  // The habit of a folded panel comes back too, even if the panel was opened meanwhile.
  await hide.click();
  await expect.poll(() => habit(page)).toBe('1');
  await nobody(page);
  await expect(show).toBeVisible();
  await show.click();
  await expect(hide).toBeVisible();
  expect(await habit(page)).toBe('1');
  await choose(page, 'Gemini — пример');
  await expect(show).toBeVisible();
  expect(await habit(page)).toBe('1');
  // Opened for a while, it is folded again at the next choice of nobody.
  await nobody(page);
  await expect(show).toBeVisible();
});

test('an empty answer panel says that no model is chosen', async ({ page }) => {
  await harness(page, 'firstRun'); await createRoom(page);
  await answer(page).getByRole('button', { name: 'Показать ответ', exact: true }).click();
  await expect(answer(page).getByRole('heading', { name: 'Модель не выбрана', exact: true })).toBeVisible();
  await expect(answer(page)).toContainText('Расшифровка работает и без неё');
  await expect(answer(page).getByRole('button', { name: 'Выбрать модель', exact: true })).toBeEnabled();
});

test('the answer panel names what the chosen service lacks', async ({ page }) => {
  await readyRoom(page);
  await choose(page, 'Claude — пример');
  await harness(page, 'forcePhase', 'claude', 'signedOut', 'Claude Code больше не принимает вход');
  await expect(answer(page).getByRole('heading', { name: 'Claude Code: нужен вход', exact: true })).toBeVisible();
  await expect(answer(page)).toContainText('Claude Code больше не принимает вход');
  await harness(page, 'forcePhase', 'claude', 'signedOut');
  await expect(answer(page)).toContainText('Расшифровка работает и без этого');
  await answer(page).getByRole('button', { name: 'Открыть модели', exact: true }).click();
  await expect(models(page).getByRole('button', { expanded: true })).toHaveAccessibleName('Подробнее: Claude Code');
  await models(page).getByRole('button', { name: 'Закрыть модели', exact: true }).click();
  // An answer that is already there stays, and the reason stands in one line above the button.
  await harness(page, 'forcePhase', 'claude', 'working');
  await harness(page, 'speech', 'system', 'Вопрос к модели.');
  await answer(page).getByRole('button', { name: /^Получить ответ/ }).click();
  await expect(answer(page)).toContainText('контекст разговоров');
  await harness(page, 'forcePhase', 'claude', 'limits');
  await expect(answer(page)).toContainText('контекст разговоров');
  await expect(answer(page).getByText('Claude Code: осталось проверить доплату. Расшифровка работает и без этого.', { exact: true })).toBeVisible();
  await page.getByRole('tab', { name: 'Итог', exact: true }).click();
  await expect(page.getByText('Claude Code: осталось проверить доплату. Открой «Модели», чтобы подвести итог.', { exact: true })).toBeVisible();
});

test('translation keeps its setting and waits for a model', async ({ page }) => {
  await readyRoom(page);
  const translate = page.getByRole('group', { name: 'Язык и перевод комнаты', exact: true }).getByRole('checkbox');
  await translate.check();
  await harness(page, 'translationState', { working: true, missed: 2 });
  await expect(page.getByText('Без перевода: 2', { exact: true })).toBeVisible();
  await nobody(page);
  await expect(translate).toHaveAccessibleName('Перевод: нужна модель');
  await expect(translate).toBeChecked();
  await expect(translate).toBeDisabled();
  await expect(page.getByText('Без перевода: 2', { exact: true })).toHaveCount(0);
  await expect(page.getByText('Перевожу…', { exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Перевести', exact: true })).toHaveCount(0);
  // The language of the room is chosen as before.
  await expect(page.getByRole('combobox', { name: 'Язык речи', exact: true })).toBeEnabled();
  await choose(page, 'Claude — пример');
  await expect(translate).toHaveAccessibleName('Переводить на английский');
  await expect(translate).toBeChecked();
  await expect(translate).toBeEnabled();
  await expect(page.getByText('Без перевода: 2', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Перевести', exact: true })).toBeEnabled();
  expect(await calls(page, 'set_room_translation')).toHaveLength(1);
});

test('a summary says that only transcription is chosen', async ({ page }) => {
  await harness(page, 'firstRun'); await createRoom(page);
  await page.getByRole('tab', { name: 'Итог', exact: true }).click();
  const summarize = page.getByRole('button', { name: 'Подвести итог', exact: true });
  const reason = page.getByText('Сейчас выбрана только расшифровка. Для итога выбери модель', { exact: false });
  // Also in an empty room: a phrase would not help.
  await expect(reason).toBeVisible(); await expect(summarize).toBeDisabled();
  await harness(page, 'speech', 'system', 'Есть что подытожить.');
  await expect(reason).toBeVisible(); await expect(summarize).toBeDisabled();
  await harness(page, 'readyProviders');
  await choose(page, 'Claude — пример');
  await expect(reason).toHaveCount(0); await expect(summarize).toBeEnabled();
});

test('notes, preparation, screenshots and search work without a model', async ({ page }) => {
  await harness(page, 'firstRun'); await createRoom(page);
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Заметка без модели АЛЬФА.');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('log')).toContainText('Заметка без модели АЛЬФА.');
  await harness(page, 'screenshot');
  await expect(page.getByRole('log')).toContainText('Снимок экрана');
  await page.getByRole('tab', { name: /^Подготовка/ }).click();
  const field = page.getByRole('tabpanel', { name: /^Подготовка/ }).getByRole('textbox').first();
  await field.fill('Подготовка без модели.');
  await page.getByRole('tabpanel', { name: /^Подготовка/ }).getByRole('button', { name: 'Сохранить', exact: true }).click();
  await expect.poll(async () => (await calls(page, 'set_room_prep')).length).toBe(1);
  await page.getByRole('searchbox').fill('альфа');
  await expect(page.getByText('Найдено: 1', { exact: true })).toBeVisible();
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('Ctrl+Enter asks nothing while nobody is chosen', async ({ page }) => {
  await readyRoom(page);
  await harness(page, 'speech', 'system', 'Вопрос к модели.');
  await nobody(page);
  await page.keyboard.press('Control+Enter');
  await page.keyboard.press('Control+Shift+Enter');
  await choose(page, 'Claude — пример');
  expect(await calls(page, 'request_answer')).toEqual([]);
  await page.keyboard.press('Control+Enter');
  await expect.poll(async () => (await calls(page, 'request_answer')).length).toBe(1);
});
