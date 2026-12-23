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
const roomId = async page => (await inspect(page)).state.activeRoomId;
const language = page => page.getByRole('combobox', { name: 'Язык речи', exact: true });
const dialog = page => page.getByRole('dialog', { name: 'Модели', exact: true });
const translationPicker = (page, service) => dialog(page).getByRole('region', { name: service, exact: true }).getByRole('combobox', { name: 'Модель для перевода', exact: true });
/** The window «Модели» with the row of one service open. */
async function openService(page, service) {
  await page.getByRole('button', { name: 'Модели', exact: true }).click();
  await dialog(page).getByRole('button', { name: `Подробнее: ${service}`, exact: true }).click();
}
async function translateRoom(page) {
  await page.getByRole('checkbox', { name: 'Переводить на английский', exact: true }).check();
  await expect.poll(async () => (await inspect(page)).state.roomTranslate).toBe(true);
}

test('the language and translation of a room are set from its header', async ({ page }) => {
  const id = await roomId(page);
  await expect(language(page)).toHaveValue('ru');
  await expect(page.getByRole('checkbox', { name: 'Переводить на английский', exact: true })).not.toBeChecked();
  await language(page).selectOption({ label: 'Английский' });
  await expect.poll(() => calls(page, 'set_room_language')).toEqual([{ roomId: id, language: 'en' }]);
  const translate = page.getByRole('checkbox', { name: 'Переводить на русский', exact: true });
  await expect(translate).not.toBeChecked();
  await translate.check();
  await expect.poll(() => calls(page, 'set_room_translation')).toEqual([{ roomId: id, translate: true }]);
  await expect(translate).toBeChecked();
});

test('the header stays available while listening', async ({ page }) => {
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeVisible();
  await expect(language(page)).toBeEnabled();
  await language(page).selectOption({ label: 'Русский и английский' });
  const translate = page.getByRole('checkbox', { name: 'Переводить на другой язык', exact: true });
  await expect(translate).toBeEnabled();
  await translate.check();
  await expect(translate).toBeChecked();
  const id = await roomId(page);
  expect(await calls(page, 'set_room_language')).toEqual([{ roomId: id, language: 'ru+en' }]);
  expect(await calls(page, 'set_room_translation')).toEqual([{ roomId: id, translate: true }]);
});

test('a translation shows under its phrase in the other language', async ({ page }) => {
  await translateRoom(page);
  await harness(page, 'speech', 'microphone', 'Расскажи про Омск', undefined, 'ru');
  await harness(page, 'speech', 'system', 'Where did you grow up?', undefined, 'en');
  const [russian, english] = (await inspect(page)).rooms[0].entries.map(entry => entry.id);
  await harness(page, 'translateEntry', russian, 'Tell me about Omsk');
  await harness(page, 'translateEntry', english, 'Где ты вырос?');
  const said = page.locator(`[data-entry-id="${russian}"]`);
  await expect(said.locator('p:not(.entry-translation)')).toHaveAttribute('lang', 'ru');
  await expect(said.locator('.entry-translation')).toHaveText('Tell me about Omsk');
  await expect(said.locator('.entry-translation')).toHaveAttribute('lang', 'en');
  const heard = page.locator(`[data-entry-id="${english}"]`);
  await expect(heard.locator('p:not(.entry-translation)')).toHaveAttribute('lang', 'en');
  await expect(heard.locator('.entry-translation')).toHaveText('Где ты вырос?');
  await expect(heard.locator('.entry-translation')).toHaveAttribute('lang', 'ru');
});

test('a stopped translation names the reason and continues only on request', async ({ page }) => {
  await translateRoom(page);
  await harness(page, 'translationState', { stopped: 'Перевод остановлен: Подтверди ограничение расходов ChatGPT', missed: 2 });
  await expect(page.getByText('Перевод остановлен: Подтверди ограничение расходов ChatGPT', { exact: true })).toBeVisible();
  expect(await calls(page, 'continue_translation')).toEqual([]);
  await page.getByRole('button', { name: 'Продолжить', exact: true }).click();
  await expect.poll(() => calls(page, 'continue_translation')).toEqual([{ roomId: await roomId(page) }]);
  await expect(page.getByText('Перевод остановлен: Подтверди ограничение расходов ChatGPT', { exact: true })).toHaveCount(0);
  expect(await calls(page, 'translate_missed')).toEqual([]);
});

test('a translation that waits for a silent service says so and may be tried at once', async ({ page }) => {
  await translateRoom(page);
  await harness(page, 'forcePhase', 'antigravity', 'unavailable', 'Нет связи');
  await harness(page, 'translationState', { working: true, waiting: 'Перевод ждёт: Antigravity не отвечает' });
  const reason = page.getByText('Перевод ждёт: Antigravity не отвечает', { exact: true });
  await expect(reason).toBeVisible();
  // A request that repeats inside is still on its way, but the header says one thing at a time.
  await expect(page.getByText('Перевожу…')).toHaveCount(0);
  await page.getByRole('button', { name: 'Продолжить', exact: true }).click();
  await expect.poll(() => calls(page, 'continue_translation')).toEqual([{ roomId: await roomId(page) }]);
  await expect(reason).toHaveCount(0);
});

test('a translation that waits for the person has no button of its own', async ({ page }) => {
  await translateRoom(page);
  await harness(page, 'forcePhase', 'antigravity', 'signedOut');
  await harness(page, 'translationState', { waiting: 'Перевод ждёт: нужен вход в Antigravity', stopped: 'Перевод остановлен: тест', missed: 2 });
  await expect(page.getByText('Перевод ждёт: нужен вход в Antigravity', { exact: true })).toBeVisible();
  const color = text => page.getByText(text, { exact: true }).evaluate(node => getComputedStyle(node).color);
  const calm = await color('Перевод ждёт: нужен вход в Antigravity');
  await expect(page.getByText('Перевод остановлен: тест')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Продолжить', exact: true })).toHaveCount(0);
  // There is nothing to translate with yet, so the button of the missed phrases waits too.
  await expect(page.getByText('Без перевода: 2', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Перевести', exact: true })).toBeDisabled();
  // Signed in: what stopped the translation before is told again.
  await harness(page, 'translationState', { waiting: null });
  await expect(page.getByRole('button', { name: 'Перевести', exact: true })).toBeEnabled();
  await expect(page.getByText('Перевод остановлен: тест', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Продолжить', exact: true })).toBeEnabled();
  // A wait passes by itself, so it does not look like a refusal.
  expect(await color('Перевод остановлен: тест')).not.toBe(calm);
});

test('the limit of ChatGPT comes with a link to its settings', async ({ page }) => {
  const { limitText } = (await inspect(page)).state;
  await harness(page, 'readyProviders');
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Проверка лимита.');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  const ask = page.getByRole('region', { name: 'Ответ', exact: true }).getByRole('button', { name: /^Получить ответ/ });
  const bar = page.getByRole('alert');
  await harness(page, 'failNext', 'request_answer');
  await ask.click();
  await expect(bar).toContainText('Тест: операция не удалась');
  await expect(bar.getByRole('button')).toHaveCount(1);
  await bar.getByRole('button', { name: 'Закрыть сообщение об ошибке', exact: true }).click();
  await harness(page, 'failNext', 'request_answer', limitText);
  await ask.click();
  await bar.getByRole('button', { name: 'Лимиты ChatGPT', exact: true }).click();
  await expect.poll(() => calls(page, 'open_provider_usage')).toEqual([{ provider: 'chatgpt' }]);
  // Translation stopped for the same reason: the link stands before «Продолжить».
  await translateRoom(page);
  await harness(page, 'translationState', { stopped: `Перевод остановлен: ${limitText}` });
  const buttons = page.getByRole('group', { name: 'Язык и перевод комнаты', exact: true }).getByRole('button');
  await expect(buttons).toHaveText(['Лимиты ChatGPT', 'Продолжить']);
  await buttons.first().click();
  await expect.poll(async () => (await calls(page, 'open_provider_usage')).length).toBe(2);
  await harness(page, 'translationState', { stopped: 'Перевод остановлен: тест' });
  await expect(buttons).toHaveText(['Продолжить']);
});

test('missed phrases are counted and translated only by the button', async ({ page }) => {
  await translateRoom(page);
  await harness(page, 'translationState', { missed: 3 });
  await expect(page.getByText('Без перевода: 3', { exact: true })).toBeVisible();
  await page.waitForTimeout(200);
  expect(await calls(page, 'translate_missed')).toEqual([]);
  const button = page.getByRole('button', { name: 'Перевести', exact: true });
  await button.click();
  await expect.poll(() => calls(page, 'translate_missed')).toEqual([{ roomId: await roomId(page) }]);
  // While the missed phrases are on their way, a second click would only repeat the request.
  await expect(button).toBeDisabled();
});

test('with translation off the header shows no translation status', async ({ page }) => {
  await harness(page, 'translationState', { working: true, stopped: 'Перевод остановлен: тест', missed: 4, waiting: 'Перевод ждёт: тест' });
  await expect(page.getByRole('checkbox', { name: 'Переводить на английский', exact: true })).not.toBeChecked();
  await expect(page.getByText('Перевожу…')).toHaveCount(0);
  await expect(page.getByText('Перевод остановлен: тест')).toHaveCount(0);
  await expect(page.getByText('Перевод ждёт: тест')).toHaveCount(0);
  await expect(page.getByText('Без перевода: 4')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Продолжить', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Перевести', exact: true })).toHaveCount(0);
  await translateRoom(page);
  await expect(page.getByText('Перевод ждёт: тест')).toBeVisible();
  await harness(page, 'translationState', { waiting: null });
  await expect(page.getByText('Перевожу…')).toBeVisible();
});

test('each service offers a model for translation, the answer model by default', async ({ page }) => {
  await harness(page, 'readyProviders');
  await openService(page, 'Claude Code');
  const picker = translationPicker(page, 'Claude Code');
  await expect(picker).toHaveValue('');
  await expect(picker.locator('option:checked')).toHaveText('Та же');
  await picker.selectOption({ label: 'Claude — пример · быстро' });
  await expect(picker).toHaveValue('claude-example-fast');
  await picker.selectOption({ label: 'Та же' });
  await expect(picker).toHaveValue('');
  expect(await calls(page, 'select_translation_model')).toEqual([
    { provider: 'claude', modelId: 'claude-example-fast' },
    { provider: 'claude', modelId: null },
  ]);
  // The model for answers stays as it was.
  expect((await inspect(page)).state.providers.claude.selectedModel).toBe('claude-example');
});

test('a translation model missing from the catalog is shown as unavailable', async ({ page }) => {
  await harness(page, 'readyProviders');
  await openService(page, 'Claude Code');
  const picker = translationPicker(page, 'Claude Code');
  await picker.selectOption({ label: 'Claude — пример · быстро' });
  await expect(picker).toHaveValue('claude-example-fast');
  await harness(page, 'removeModel', 'claude', 'claude-example-fast');
  await expect(picker).toHaveValue('claude-example-fast');
  await expect(picker.locator('option:checked')).toHaveText('claude-example-fast — нет в каталоге');
  await expect(picker.locator('option:checked')).toBeDisabled();
  await picker.selectOption({ label: 'Та же' });
  await expect(picker).toHaveValue('');
});

// The backend never takes a choice from the settings form (keep_choice in lib.rs), and the harness
// stub copies that rule. So this test shows only that the picker reads the saved settings after the form is saved;
// the rule itself is pinned by the Rust test the_choice_never_comes_from_the_settings_form.
test('after saving settings the translation picker shows the saved model', async ({ page }) => {
  await harness(page, 'readyProviders');
  await openService(page, 'ChatGPT');
  await translationPicker(page, 'ChatGPT').selectOption({ label: 'GPT — пример · быстро' });
  await expect(translationPicker(page, 'ChatGPT')).toHaveValue('chatgpt-example-fast');
  await dialog(page).getByRole('button', { name: 'Закрыть модели', exact: true }).click();
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('button', { name: 'Программы и распознавание' }).click();
  const settings = page.getByRole('dialog', { name: 'Программы и распознавание', exact: true });
  await settings.getByRole('button', { name: 'Сохранить', exact: true }).click();
  await expect(settings).toBeHidden();
  expect(await calls(page, 'update_settings')).toHaveLength(1);
  await openService(page, 'ChatGPT');
  await expect(translationPicker(page, 'ChatGPT')).toHaveValue('chatgpt-example-fast');
});
