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
  // Antigravity is signed in and answers.
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const settings = async page => (await inspect(page)).state.settings;
const models = page => page.getByRole('dialog', { name: 'Модели', exact: true });
const row = (page, name) => models(page).getByRole('region', { name, exact: true });
const rowButton = (page, name, words) => row(page, name).getByRole('button', { name: words, exact: true });
const circle = (page, name) => models(page).getByRole('radio', { name, exact: true });
const more = (page, name) => rowButton(page, name, `Подробнее: ${name}`);
const services = page => models(page).getByRole('region').evaluateAll(rows => rows.map(row => row.querySelector('.service-name').textContent));
const connectButton = page => models(page).getByRole('button', { name: 'Подключить по API', exact: true });
const form = (page, name = 'Подключить по API') => page.getByRole('dialog', { name, exact: true });
const changing = page => form(page, 'Изменить подключение');
const field = (where, name) => where.getByLabel(name, { exact: true });
const button = (where, name) => where.getByRole('button', { name, exact: true });
const option = (where, name) => where.getByRole('option', { name, exact: true });
async function openModels(page) {
  await page.getByRole('complementary', { name: 'Комнаты', exact: true }).getByRole('button', { name: 'Модели', exact: true }).click();
  await expect(models(page)).toBeVisible();
}
/** Opens the form on a service, the way to the key and its words are there. */
async function openForm(page, service) {
  if (!await models(page).isVisible()) await openModels(page);
  await connectButton(page).click();
  await expect(field(form(page), 'Сервис')).toBeFocused();
  if (service) await field(form(page), 'Сервис').selectOption({ label: service });
}
/** The second step, with the key typed if the service asks for one. */
async function findPlace(page, service, key = 'sk-1') {
  await openForm(page, service);
  if (key) await field(form(page), 'Ключ').fill(key);
  await button(form(page), 'Дальше').click();
  await expect(field(form(page), 'Модель')).toBeFocused();
}

test('a connection by a key stands after the subscriptions and has all of its own behind the arrow', async ({ page }) => {
  await harness(page, 'readyProviders');
  await harness(page, 'putConnection', 'deepseek', { name: 'Работа' });
  await openModels(page);
  expect(await services(page)).toEqual(['Claude Code', 'ChatGPT', 'Antigravity', 'Работа']);
  await more(page, 'Работа').click();
  const work = row(page, 'Работа');
  await expect(work).toContainText('DeepSeek, OpenAI Chat Completions, api.deepseek.com');
  await work.getByLabel('Модель Работа', { exact: true }).selectOption({ label: 'DeepSeek V3.2 Thinking' });
  await work.getByLabel('Модель для перевода', { exact: true }).selectOption({ label: 'DeepSeek V3.2' });
  await expect.poll(async () => { const [known] = (await settings(page)).connections; return [known.model, known.translationModel]; }).toEqual(['deepseek-reasoner', 'deepseek-chat']);
  await circle(page, 'Работа').check();
  await expect.poll(async () => (await settings(page)).provider).toBe('api-1');
  await rowButton(page, 'Работа', 'Проверить сейчас').click();
  await expect.poll(() => calls(page, 'refresh_models')).toEqual([{ provider: 'api-1' }]);
  await rowButton(page, 'Работа', 'Ключи и расходы').click();
  await expect.poll(() => calls(page, 'open_api_page')).toEqual([{ service: 'deepseek' }]);
  // What answers now stands under the button of the quick list as well.
  await button(models(page), 'Закрыть модели').click();
  await expect(page.getByRole('button', { name: /^Кто отвечает:/ })).toContainText('Работа · DeepSeek V3.2 Thinking');
});

test('a disconnection asks first, and the key goes only after a yes', async ({ page }) => {
  await harness(page, 'putConnection', 'deepseek');
  await harness(page, 'putConnection', 'ollama');
  await openModels(page);
  await more(page, 'DeepSeek').click();
  await rowButton(page, 'DeepSeek', 'Отключить').click();
  const question = row(page, 'DeepSeek').getByRole('group', { name: 'Отключить "DeepSeek"?', exact: true });
  await expect(question).toContainText('Ключ сотрётся с этого компьютера.');
  await expect(question).not.toContainText('Отвечать будет некому');
  await expect(button(question, 'Оставить')).toBeFocused();
  // Escape takes back the question and leaves the window.
  await page.keyboard.press('Escape');
  await expect(question).toBeHidden();
  await expect(models(page)).toBeVisible();
  await expect(rowButton(page, 'DeepSeek', 'Отключить')).toBeFocused();
  // A key held for too long presses again and again.
  for (let time = 0; time < 3; time += 1) await page.keyboard.down('Enter');
  await page.keyboard.up('Enter');
  await expect(question).toBeVisible();
  expect(await calls(page, 'disconnect_api')).toEqual([]);
  await button(question, 'Оставить').click();
  await expect(question).toBeHidden();
  expect(await calls(page, 'disconnect_api')).toEqual([]);
  // The service that answers says what comes after it.
  await circle(page, 'DeepSeek').check();
  await rowButton(page, 'DeepSeek', 'Отключить').click();
  await expect(question).toContainText('Отвечать будет некому: останется только расшифровка.');
  await harness(page, 'delayCommand', 'disconnect_api', 'api-1', 300);
  await button(question, 'Отключить').click();
  await expect(button(question, 'Отключаю...')).toBeDisabled();
  await expect(row(page, 'DeepSeek')).toHaveCount(0);
  await expect(models(page).getByRole('radio', { checked: true })).toHaveAccessibleName('Никто, только расшифровка');
  // Without a key there is nothing to erase.
  await more(page, 'Ollama').click();
  await rowButton(page, 'Ollama', 'Отключить').click();
  await expect(row(page, 'Ollama')).toContainText('Приложение забудет это подключение.');
});

test('hundreds of models are behind the search of the quick list, and the keyboard goes past the line about them', async ({ page }) => {
  await harness(page, 'putConnection', 'openrouter', { model: 'maker-1/model-1' });
  await page.getByRole('button', { name: /^Кто отвечает:/ }).click();
  const list = page.getByRole('listbox');
  const line = list.getByRole('option', { name: 'Ещё 411 моделей: начни вводить название', exact: true });
  await expect(line).toHaveAttribute('aria-disabled', 'true');
  await expect(list.getByRole('option', { name: /Maker 1: Model 1$/ })).toBeVisible();
  const active = () => page.evaluate(() => document.getElementById(document.activeElement?.getAttribute('aria-activedescendant') ?? '')?.textContent ?? '');
  const seen = [];
  for (let step = 0; step < 12; step++) { await page.keyboard.press('ArrowDown'); seen.push(await active()); }
  expect(seen.filter(words => words.includes('начни вводить'))).toEqual([]);
  expect(seen.some(words => words.includes('Maker 1: Model 1'))).toBe(true);
  // By the name that the service knows it by.
  await page.getByRole('combobox', { name: 'Найти модель', exact: true }).fill('maker-3/model-300');
  await expect(line).toHaveCount(0);
  await list.getByRole('option', { name: /Maker 3: Model 300/ }).click();
  await expect.poll(async () => { const { provider, connections } = await settings(page); return [provider, connections[0].model]; }).toEqual(['api-1', 'maker-3/model-300']);
});

test('DeepSeek is connected with a key and a model, and the one who answered before goes on', async ({ page }) => {
  await openForm(page);
  const shown = form(page);
  // Nothing is asked before a service is chosen.
  await expect(field(shown, 'Ключ')).toHaveCount(0);
  const groups = await field(shown, 'Сервис').locator('optgroup').evaluateAll(groups => groups.map(group => [group.label, [...group.children].map(option => option.textContent)]));
  expect(groups).toEqual([['На этом компьютере', ['Ollama']], ['Российские', ['GigaChat (Сбер)', 'YandexGPT (Yandex AI Studio)']], ['Разработчики моделей', ['DeepSeek']],
    ['Много моделей по одному ключу', ['OpenRouter', 'Microsoft Azure (Azure OpenAI)']], ['Другой адрес', ['Другой адрес']]]);
  await field(shown, 'Сервис').selectOption({ label: 'DeepSeek' });
  await expect(field(shown, 'Название')).toHaveValue('DeepSeek');
  await expect(field(shown, 'Ключ')).toHaveAttribute('type', 'password');
  await expect(shown).toContainText('Разговор и снимки экрана будут уходить на api.deepseek.com. Запросы платные: ответы, итоги, сжатие длинного разговора, а при включённом переводе - каждая фраза.');
  await button(shown, 'Где взять ключ').click();
  await expect.poll(() => calls(page, 'open_api_page')).toEqual([{ service: 'deepseek' }]);
  await field(shown, 'Ключ').fill('sk-secret');
  await button(shown, 'Дальше').click();
  const model = field(shown, 'Модель');
  await expect(model).toBeFocused();
  expect(await calls(page, 'look_up_api')).toEqual([{ draft: { id: null, service: 'deepseek', name: 'DeepSeek', key: 'sk-secret', extra: '', address: '', format: null, window: null } }]);
  await expect(shown).toContainText('По кнопке "Подключить" модель получит один короткий вопрос: так проверяется ключ.');
  await expect(shown.getByRole('option')).toHaveText([/DeepSeek V3\.2\s*deepseek-chat/, /DeepSeek V3\.2 Thinking\s*deepseek-reasoner/]);
  await model.fill('think');
  await expect(shown.getByRole('option')).toHaveCount(1);
  await shown.getByRole('option').click();
  await expect(model).toHaveValue('deepseek-reasoner');
  await expect(model).toBeFocused();
  await button(shown, 'Подключить').click();
  await expect(shown).toBeHidden();
  const [sent] = await calls(page, 'connect_api');
  expect(sent).toEqual({ draft: { id: null, service: 'deepseek', name: 'DeepSeek', key: 'sk-secret', extra: '', address: 'https://api.deepseek.com', format: 'openaiChat', window: null }, model: 'deepseek-reasoner' });
  // The new row is open, so its circle and its model are in sight. The choice stays with the person.
  await expect(more(page, 'DeepSeek')).toHaveAttribute('aria-expanded', 'true');
  await expect(row(page, 'DeepSeek').locator('.service-state')).toHaveText('Работает');
  await expect(models(page).getByRole('radio', { checked: true })).toHaveAccessibleName('Antigravity');
  expect(await calls(page, 'choose_service')).toEqual([]);
});

test('the first model of all begins to answer, and a second one of the same name gets a number', async ({ page }) => {
  await harness(page, 'firstRun');
  await findPlace(page, 'DeepSeek');
  await option(form(page), 'DeepSeek V3.2 deepseek-chat').click();
  await button(form(page), 'Подключить').click();
  await expect(circle(page, 'DeepSeek')).toBeChecked();
  await findPlace(page, 'DeepSeek');
  await option(form(page), 'DeepSeek V3.2 deepseek-chat').click();
  await button(form(page), 'Подключить').click();
  await expect(circle(page, 'DeepSeek 2')).not.toBeChecked();
  await expect(more(page, 'DeepSeek 2')).toHaveAttribute('aria-expanded', 'true');
});

test('a refused key is told at its field, and what was typed stays', async ({ page }) => {
  await openForm(page, 'DeepSeek');
  const shown = form(page); const key = field(shown, 'Ключ');
  await button(shown, 'Дальше').click();
  await expect(key).toHaveAccessibleDescription(/Вставь ключ/);
  await expect(key).toBeFocused();
  await expect(key).toHaveAttribute('aria-invalid', 'true');
  await field(shown, 'Название').fill('Работа');
  await key.fill('sk-old');
  // The words go as soon as the field changes.
  await expect(shown).not.toContainText('Вставь ключ');
  await harness(page, 'refuseApi', 'look_up_api', 'key', 'Сервис не принял ключ');
  await page.keyboard.press('Enter');
  await expect(key).toHaveAccessibleDescription(/Сервис не принял ключ/);
  await expect(key).toHaveValue('sk-old');
  await expect(field(shown, 'Название')).toHaveValue('Работа');
  // The list may be open to everybody: then the question to the model finds the key out, on the second step.
  await key.fill('sk-other');
  await page.keyboard.press('Enter');
  await field(shown, 'Модель').fill('deepseek-chat');
  await harness(page, 'refuseApi', 'connect_api', 'key', 'Сервис не принял ключ');
  await page.keyboard.press('Enter');
  await expect(key).toBeFocused();
  await expect(key).toHaveAccessibleDescription(/Сервис не принял ключ/);
  await expect(key).toHaveValue('sk-other');
  await key.fill('sk-good');
  await page.keyboard.press('Enter');
  await expect(field(shown, 'Модель')).toHaveValue('deepseek-chat');
  // An error about the model stays with the model, one about nothing in particular stands above the buttons.
  await harness(page, 'refuseApi', 'connect_api', 'model', 'Сервис не нашёл такую модель');
  await page.keyboard.press('Enter');
  await expect(field(shown, 'Модель')).toHaveAccessibleDescription(/Сервис не нашёл такую модель/);
  await harness(page, 'refuseApi', 'connect_api', null, 'На счёте сервиса кончились деньги');
  await page.keyboard.press('Enter');
  await expect(shown.getByRole('alert')).toHaveText('На счёте сервиса кончились деньги');
  await expect(field(shown, 'Модель')).toHaveValue('deepseek-chat');
  expect((await settings(page)).connections).toEqual([]);
  await page.keyboard.press('Enter');
  await expect(circle(page, 'Работа')).toBeVisible();
});

test('a check may be stopped, and its answer then changes nothing', async ({ page }) => {
  await findPlace(page, 'DeepSeek');
  const shown = form(page);
  await field(shown, 'Модель').fill('deepseek-chat');
  await harness(page, 'delayCommand', 'connect_api', '', 700);
  await button(shown, 'Подключить').click();
  await expect(button(shown, 'Проверяю...')).toHaveAttribute('aria-disabled', 'true');
  // A second press does not ask again.
  await button(shown, 'Проверяю...').click({ force: true });
  await expect(button(shown, 'Назад')).toHaveCount(0);
  await button(shown, 'Отмена').click();
  await expect(button(shown, 'Подключить')).toBeVisible();
  await expect(field(shown, 'Модель')).toHaveValue('deepseek-chat');
  await page.waitForTimeout(900);
  // Neither an error nor a connection comes after that.
  await expect(shown.getByRole('alert')).toHaveCount(0);
  await expect(shown).toBeVisible();
  expect([(await calls(page, 'connect_api')).length, (await calls(page, 'cancel_api_check')).length, (await settings(page)).connections.length]).toEqual([1, 1, 0]);
  // The first step stops in the same way.
  await button(shown, 'Назад').click();
  await harness(page, 'delayCommand', 'look_up_api', '', 700);
  await button(shown, 'Дальше').click();
  await expect(button(shown, 'Ищу модели...')).toBeVisible();
  await button(shown, 'Отмена').click();
  await expect(button(shown, 'Дальше')).toBeVisible();
  await page.waitForTimeout(900);
  await expect(field(shown, 'Ключ')).toHaveValue('sk-1');
});

test('closing the form in the middle of a check stops it and forgets the key', async ({ page }) => {
  await findPlace(page, 'DeepSeek', 'sk-secret');
  await field(form(page), 'Модель').fill('deepseek-chat');
  await harness(page, 'delayCommand', 'connect_api', '', 700);
  await page.keyboard.press('Enter');
  await expect(button(form(page), 'Проверяю...')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(form(page)).toBeHidden();
  // Only the form has closed.
  await expect(models(page)).toBeVisible();
  await expect(connectButton(page)).toBeFocused();
  await expect.poll(async () => (await calls(page, 'cancel_api_check')).length).toBe(1);
  await page.waitForTimeout(900);
  expect((await settings(page)).connections).toEqual([]);
  await openForm(page, 'DeepSeek');
  await expect(field(form(page), 'Ключ')).toHaveValue('');
  // Without a check there is nothing to stop.
  await button(form(page), 'Отмена').click();
  await expect(form(page)).toBeHidden();
  expect((await calls(page, 'cancel_api_check')).length).toBe(1);
  // The window under the form goes, and the form goes with it.
  await openForm(page, 'DeepSeek');
  await harness(page, 'hotkeyMenu');
  await expect(form(page)).toBeHidden();
  await page.keyboard.press('Escape');
  await openModels(page);
  await expect(form(page)).toBeHidden();
});

test('a program of this computer needs no key and says that it costs nothing', async ({ page }) => {
  await openForm(page, 'Ollama');
  const shown = form(page);
  await expect(shown).toContainText('Модель работает на твоём компьютере: разговор никуда не уходит.');
  await expect(shown).not.toContainText('платны');
  await expect(button(shown, 'Где взять ключ')).toHaveCount(0);
  await button(shown, 'Дальше').click();
  await expect(shown).toContainText('Если модель ещё не загружена в память, это может занять несколько минут.');
  await expect(shown).toContainText('так проверяется связь');
  // Two of its models are not here at all.
  await field(shown, 'Модель').fill('gpt-oss:120b-cloud');
  await expect(shown).toContainText('Эта модель работает в облаке Ollama: разговор будет уходить туда.');
  await field(shown, 'Модель').fill('llama3.2:latest');
  await expect(shown).not.toContainText('в облаке Ollama');
  const memory = field(shown, 'Память модели, в токенах');
  await memory.fill('много');
  await button(shown, 'Подключить').click();
  await expect(memory).toBeFocused();
  await expect(memory).toHaveAccessibleDescription(/Впиши число от 1024 или оставь поле пустым/);
  expect(await calls(page, 'connect_api')).toEqual([]);
  await memory.fill('32k');
  await page.keyboard.press('Enter');
  await expect(circle(page, 'Ollama')).toBeVisible();
  const [{ draft, model }] = await calls(page, 'connect_api');
  expect([draft.key, draft.window, draft.format, model]).toEqual(['', 32000, 'ollama', 'llama3.2:latest']);
});

test('a service that needs more than a key asks for it', async ({ page }) => {
  await openForm(page, 'YandexGPT (Yandex AI Studio)');
  const shown = form(page); const folder = field(shown, 'Идентификатор каталога');
  await expect(folder).toHaveAccessibleDescription(/начинается с b1g/);
  await field(shown, 'Ключ').fill('key');
  await button(shown, 'Дальше').click();
  await expect(folder).toBeFocused();
  await expect(folder).toHaveAccessibleDescription(/Без этого поля сервис не ответит/);
  await folder.fill('b1gfolder');
  await page.keyboard.press('Enter');
  await expect(field(shown, 'Модель')).toBeFocused();
  expect((await calls(page, 'look_up_api')).at(-1).draft.extra).toBe('b1gfolder');
  await expect(field(shown, 'Память модели, в токенах')).toHaveCount(0);
  // Azure has no list: only the field, with a word about what goes into it.
  await button(shown, 'Назад').click();
  await field(shown, 'Сервис').selectOption({ label: 'Microsoft Azure (Azure OpenAI)' });
  await expect(field(shown, 'Ключ')).toHaveValue('');
  await expect(field(shown, 'Имя ресурса')).toHaveValue('');
  await field(shown, 'Ключ').fill('key'); await field(shown, 'Имя ресурса').fill('my-company');
  await expect(shown).toContainText('будут уходить на my-company.openai.azure.com');
  await page.keyboard.press('Enter');
  await expect(field(shown, 'Модель')).toHaveAccessibleDescription(/Имя развёртывания \(deployment\), как оно названо в Azure/);
  await expect(shown.getByRole('listbox')).toHaveCount(0);
  await field(shown, 'Модель').fill('my-gpt');
  await page.keyboard.press('Enter');
  await expect(circle(page, 'Microsoft Azure')).toBeVisible();
});

test('an address of one\'s own asks for the format only if the answers do not tell it', async ({ page }) => {
  await openForm(page, 'Другой адрес');
  const shown = form(page); const address = field(shown, 'Адрес'); const format = field(shown, 'Формат');
  await expect(field(shown, 'Название')).toHaveValue('Своя модель');
  await expect(format.locator('option')).toHaveText(['Определить автоматически', 'OpenAI Chat Completions', 'OpenAI Responses', 'Anthropic Messages', 'Google Interactions', 'Google generateContent', 'Ollama', 'Cohere']);
  await button(shown, 'Дальше').click();
  await expect(address).toBeFocused();
  await address.fill('https://ai.example.com/v1');
  await expect(shown).toContainText('будут уходить на ai.example.com. Запросы могут быть платными');
  await harness(page, 'refuseApi', 'look_up_api', 'format', 'Не удалось узнать формат. Выбери его из списка');
  await page.keyboard.press('Enter');
  await expect(format).toBeFocused();
  await expect(format).toHaveAccessibleDescription(/Не удалось узнать формат/);
  await expect(address).toHaveValue('https://ai.example.com/v1');
  await format.selectOption({ label: 'Anthropic Messages' });
  await button(shown, 'Дальше').click();
  await expect(shown).toContainText('Сервер отвечает в формате Anthropic Messages.');
  await field(shown, 'Модель').fill('my-model');
  await expect(field(shown, 'Память модели, в токенах')).toHaveAccessibleDescription(/Сколько текста модель видит за раз. Оставь пустым, если не знаешь/);
  await page.keyboard.press('Enter');
  await expect(circle(page, 'Своя модель')).toBeVisible();
  const [{ draft }] = await calls(page, 'connect_api');
  expect([draft.address, draft.format, draft.service]).toEqual(['https://ai.example.com/v1', 'anthropic', 'custom']);
});

test('a change starts from what is kept and never shows the key', async ({ page }) => {
  await harness(page, 'putConnection', 'custom', { name: 'Дома', address: 'https://ai.example.com/v1', model: 'my-model', window: 32000, keyed: true });
  await openModels(page);
  await more(page, 'Дома').click();
  await rowButton(page, 'Дома', 'Изменить').click();
  const shown = changing(page); const key = field(shown, 'Ключ'); const address = field(shown, 'Адрес');
  await expect(address).toHaveValue('https://ai.example.com/v1');
  await expect(field(shown, 'Формат')).toHaveValue('openaiChat');
  // The service is not changed: another one is another connection.
  await expect(shown.getByRole('combobox', { name: 'Сервис' })).toHaveCount(0);
  await expect(shown).toContainText('Другой адрес');
  await expect(key).toHaveValue('');
  await expect(key).toHaveAttribute('placeholder', 'Ключ сохранён');
  // To another server the key does not go.
  await address.fill('https://other.example.com/v1');
  await expect(key).not.toHaveAttribute('placeholder', 'Ключ сохранён');
  await button(shown, 'Дальше').click();
  await expect(key).toBeFocused();
  await expect(key).toHaveAccessibleDescription(/Это другой сервер. Вставь ключ для него/);
  await address.fill('https://ai.example.com/v1');
  // A name alone is kept without a look at the service: it may be silent.
  const before = (await calls(page, 'look_up_api')).length;
  await field(shown, 'Название').fill('Домашний сервер');
  await button(shown, 'Дальше').click();
  await expect(field(shown, 'Модель')).toHaveValue('my-model');
  await expect(field(shown, 'Память модели, в токенах')).toHaveValue('32000');
  expect((await calls(page, 'look_up_api')).length).toBe(before);
  await expect(shown).not.toContainText('один короткий вопрос');
  // Another model is asked first, and the form says so.
  await field(shown, 'Модель').fill('deepseek-chat');
  await expect(shown).toContainText('По кнопке "Сохранить" модель получит один короткий вопрос: так проверяется ключ.');
  await field(shown, 'Модель').fill('my-model');
  await button(shown, 'Сохранить').click();
  await expect(shown).toBeHidden();
  await expect(circle(page, 'Домашний сервер')).toBeVisible();
  expect((await calls(page, 'connect_api')).at(-1)).toEqual({ draft: { id: 1, service: 'custom', name: 'Домашний сервер', key: '', extra: '', address: 'https://ai.example.com/v1', format: 'openaiChat', window: 32000 }, model: 'my-model' });
  expect((await settings(page)).connections.length).toBe(1);
});

test('a key that is refused later is replaced from its row', async ({ page }) => {
  await harness(page, 'putConnection', 'custom', { name: 'Дома', address: 'https://ai.example.com/v1', keyed: true });
  await harness(page, 'forcePhase', 'api-1', 'signedOut', 'Сервис не принял ключ');
  await openModels(page);
  await expect(row(page, 'Дома').locator('.service-state')).toHaveText('Ключ не принят');
  await expect(circle(page, 'Дома')).toBeDisabled();
  await rowButton(page, 'Дома', 'Заменить ключ').click();
  // The form begins where the matter is.
  const key = field(changing(page), 'Ключ');
  await expect(key).toBeFocused();
  await expect(key).toHaveAccessibleDescription(/Сервис не принял ключ/);
  await key.fill('sk-new');
  await page.keyboard.press('Enter');
  await expect(field(changing(page), 'Модель')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(changing(page)).toBeHidden();
  await expect(row(page, 'Дома').locator('.service-state')).toHaveText('Работает');
  // Only a new connection opens by itself.
  await expect(more(page, 'Дома')).toHaveAttribute('aria-expanded', 'false');
});

test('the form is filled from the keyboard alone', async ({ page }) => {
  await openForm(page, 'YandexGPT (Yandex AI Studio)');
  const shown = form(page);
  const names = [];
  for (let step = 0; step < 6; step++) {
    await page.keyboard.press('Tab');
    names.push(await page.evaluate(() => { const element = document.activeElement; return element.labels?.[0]?.textContent ?? element.getAttribute('aria-label') ?? element.textContent; }));
  }
  expect(names).toEqual(['Ключ', 'Где взять ключ', 'Идентификатор каталога', 'Название', 'Отмена', 'Дальше']);
  await field(shown, 'Ключ').fill('key'); await field(shown, 'Идентификатор каталога').fill('b1g1');
  await page.keyboard.press('Enter');
  const model = field(shown, 'Модель');
  await expect(model).toBeFocused();
  const active = () => page.evaluate(() => document.getElementById(document.activeElement.getAttribute('aria-activedescendant') ?? '')?.textContent ?? null);
  expect(await active()).toBe(null);
  // Up from the field goes to the last one, down from the last one goes round.
  await page.keyboard.press('ArrowUp'); expect(await active()).toContain('deepseek-reasoner');
  await page.keyboard.press('ArrowDown'); expect(await active()).toContain('deepseek-chat');
  // Enter on a model takes it, and only the next one connects.
  await page.keyboard.press('Enter');
  await expect(model).toHaveValue('deepseek-chat');
  expect(await calls(page, 'connect_api')).toEqual([]);
  await expect(option(shown, 'DeepSeek V3.2 deepseek-chat')).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('Enter');
  await expect(circle(page, 'YandexGPT')).toBeVisible();
});

test('a long list is searched, and a name that it does not have is taken as it is', async ({ page }) => {
  await findPlace(page, 'OpenRouter');
  const shown = form(page); const model = field(shown, 'Модель');
  await expect(shown.getByRole('option')).toHaveCount(412);
  await model.fill('maker 3 model 30');
  await expect(shown.getByRole('option').first()).toContainText('Maker 3: Model 30');
  // Only Ollama of this computer has models that are elsewhere.
  await model.fill('maker-1/some:cloud');
  await expect(shown).not.toContainText('в облаке Ollama');
  await model.fill('no-such/model');
  await expect(shown.getByRole('option')).toHaveCount(0);
  await expect(shown).toContainText('В списке такой модели нет. Её можно подключить, если имя вписано целиком.');
  await page.keyboard.press('Enter');
  await expect(circle(page, 'OpenRouter')).toBeVisible();
  expect((await calls(page, 'connect_api'))[0].model).toBe('no-such/model');
});

test('while an answer is written nothing can be connected, changed or disconnected', async ({ page }) => {
  await harness(page, 'readyProviders');
  await harness(page, 'putConnection', 'deepseek');
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Вопрос для проверки.');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await harness(page, 'delayAnswer', 3000);
  await page.keyboard.press('Control+Enter');
  await openModels(page);
  await more(page, 'DeepSeek').click();
  await expect(connectButton(page)).toBeDisabled();
  for (const words of ['Изменить', 'Отключить', 'Проверить сейчас']) await expect(rowButton(page, 'DeepSeek', words)).toBeDisabled();
  await expect(rowButton(page, 'DeepSeek', 'Ключи и расходы')).toBeEnabled();
  await expect(connectButton(page)).toBeEnabled({ timeout: 6000 });
});

test('the form fits a narrow window and a low one', async ({ page }) => {
  await harness(page, 'putConnection', 'deepseek');
  await openForm(page, 'Другой адрес');
  const shown = form(page);
  await field(shown, 'Адрес').fill(`https://${'long'.repeat(20)}.example.com/v1`);
  await harness(page, 'refuseApi', 'look_up_api', 'address', `Сервер не ответил. Ответ сервиса: ${'unbroken'.repeat(20)}`);
  await page.keyboard.press('Enter');
  await expect(shown.getByRole('alert')).toBeVisible();
  const fits = async () => {
    const box = await shown.evaluate(dialog => ({ box: dialog.getBoundingClientRect().toJSON(), wide: dialog.scrollWidth - dialog.clientWidth, out: [...dialog.querySelectorAll('input, select, button, p, li')].filter(part => { const { left, right } = part.getBoundingClientRect(); const edge = dialog.getBoundingClientRect(); return right > edge.right + 1 || left < edge.left - 1; }).map(part => part.outerHTML.slice(0, 80)), view: [innerWidth, innerHeight] }));
    expect(box.wide, 'nothing is wider than the form').toBe(0);
    expect(box.out).toEqual([]);
    expect(box.box.left).toBeGreaterThanOrEqual(0); expect(box.box.right).toBeLessThanOrEqual(box.view[0]);
    expect(box.box.top).toBeGreaterThanOrEqual(0); expect(box.box.bottom).toBeLessThanOrEqual(box.view[1]);
  };
  for (const size of [{ width: 360, height: 640 }, { width: 760, height: 420 }, { width: 1220, height: 820 }]) {
    await page.setViewportSize(size); await fits();
  }
  await field(shown, 'Адрес').fill('https://ai.example.com/v1');
  await page.keyboard.press('Enter');
  await expect(field(shown, 'Модель')).toBeFocused();
  for (const size of [{ width: 360, height: 640 }, { width: 760, height: 420 }]) {
    await page.setViewportSize(size); await fits();
    // The last button is reached by scrolling the form itself.
    await button(shown, 'Подключить').scrollIntoViewIfNeeded();
    await expect(button(shown, 'Подключить')).toBeInViewport();
  }
  // The new row may lie below the edge: it comes into sight.
  await field(shown, 'Модель').fill('my-model');
  await page.keyboard.press('Enter');
  await expect(row(page, 'Своя модель').locator('.service-links')).toBeInViewport();
});
