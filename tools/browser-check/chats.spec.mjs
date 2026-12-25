import { test, expect } from '@playwright/test';

const outside = new WeakMap();
const chat = (program, id, title, project, updatedAt = '2026-12-24T10:00:00Z') => ({ program, id, title, project, updatedAt });
const chats = [
  chat('claudeCode', 'pay', 'Оплата заказов', 'shop'), chat('codex', 'sub', 'Оплата подписки', 'billing'), chat('codex', 'find', 'Поиск по каталогу', 'shop'),
  chat('claudeCode', 'mail', 'Письма клиентам', 'mailer'), chat('claudeCode', 'logs', 'Разбор журналов', 'ops'), chat('codex', 'old', 'Старый вход', 'auth', '2025-03-01T10:00:00Z'),
];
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
  await harness(page, 'putChats', chats);
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const roomId = async page => (await inspect(page)).state.activeRoomId;
// The name of the tab ends with the hint of its mark, and the panel is named after the tab.
const prepName = /^Подготовка/;
const openPrep = page => page.getByRole('tab', { name: prepName }).click();
const section = page => page.getByRole('region', { name: 'Чаты Claude Code и Codex', exact: true });
const row = (page, title) => section(page).getByRole('listitem').filter({ hasText: title });
const add = page => section(page).getByRole('button', { name: 'Привязать чат', exact: true });
const picker = page => page.getByRole('dialog', { name: 'Привязать чат', exact: true });
const search = page => picker(page).getByRole('searchbox', { name: 'Поиск по чатам', exact: true });
const option = (page, title) => picker(page).getByRole('checkbox', { name: new RegExp(title) });
const note = page => page.locator('.answer-left-out');
const mark = page => page.locator('#tab-prep .stale-dot');
async function openPicker(page) {
  await openPrep(page); await add(page).click();
  await expect(picker(page)).toBeVisible();
  await expect(option(page, 'Оплата заказов')).toBeVisible();
}
async function link(page, ...titles) {
  await openPicker(page);
  for (const title of titles) { await option(page, title).check(); }
  await expect.poll(async () => (await inspect(page)).state.linkedChats.length).toBe(titles.length);
  await picker(page).getByRole('button', { name: 'Закрыть список чатов', exact: true }).click();
  await expect(picker(page)).toBeHidden();
}

test('a room without chats offers to link one', async ({ page }) => {
  await openPrep(page);
  await expect(section(page).getByRole('heading', { name: 'Чаты Claude Code и Codex', exact: true })).toBeVisible();
  await expect(section(page).getByRole('listitem')).toHaveCount(0);
  await expect(add(page)).toBeEnabled();
  await expect(mark(page)).toHaveCount(0);
  await expect(note(page)).toHaveCount(0);
  expect(await calls(page, 'list_chats')).toEqual([]);
});

test('two chats are linked in a row, and the window stays open', async ({ page }) => {
  const room = await roomId(page);
  await openPicker(page);
  await expect(search(page)).toBeFocused();
  // Both clicks land before the app answers to the first one.
  await harness(page, 'delayCommand', 'link_chat', '', 1_500);
  await option(page, 'Оплата заказов').click();
  await option(page, 'Поиск по каталогу').click();
  // The marks do not wait for the answers.
  await expect(option(page, 'Оплата заказов')).toBeChecked({ timeout: 500 });
  await expect(option(page, 'Поиск по каталогу')).toBeChecked({ timeout: 500 });
  await expect.poll(() => calls(page, 'link_chat')).toEqual([{ roomId: room, program: 'claudeCode', id: 'pay' }, { roomId: room, program: 'codex', id: 'find' }]);
  await expect.poll(async () => (await inspect(page)).state.linkedChats.map(chat => chat.id)).toEqual(['pay', 'find']);
  await expect(picker(page)).toBeVisible();
  await expect(option(page, 'Оплата заказов')).toBeChecked();
  await expect(option(page, 'Поиск по каталогу')).toBeChecked();
  await expect(option(page, 'Оплата подписки')).not.toBeChecked();
  await expect(picker(page).getByText('Привязано 2 из 5', { exact: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(picker(page)).toBeHidden();
  await expect(add(page)).toBeFocused();
  await expect(section(page).getByRole('listitem')).toHaveCount(2);
  await expect(row(page, 'Оплата заказов')).toContainText('Claude Code · shop · 20 КБ, уходит целиком');
  await expect(row(page, 'Поиск по каталогу')).toContainText('Codex · shop · 20 КБ, уходит целиком');
});

test('a double click links a chat and does not take it back', async ({ page }) => {
  await openPicker(page);
  await harness(page, 'delayCommand', 'link_chat', '', 400);
  await option(page, 'Оплата заказов').dblclick();
  await expect.poll(async () => (await inspect(page)).state.linkedChats.map(chat => chat.id)).toEqual(['pay']);
  await expect(option(page, 'Оплата заказов')).toBeChecked();
  expect(await calls(page, 'unlink_chat')).toEqual([]);
});

test('the window says who will get the conversation', async ({ page }) => {
  await openPicker(page);
  await expect(picker(page).getByText('Сейчас это Antigravity.')).toBeVisible();
  await page.keyboard.press('Escape');
  await harness(page, 'chooseNobody');
  await add(page).click();
  await expect(picker(page).getByText('Сейчас это')).toHaveCount(0);
  await expect(picker(page).getByText('кто отвечает в этой комнате')).toBeVisible();
});

test('the list is searched by the title, the project and the program', async ({ page }) => {
  await openPicker(page);
  await expect(picker(page).getByRole('checkbox')).toHaveCount(chats.length);
  await expect(option(page, 'Старый вход')).toHaveAccessibleName(/Codex · auth · .*2025/);
  await search(page).fill('оплата');
  await expect(picker(page).getByRole('checkbox')).toHaveCount(2);
  await search(page).fill('shop codex');
  await expect(picker(page).getByRole('checkbox')).toHaveCount(1);
  await expect(option(page, 'Поиск по каталогу')).toBeVisible();
  await search(page).fill('нет такого');
  await expect(picker(page).getByText('Ничего не нашлось. Попробуй другое слово.', { exact: true })).toBeVisible();
  await expect(picker(page).getByRole('checkbox')).toHaveCount(0);
});

test('five chats are the limit, and unlinking one makes room again', async ({ page }) => {
  await openPicker(page);
  for (const { title } of chats.slice(0, 5)) await option(page, title).check();
  await expect(picker(page).getByText('Привязано 5 из 5. Чтобы выбрать другой чат, сними отметку с лишнего.', { exact: true })).toBeVisible();
  await expect(option(page, 'Старый вход')).toBeDisabled();
  await expect(option(page, 'Письма клиентам')).toBeEnabled();
  await option(page, 'Письма клиентам').uncheck();
  await expect(option(page, 'Старый вход')).toBeEnabled();
  expect((await calls(page, 'unlink_chat')).map(call => call.id)).toEqual(['mail']);
});

test('a chat is unlinked on the tab', async ({ page }) => {
  const room = await roomId(page);
  await link(page, 'Оплата заказов', 'Поиск по каталогу');
  await section(page).getByRole('button', { name: 'Отвязать чат "Оплата заказов"', exact: true }).click();
  await expect(section(page).getByRole('listitem')).toHaveCount(1);
  await expect(row(page, 'Поиск по каталогу')).toBeVisible();
  // The pressed button is gone with its line, so the keyboard goes on from the button of the section.
  await expect(add(page)).toBeFocused();
  expect(await calls(page, 'unlink_chat')).toEqual([{ roomId: room, program: 'claudeCode', id: 'pay' }]);
});

test('the line of a chat says how much of it goes', async ({ page }) => {
  await link(page, 'Оплата заказов');
  await harness(page, 'chatState', 'pay', { bytes: 160_800, room: 68_608 });
  await expect(row(page, 'Оплата заказов')).toContainText('157 КБ, уходит новая часть, до 67 КБ');
  await harness(page, 'chatState', 'pay', { beginningLost: true });
  await expect(row(page, 'Оплата заказов')).toContainText('157 КБ, начало чата не найдено, уходит новая часть, до 67 КБ');
  await harness(page, 'chatState', 'pay', { state: 'reading', bytes: 0, beginningLost: false, room: 0 });
  await expect(row(page, 'Оплата заказов')).toContainText('читаю…');
  await expect(note(page)).toHaveCount(0);
  await harness(page, 'chatState', 'pay', { state: 'ready', bytes: 160_800, room: null });
  await expect(row(page, 'Оплата заказов')).toContainText(/Claude Code · shop · 157 КБ(?!,)/);
});

test('a chat that is gone or does not fit is seen beside the answer and on the tab', async ({ page }) => {
  await link(page, 'Оплата заказов', 'Поиск по каталогу');
  const usual = await row(page, 'Оплата заказов').locator('strong + span').evaluate(line => getComputedStyle(line).color);
  await page.getByRole('tab', { name: 'Разговор', exact: true }).click();
  await expect(mark(page)).toHaveCount(0);
  await harness(page, 'chatState', 'pay', { state: 'missing', bytes: 0, room: 0 });
  const gone = 'Ответы идут без чата "Оплата заказов": он не найден или не читается.';
  await expect(note(page)).toHaveText(gone);
  await expect(mark(page)).toHaveAttribute('title', gone);
  await harness(page, 'chatState', 'find', { room: 0 });
  await expect(note(page)).toHaveText(`${gone} Ответы идут без чата "Поиск по каталогу": он не помещается в модель.`);
  await openPrep(page);
  await expect(row(page, 'Оплата заказов')).toContainText('не найден или не читается');
  await expect(row(page, 'Поиск по каталогу')).toContainText('20 КБ, не помещается в модель');
  for (const title of ['Оплата заказов', 'Поиск по каталогу']) await expect(row(page, title).locator('strong + span')).not.toHaveCSS('color', usual);
  // Unsaved edits are told by the same mark.
  await page.getByRole('textbox', { name: 'Цель', exact: true }).fill('Другая цель');
  await expect(mark(page)).toHaveCount(1);
  await expect(mark(page)).toHaveAttribute('title', new RegExp(`^Есть несохранённые изменения\\. ${gone}`));
});

test('without a model nothing is said beside the answer', async ({ page }) => {
  await link(page, 'Оплата заказов');
  await harness(page, 'chatState', 'pay', { state: 'missing', bytes: 0, room: 0 });
  await expect(note(page)).toBeVisible();
  await harness(page, 'chooseNobody');
  await page.getByRole('button', { name: 'Показать ответ', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Модель не выбрана', exact: true })).toBeVisible();
  await expect(note(page)).toHaveCount(0);
  await expect(mark(page)).toBeVisible();
});

test('a refusal is told in the window itself', async ({ page }) => {
  await openPicker(page);
  const refusal = 'Этого чата больше нет на компьютере. Закрой список и открой его заново.';
  await harness(page, 'failNext', 'link_chat', refusal);
  await option(page, 'Оплата заказов').click();
  await expect(picker(page).getByRole('alert')).toContainText(refusal);
  await expect(option(page, 'Оплата заказов')).not.toBeChecked();
});

test('a list that was not read can be asked for again', async ({ page }) => {
  await openPrep(page);
  // Twice: the strict mode of the test page asks for the list two times.
  await harness(page, 'failNext', 'list_chats', 'Не удалось прочитать список чатов', 2);
  await add(page).click();
  await expect(picker(page).getByText('Не удалось прочитать список чатов')).toBeVisible();
  await picker(page).getByRole('button', { name: 'Прочитать ещё раз', exact: true }).click();
  await expect(option(page, 'Оплата заказов')).toBeVisible();
  await expect(picker(page).getByText('Не удалось прочитать список чатов')).toHaveCount(0);
});

test('a computer without chats is told so', async ({ page }) => {
  await harness(page, 'putChats', []);
  await openPrep(page); await add(page).click();
  await expect(picker(page).getByText('На этом компьютере нет чатов Claude Code и Codex.', { exact: true })).toBeVisible();
});

test('a chat can be linked while listening and during an answer', async ({ page }) => {
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Что с оплатой?');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await harness(page, 'delayAnswer', 60_000);
  await page.getByRole('button', { name: 'Получить ответ', exact: false }).click();
  await expect(page.getByRole('button', { name: 'Остановить ответ', exact: true })).toBeVisible();
  await openPicker(page);
  await option(page, 'Оплата заказов').check();
  await page.keyboard.press('Escape');
  await expect(row(page, 'Оплата заказов')).toBeVisible();
  await page.getByRole('button', { name: 'Остановить ответ', exact: true }).click();
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeVisible();
  await section(page).getByRole('button', { name: 'Отвязать чат "Оплата заказов"', exact: true }).click();
  await expect(section(page).getByRole('listitem')).toHaveCount(0);
});

test('another room and the settings take the place of the window', async ({ page }) => {
  await openPicker(page);
  await harness(page, 'hotkeyMenu');
  await expect(picker(page)).toBeHidden();
  await expect(page.getByRole('dialog', { name: 'Настройки', exact: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await add(page).click();
  await expect(picker(page)).toBeVisible();
  await harness(page, 'hotkeyNewRoom');
  await expect(picker(page)).toBeHidden();
  await expect(page.getByRole('tab', { name: 'Разговор', exact: true })).toHaveAttribute('aria-selected', 'true');
});

test('while the room is changing its chats stay as they are', async ({ page }) => {
  await openPrep(page);
  await link(page, 'Оплата заказов');
  await harness(page, 'delayCommand', 'create_room', '', 1_500);
  await page.getByRole('button', { name: 'Новая комната', exact: true }).click();
  await expect(add(page)).toBeDisabled();
  await expect(section(page).getByRole('button', { name: 'Отвязать чат "Оплата заказов"', exact: true })).toBeDisabled();
});

test('the keys of an answer are silent over the window', async ({ page }) => {
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Что с оплатой?');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Получить ответ', exact: false })).toBeEnabled();
  await openPicker(page);
  await option(page, 'Оплата заказов').focus();
  await page.keyboard.press('Control+Enter');
  await picker(page).getByRole('button', { name: 'Закрыть список чатов', exact: true }).focus();
  await page.keyboard.press('Control+Shift+Enter');
  await expect(picker(page)).toBeVisible();
  expect(await calls(page, 'request_answer')).toEqual([]);
});

test('a room with nothing but chats can be copied, and the copy has them', async ({ page }) => {
  await openPrep(page);
  const copy = page.getByRole('button', { name: 'Новая комната с такой же подготовкой', exact: true });
  await expect(copy).toHaveCount(0);
  await link(page, 'Оплата заказов');
  const first = await roomId(page);
  await copy.click();
  await expect.poll(() => roomId(page)).not.toBe(first);
  await openPrep(page);
  await expect(row(page, 'Оплата заказов')).toBeVisible();
});
