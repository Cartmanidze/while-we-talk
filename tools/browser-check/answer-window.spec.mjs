import { test, expect } from '@playwright/test';

test.beforeEach(async ({ page }) => {
  await page.route('**/*', route => new URL(route.request().url()).hostname === '127.0.0.1' ? route.continue() : route.abort());
});
const inspect = page => page.evaluate(() => window.__SOBESEDNIK_TEST__.inspect());
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const act = (page, name, ...args) => page.evaluate(([name, args]) => window.__SOBESEDNIK_TEST__[name](...args), [name, args]);

/** The main window with a room and a phrase in it: an answer can be asked for. */
async function mainWindow(page) {
  await page.goto('/tools/browser-check/harness.html');
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
  await act(page, 'speech', 'system', 'Что мы решили по срокам?');
  await expect(panel(page).getByRole('button', { name: /^Получить ответ/ })).toBeEnabled();
}
const panel = page => page.getByRole('region', { name: 'Ответ', exact: true });
const settings = page => page.getByRole('dialog', { name: 'Настройки', exact: true });
const oneKey = page => settings(page).getByRole('checkbox', { name: /^Отвечать по одной клавише/ });

/** The window with the answer on its own, with the same room. */
async function answerWindow(page, size = { width: 400, height: 460 }) {
  await page.setViewportSize(size);
  await page.goto('/tools/browser-check/harness.html?window=answer');
  await act(page, 'seedLong', 3);
  await expect(page.getByRole('button', { name: /^Ответ/ })).toBeEnabled();
}
const LONG = Array.from({ length: 30 }, (_, line) => `Строка ${line + 1}: сроки остаются прежними.`).join('\n\n');

test('Ctrl on its own asks for a fast answer, Alt for a detailed one', async ({ page }) => {
  await mainWindow(page);
  await page.keyboard.press('Control');
  await expect.poll(() => calls(page, 'request_answer')).toEqual([{ detailed: false }]);
  await expect(panel(page).getByRole('button', { name: /^Получить ответ/ })).toBeEnabled();
  await page.keyboard.press('Alt');
  await expect.poll(() => calls(page, 'request_answer')).toEqual([{ detailed: false }, { detailed: true }]);
});

test('the keys work in the note as well and leave its text alone', async ({ page }) => {
  await mainWindow(page);
  const note = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await note.fill('Черновик');
  await note.press('Control');
  await expect.poll(async () => (await calls(page, 'request_answer')).length).toBe(1);
  await expect(note).toHaveValue('Черновик');
});

test('combinations, clicks and the wheel are not a key on its own', async ({ page }) => {
  await mainWindow(page);
  await page.keyboard.press('Control+c');
  await page.keyboard.press('Alt+Shift');
  await page.keyboard.down('Control'); await page.getByRole('tab', { name: 'Итог', exact: true }).click(); await page.keyboard.up('Control');
  await page.keyboard.down('Control'); await page.mouse.wheel(0, 100); await page.keyboard.up('Control');
  await page.keyboard.down('Alt'); await page.waitForTimeout(600); await page.keyboard.up('Alt');
  expect(await calls(page, 'request_answer')).toEqual([]);
});

test('over an open window of the app the keys are silent', async ({ page }) => {
  await mainWindow(page);
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await expect(settings(page)).toBeVisible();
  await page.keyboard.press('Control'); await page.keyboard.press('Alt');
  expect(await calls(page, 'request_answer')).toEqual([]);
});

test('the keys can be switched off, and the hints follow', async ({ page }) => {
  await mainWindow(page);
  const fast = panel(page).getByRole('button', { name: /^Получить ответ/ });
  const detailed = panel(page).getByRole('button', { name: /^Подробно/ });
  await expect(fast.locator('kbd')).toHaveText('Ctrl'); await expect(detailed.locator('kbd')).toHaveText('Alt');
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await expect(oneKey(page)).toBeChecked();
  await expect(settings(page)).toContainText('Нажатия не записываются');
  await oneKey(page).click();
  await expect(oneKey(page)).not.toBeChecked();
  expect(await calls(page, 'set_lone_keys')).toEqual([{ enabled: false }]);
  await settings(page).getByRole('button', { name: 'Закрыть настройки', exact: true }).click();
  await expect(fast.locator('kbd')).toHaveText('Ctrl ↵'); await expect(detailed.locator('kbd')).toHaveCount(0);
  await page.keyboard.press('Control'); await page.keyboard.press('Alt');
  expect(await calls(page, 'request_answer')).toEqual([]);
  // The combinations stay.
  await page.keyboard.press('Control+Enter');
  await expect.poll(() => calls(page, 'request_answer')).toEqual([{ detailed: false }]);
});

test('the list of keys names the two keys while they are on, and Linux keeps them to the windows of the app', async ({ page }) => {
  await mainWindow(page);
  const list = page.getByRole('dialog', { name: 'Горячие клавиши', exact: true });
  await page.keyboard.press('F1');
  await expect(list).toContainText('Ctrl Быстрый ответ', { useInnerText: true });
  await expect(list).toContainText('Alt Подробный ответ', { useInnerText: true });
  await expect(list).toContainText('в любой программе');
  await act(page, 'platform', 'linux');
  await expect(list).not.toContainText('в любой программе');
  await list.getByRole('button', { name: 'Закрыть горячие клавиши', exact: true }).click();
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await expect(settings(page)).toContainText('Клавиши работают в окнах приложения');
  await oneKey(page).click();
  await settings(page).getByRole('button', { name: 'Горячие клавиши', exact: true }).click();
  await expect(list).toBeVisible();
  await expect(list).not.toContainText('Одна клавиша');
});

test('the answer goes into its own window and leaves a strip that an answer does not unfold', async ({ page }) => {
  await mainWindow(page);
  await panel(page).getByRole('button', { name: 'Вынести на экран', exact: true }).click();
  const back = panel(page).getByRole('button', { name: 'Вернуть ответ', exact: true });
  await expect(back).toBeFocused();
  expect(await calls(page, 'set_answer_out')).toEqual([{ out: true }]);
  await expect(panel(page).getByRole('button', { name: 'Показать ответ', exact: true })).toHaveCount(0);
  await panel(page).getByRole('button', { name: 'Получить ответ', exact: true }).click();
  await expect.poll(async () => (await inspect(page)).state.answer.text).not.toBe('');
  await expect(back).toBeVisible();
  await expect(panel(page).getByRole('button', { name: /^Подробно/ })).toHaveCount(0);
  await back.click();
  expect(await calls(page, 'set_answer_out')).toEqual([{ out: true }, { out: false }]);
  await expect(panel(page).getByRole('button', { name: /^Подробно/ })).toBeVisible();
  await expect(panel(page)).toContainText('Комнаты разделяют контекст разговоров');
});

test('a panel folded by habit opens when the answer is called back, and only then', async ({ page }) => {
  await mainWindow(page);
  const fold = panel(page).getByRole('button', { name: 'Свернуть ответ', exact: true });
  const show = panel(page).getByRole('button', { name: 'Показать ответ', exact: true });
  await fold.click();
  // Ctrl in another program has opened the window.
  await act(page, 'answerOut', true);
  await panel(page).getByRole('button', { name: 'Получить ответ', exact: true }).click();
  await expect.poll(async () => (await inspect(page)).state.answer.text).not.toBe('');
  // Its cross has closed it: the habit is as it was, whatever has been answered meanwhile.
  await act(page, 'answerOut', false);
  await expect(show).toBeVisible();
  await act(page, 'answerOut', true);
  await panel(page).getByRole('button', { name: 'Вернуть ответ', exact: true }).click();
  await expect(fold).toBeVisible();
  await expect(panel(page)).toContainText('Комнаты разделяют контекст разговоров');
});

test('an answer that is being written comes back into sight', async ({ page }) => {
  await mainWindow(page);
  await act(page, 'delayAnswer', 60000);
  await panel(page).getByRole('button', { name: 'Свернуть ответ', exact: true }).click();
  await act(page, 'answerOut', true);
  await page.keyboard.press('Control');
  await expect.poll(async () => (await inspect(page)).state.busy).toBe(true);
  await act(page, 'answerOut', false);
  await expect(panel(page).getByRole('heading', { name: 'Готовлю ответ…' })).toBeVisible();
});

test('a window that did not open leaves the answer in its place and says why', async ({ page }) => {
  await mainWindow(page);
  await act(page, 'failNext', 'set_answer_out', 'Windows не подтвердила запрошенный вид окна');
  await panel(page).getByRole('button', { name: 'Вынести на экран', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('Windows не подтвердила запрошенный вид окна');
  await expect(panel(page).getByRole('button', { name: /^Подробно/ })).toBeVisible();
});

test('the window with the answer opens the models in the main one, once for each request', async ({ page }) => {
  await mainWindow(page);
  const models = page.getByRole('dialog', { name: 'Модели', exact: true });
  await act(page, 'modelsRequest');
  await expect(models).toBeVisible();
  await models.getByRole('button', { name: 'Закрыть модели', exact: true }).click();
  await act(page, 'setSummary', 'Обычное обновление с тем же запросом.');
  await expect(models).not.toBeVisible();
  await act(page, 'modelsRequest');
  await expect(models).toBeVisible();
});

test('nothing in the window with the answer is drawn by Windows beside it', async ({ page }) => {
  await answerWindow(page);
  await act(page, 'putAnswer', 'Смотри [план](https://example.com/plan) и ![схему](https://example.com/scheme.png).\n\n```\ncargo test\n```');
  await expect(page.getByRole('link', { name: 'план' })).toBeVisible();
  // A tooltip, a list, the menu of the right button and a dragged text are windows of their own: capture shows them.
  await expect(page.locator('[title], select, input, textarea')).toHaveCount(0);
  const refused = type => page.getByRole('link', { name: 'план' }).evaluate((link, type) => !link.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true })), type);
  expect([await refused('contextmenu'), await refused('dragstart')]).toEqual([true, true]);
  // So are the search and the printing of the browser.
  const stopped = (code, more = {}) => page.evaluate(([code, more]) => !document.body.dispatchEvent(new KeyboardEvent('keydown', { code, bubbles: true, cancelable: true, ...more })), [code, more]);
  for (const code of ['KeyF', 'KeyP', 'KeyR', 'KeyG']) expect(await stopped(code, { ctrlKey: true }), code).toBe(true);
  for (const code of ['F3', 'F5', 'F7']) expect(await stopped(code), code).toBe(true);
  for (const [code, more] of [['KeyC', { ctrlKey: true }], ['KeyA', { ctrlKey: true }], ['F4', { altKey: true }], ['ArrowDown', {}]]) expect(await stopped(code, more), code).toBe(false);
});

test('the bar moves the window, and its two buttons do not', async ({ page }) => {
  await answerWindow(page);
  await act(page, 'putAnswer', 'Ответ для копирования');
  const bar = page.locator('.answer-window-bar');
  await expect(bar).toHaveAttribute('data-tauri-drag-region', 'deep');
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await bar.getByRole('button', { name: 'Скопировать ответ', exact: true }).click();
  await expect(bar.getByRole('button', { name: 'Ответ скопирован', exact: true })).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('Ответ для копирования');
  await bar.getByRole('button', { name: 'Вернуть ответ в главное окно', exact: true }).click();
  expect(await calls(page, 'set_answer_out')).toEqual([{ out: false }]);
});

test('the window asks for both answers with its buttons and with the keys', async ({ page }) => {
  await answerWindow(page);
  const [fast, detailed] = [page.getByRole('button', { name: /^Ответ/ }), page.getByRole('button', { name: /^Подробно/ })];
  await expect(fast.locator('kbd')).toHaveText('Ctrl'); await expect(detailed.locator('kbd')).toHaveText('Alt');
  const asks = [() => fast.click(), () => detailed.click(), () => page.keyboard.press('Control'), () => page.keyboard.press('Alt'), () => page.keyboard.press('Control+Enter'), () => page.keyboard.press('Control+Shift+Enter')];
  for (const [index, ask] of asks.entries()) {
    await expect(fast).toBeEnabled();
    await ask();
    await expect.poll(async () => (await calls(page, 'request_answer')).length).toBe(index + 1);
  }
  expect((await calls(page, 'request_answer')).map(call => call.detailed)).toEqual([false, true, false, true, false, true]);
});

test('an answer on its way can be stopped, and its end stays in sight', async ({ page }) => {
  await answerWindow(page, { width: 400, height: 300 });
  await act(page, 'delayAnswer', 60000);
  await page.keyboard.press('Control');
  await expect(page.getByRole('heading', { name: 'Готовлю ответ…' })).toBeVisible();
  await page.getByRole('button', { name: 'Остановить', exact: true }).click();
  expect(await calls(page, 'cancel_answer')).toHaveLength(1);
  await act(page, 'putAnswer', LONG);
  await expect(page.getByText('Строка 30: сроки остаются прежними.')).toBeInViewport();
});

test('an answer says under itself what its model did not see, in both windows', async ({ page }) => {
  const unseen = 'Модель не видела часть разговора с 17:05 до 17:31: весь он не поместился.';
  const note = page.locator('.answer-left-out');
  for (const open of [mainWindow, answerWindow]) {
    await open(page);
    await act(page, 'putAnswer', LONG, unseen);
    await expect(note).toHaveText(unseen);
    await expect(note).toBeInViewport();
    // It is about this answer, so it stays when there is nobody to ask for the next one.
    await act(page, 'disconnectProviders');
    await expect(page.getByRole('button', { name: /^Открыть модели/ })).toBeVisible();
    await expect(note).toHaveText(unseen);
    // The next answer saw everything.
    await act(page, 'putAnswer', LONG);
    await expect(note).toHaveCount(0);
  }
});

test('without a model the window says so and leads to the models', async ({ page }) => {
  await answerWindow(page);
  await act(page, 'chooseNobody');
  await expect(page.getByRole('heading', { name: 'Модель не выбрана' })).toBeVisible();
  await page.getByRole('button', { name: 'Выбрать модель', exact: true }).click();
  expect(await calls(page, 'show_models')).toHaveLength(1);
  await page.keyboard.press('Control');
  expect(await calls(page, 'request_answer')).toEqual([]);
  // With an answer on the screen the reason stands beside the button.
  await act(page, 'putAnswer', 'Прежний ответ');
  await expect(page.locator('.answer-window-actions')).toContainText('Модель не выбрана.');
});

test('the window says why there can be no answer yet, and shows an error', async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 460 });
  await page.goto('/tools/browser-check/harness.html?window=answer');
  await expect(page.getByRole('status')).toHaveText('Сначала открой комнату.');
  await act(page, 'seedLong', 3);
  await act(page, 'failNext', 'request_answer', 'Нет связи с сервисом');
  await page.keyboard.press('Control');
  await expect(page.getByRole('alert')).toContainText('Нет связи с сервисом');
  await page.getByRole('button', { name: 'Закрыть сообщение об ошибке', exact: true }).click();
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('the buttons stand under the text of a tall window and beside the text of a wide one', async ({ page }) => {
  await answerWindow(page);
  await act(page, 'putAnswer', LONG);
  const boxes = async () => Promise.all([page.locator('.answer-scroll'), page.getByRole('button', { name: /^Ответ/ }), page.getByRole('button', { name: /^Подробно/ })].map(part => part.boundingBox()));
  for (const [width, height] of [[400, 460], [300, 700], [260, 150], [320, 240]]) {
    await page.setViewportSize({ width, height });
    const [text, fast, detailed] = await boxes();
    expect(fast.y, `${width}x${height}`).toBeGreaterThanOrEqual(text.y + text.height);
    expect(text.height, `${width}x${height}`).toBeGreaterThan(40);
    for (const button of [fast, detailed]) expect(button.y + button.height, `${width}x${height}`).toBeLessThanOrEqual(height);
  }
  for (const [width, height] of [[900, 180], [1400, 150], [640, 300]]) {
    await page.setViewportSize({ width, height });
    const [text, fast, detailed] = await boxes();
    expect(fast.x, `${width}x${height}`).toBeGreaterThanOrEqual(text.x + text.width);
    expect(text.width, `${width}x${height}`).toBeGreaterThan(width * 0.6);
    for (const button of [fast, detailed]) expect(button.y + button.height, `${width}x${height}`).toBeLessThanOrEqual(height);
  }
  // Nothing hangs out of the smallest window the app allows.
  await page.setViewportSize({ width: 260, height: 150 });
  expect(await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.scrollHeight])).toEqual([260, 150]);
});
