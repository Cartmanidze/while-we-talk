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
const dialog = page => page.getByRole('dialog', { name: 'Подключения', exact: true });
const translationPicker = (page, service) => dialog(page).getByRole('region', { name: service, exact: true }).getByRole('combobox', { name: 'Модель для перевода', exact: true });
async function openConnections(page) {
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('button', { name: 'Подключения', exact: true }).click();
  await expect(dialog(page)).toBeVisible();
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
  await harness(page, 'translationState', { working: true, stopped: 'Перевод остановлен: тест', missed: 4 });
  await expect(page.getByRole('checkbox', { name: 'Переводить на английский', exact: true })).not.toBeChecked();
  await expect(page.getByText('Перевожу…')).toHaveCount(0);
  await expect(page.getByText('Перевод остановлен: тест')).toHaveCount(0);
  await expect(page.getByText('Без перевода: 4')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Продолжить', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Перевести', exact: true })).toHaveCount(0);
  await translateRoom(page);
  await expect(page.getByText('Перевожу…')).toBeVisible();
});

test('connections offer a model for translation, the answer model by default', async ({ page }) => {
  await harness(page, 'readyProviders');
  await openConnections(page);
  const picker = translationPicker(page, 'Claude Code');
  await expect(picker).toHaveValue('');
  await expect(picker.locator('option:checked')).toHaveText('Как для ответов');
  await picker.selectOption({ label: 'Claude — пример · быстро' });
  await expect(picker).toHaveValue('claude-example-fast');
  await picker.selectOption({ label: 'Как для ответов' });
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
  await openConnections(page);
  const picker = translationPicker(page, 'Claude Code');
  await picker.selectOption({ label: 'Claude — пример · быстро' });
  await expect(picker).toHaveValue('claude-example-fast');
  await harness(page, 'disconnectProviders');
  await expect(picker).toHaveValue('claude-example-fast');
  await expect(picker.locator('option:checked')).toHaveText('claude-example-fast — нет в каталоге');
  await expect(picker.locator('option:checked')).toBeDisabled();
  await picker.selectOption({ label: 'Как для ответов' });
  await expect(picker).toHaveValue('');
});

// The backend never takes a model choice from the settings form (keep_model_choices in lib.rs), and the harness
// stub copies that rule. So this test shows only that the picker reads the saved settings after the form is saved;
// the rule itself is pinned by the Rust test model_choices_never_come_from_the_settings_form.
test('after saving settings the translation picker shows the saved model', async ({ page }) => {
  await harness(page, 'readyProviders');
  await openConnections(page);
  await translationPicker(page, 'ChatGPT').selectOption({ label: 'GPT — пример · быстро' });
  await expect(translationPicker(page, 'ChatGPT')).toHaveValue('chatgpt-example-fast');
  await dialog(page).getByRole('button', { name: 'Закрыть подключения', exact: true }).click();
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('button', { name: 'Программы и распознавание' }).click();
  const settings = page.getByRole('dialog', { name: 'Программы и распознавание', exact: true });
  await settings.getByRole('button', { name: 'Сохранить', exact: true }).click();
  await expect(settings).toBeHidden();
  expect(await calls(page, 'update_settings')).toHaveLength(1);
  await openConnections(page);
  await expect(translationPicker(page, 'ChatGPT')).toHaveValue('chatgpt-example-fast');
});
