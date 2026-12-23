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
  // Every service works and has two models; Antigravity answers.
  await harness(page, 'readyProviders');
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const button = page => page.getByRole('button', { name: /^Кто отвечает:/ });
const list = page => page.getByRole('listbox', { name: 'Кто отвечает', exact: true });
const option = (page, name) => list(page).getByRole('option', { name, exact: true });
const ask = page => page.getByRole('region', { name: 'Ответ', exact: true }).getByRole('button', { name: /^Получить ответ/ });
/** The row the keyboard is on, by what the element with the focus says. */
const current = page => page.evaluate(() => document.getElementById(document.activeElement?.getAttribute('aria-activedescendant') ?? '')?.textContent ?? null);
async function open(page) { await button(page).click(); await expect(list(page)).toBeVisible(); }
async function choose(page, name) { await open(page); await option(page, name).click(); await expect(list(page)).toHaveCount(0); }
async function press(page, key, row) { await page.keyboard.press(key); await expect.poll(() => current(page), key).toBe(row); }
async function add(page, service, count) { for (let number = 1; number <= count; number++) await harness(page, 'addModel', service, `${service}-more-${number}`, `${service} — ещё ${number}`); }
/** Puts the pointer on a row and leaves it there. */
async function rest(page, name) {
  const { x, y, width, height } = await option(page, name).boundingBox();
  const point = [x + width / 2, y + height / 2];
  await page.mouse.move(...point);
  await expect.poll(() => current(page)).toBe(name);
  return point;
}
/** Another row has come under the pointer, which has not moved. Gives its words as soon as it is there. */
const beneath = async (page, point, name) => (await page.waitForFunction(([x, y, name]) => {
  const row = document.elementFromPoint(x, y)?.closest('[role="option"]')?.textContent;
  return row && row !== name && row;
}, [...point, name])).jsonValue();
/** A press where the pointer stands. */
async function pressHere(page) { await page.mouse.down(); await page.mouse.up(); }
async function note(page) {
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Проверка быстрого списка.');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('log')).toContainText('быстрого списка');
}

test('a model of another service is chosen in two clicks while listening', async ({ page }) => {
  await note(page);
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeVisible();
  await button(page).click();
  await option(page, 'GPT — пример').click();
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример');
  // One command for the service and its model together.
  expect(await calls(page, 'choose_service')).toEqual([{ provider: 'chatgpt', modelId: 'chatgpt-example' }]);
  expect(await calls(page, 'select_model')).toEqual([]);
  const { state } = await inspect(page);
  expect([state.listening, state.settings.provider]).toEqual([true, 'chatgpt']);
  await expect(page.getByRole('log')).toContainText('быстрого списка');
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('the keyboard walks the list', async ({ page }) => {
  // The model of Claude chosen earlier leaves its list: its row stands there, but it is passed over.
  await choose(page, 'Claude — пример');
  await harness(page, 'removeModel', 'claude', 'claude-example');
  await choose(page, 'Gemini — пример');
  await expect(button(page)).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(list(page)).toBeVisible();
  await expect.poll(() => current(page)).toBe('Gemini — пример');
  await press(page, 'ArrowDown', 'Gemini — пример · быстро');
  await press(page, 'End', 'Подключить или настроить…');
  await press(page, 'ArrowDown', 'Подключить или настроить…');
  await press(page, 'Home', 'Никто, только расшифровка');
  await press(page, 'ArrowUp', 'Никто, только расшифровка');
  await expect(option(page, 'claude-example — нет в каталоге')).toHaveAttribute('aria-disabled', 'true');
  await press(page, 'ArrowDown', 'Claude — пример · быстро');
  await press(page, 'ArrowDown', 'GPT — пример');
  await page.keyboard.press('Escape');
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).toBeFocused();
  // Opened again, it starts from the chosen model.
  await page.keyboard.press('Enter');
  await press(page, 'ArrowUp', 'GPT — пример · быстро');
  await page.keyboard.press('Enter');
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример · быстро');
  expect((await calls(page, 'choose_service')).at(-1)).toEqual({ provider: 'chatgpt', modelId: 'chatgpt-example-fast' });
  // Tab closes it, and the focus goes on from the button.
  await page.keyboard.press('Enter');
  await expect(list(page)).toBeVisible();
  await page.keyboard.press('Tab');
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).not.toBeFocused();
  expect(await page.evaluate(() => document.activeElement !== document.body)).toBe(true);
  expect(await calls(page, 'choose_service')).toHaveLength(3);
});

test('the list tells a screen reader what is chosen and how each service is', async ({ page }) => {
  await harness(page, 'forcePhase', 'chatgpt', 'unavailable', 'Нет связи с OpenAI');
  await expect(button(page)).toHaveAttribute('aria-haspopup', 'listbox');
  await expect(button(page)).toHaveAttribute('aria-expanded', 'false');
  await open(page);
  await expect(button(page)).toHaveAttribute('aria-expanded', 'true');
  await expect(list(page).getByRole('option', { selected: true })).toHaveText(['Gemini — пример']);
  await expect(list(page).getByRole('group', { name: 'ChatGPT, не отвечает, пробую снова', exact: true }).getByRole('option')).toHaveText(['GPT — пример', 'GPT — пример · быстро']);
  await expect(list(page).getByRole('group', { name: 'Claude Code, работает', exact: true }).getByRole('option')).toHaveCount(2);
  await expect(list(page)).toBeFocused();
  await page.keyboard.press('ArrowDown');
  const row = option(page, 'Gemini — пример · быстро');
  await expect.poll(async () => await list(page).getAttribute('aria-activedescendant') === await row.getAttribute('id')).toBe(true);
});

test('an answer on its way locks the models', async ({ page }) => {
  await note(page);
  await harness(page, 'delayAnswer', 3000);
  await ask(page).click();
  await open(page);
  const notice = page.getByText('Модель можно сменить, когда закончится ответ', { exact: true });
  await expect(notice).toBeVisible();
  for (const name of ['Никто, только расшифровка', 'Claude — пример', 'Gemini — пример']) await expect(option(page, name)).toHaveAttribute('aria-disabled', 'true');
  await option(page, 'Claude — пример').click({ force: true });
  await expect(list(page)).toBeVisible();
  expect(await calls(page, 'choose_service')).toEqual([]);
  // The answer has ended: the line is gone, the rows have moved up, and the same open list takes a choice.
  await expect(notice).toHaveCount(0);
  await page.waitForTimeout(600);
  await option(page, 'Claude — пример').click();
  await expect(button(page)).toHaveText('Claude Code · Claude — пример');
});

test('a silent service keeps its models, a service without a login is one line', async ({ page }) => {
  await choose(page, 'GPT — пример');
  await expect(button(page).locator('svg')).toHaveCount(1);
  await harness(page, 'forcePhase', 'chatgpt', 'unavailable', 'Нет связи с OpenAI');
  await harness(page, 'forcePhase', 'antigravity', 'signedOut');
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример');
  await expect(button(page)).toHaveAttribute('title', 'Не отвечает, пробую снова');
  await expect(button(page)).toHaveAccessibleName('Кто отвечает: ChatGPT · GPT — пример. Не отвечает, пробую снова');
  await expect(button(page).locator('svg')).toHaveCount(2);
  await open(page);
  await expect(option(page, 'GPT — пример')).toHaveAttribute('aria-selected', 'true');
  await expect(option(page, 'GPT — пример · быстро')).not.toHaveAttribute('aria-disabled', 'true');
  await expect(list(page).getByRole('option', { name: /Gemini/ })).toHaveCount(0);
  await option(page, 'Antigravity: нужен вход').click();
  await expect(list(page)).toHaveCount(0);
  const window = page.getByRole('dialog', { name: 'Модели', exact: true });
  await expect(window.getByRole('button', { expanded: true })).toHaveAccessibleName('Подробнее: Antigravity');
  expect(await calls(page, 'choose_service')).toHaveLength(1);
});

test('twenty five models fit a small window', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  for (let number = 1; number <= 21; number++) await harness(page, 'addModel', 'claude', `claude-long-${number}`, `Claude с очень длинным названием, номер ${number}, и ещё немного слов`);
  await open(page);
  // Letters typed right after opening look for a model.
  await page.keyboard.type('номер 21');
  await expect(list(page).getByRole('option')).toHaveText([/номер 21,/, 'Подключить или настроить…']);
  await page.keyboard.press('Enter');
  await expect(button(page)).toContainText('номер 21');
  await open(page);
  const popup = await page.locator('.model-list').boundingBox();
  expect(popup.height).toBeLessThanOrEqual(650 * 0.7);
  expect(popup.y + popup.height).toBeLessThanOrEqual(650);
  expect(popup.x).toBeGreaterThanOrEqual(0);
  expect(popup.x + popup.width).toBeLessThanOrEqual(900);
  // The chosen model is the last of twenty three, and it is seen at once.
  const chosen = list(page).getByRole('option', { selected: true });
  await expect(chosen).toContainText('номер 21');
  const [row, area] = [await chosen.boundingBox(), await list(page).boundingBox()];
  expect(row.y).toBeGreaterThanOrEqual(area.y);
  expect(row.y + row.height).toBeLessThanOrEqual(area.y + area.height);
  expect(await chosen.locator('.model-name').evaluate(name => name.scrollWidth > name.clientWidth && getComputedStyle(name).textOverflow === 'ellipsis')).toBe(true);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(900);
  await page.keyboard.type('CHATGPT');
  await expect(list(page).getByRole('option')).toHaveText(['GPT — пример', 'GPT — пример · быстро', 'Подключить или настроить…']);
  await page.keyboard.type(' нет такой');
  await expect(page.getByText('Ничего не найдено', { exact: true })).toBeVisible();
  await expect(list(page).getByRole('option')).toHaveText(['Подключить или настроить…']);
});

test('nobody and back', async ({ page }) => {
  await choose(page, 'Никто, только расшифровка');
  await expect(button(page)).toHaveText('Только расшифровка');
  expect(await calls(page, 'choose_service')).toEqual([{ provider: null, modelId: null }]);
  await open(page);
  await expect(list(page).getByRole('option', { selected: true })).toHaveText(['Никто, только расшифровка']);
  await option(page, 'Gemini — пример').click();
  await expect(button(page)).toHaveText('Antigravity · Gemini — пример');
  const { settings } = (await inspect(page)).state;
  expect([settings.provider, settings.onlyTranscription]).toEqual(['antigravity', false]);
});

test('an answer waits until the choice is saved', async ({ page }) => {
  await note(page);
  await harness(page, 'delayCommand', 'choose_service', 'chatgpt', 700);
  await choose(page, 'GPT — пример');
  await expect(ask(page)).toBeDisabled();
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример');
  await expect(ask(page)).toBeEnabled();
});

test('a choice that is not saved stays as it was', async ({ page }) => {
  await harness(page, 'failNext', 'choose_service');
  await choose(page, 'Claude — пример');
  await expect(page.getByRole('alert')).toContainText('Тест: операция не удалась');
  await expect(button(page)).toHaveText('Antigravity · Gemini — пример');
  await open(page);
  await expect(list(page).getByRole('option', { selected: true })).toHaveText(['Gemini — пример']);
});

test('the spending of ChatGPT stands under its models', async ({ page }) => {
  await open(page);
  await expect(list(page)).not.toContainText('Расходуется подписка');
  await option(page, 'GPT — пример').click();
  await open(page);
  const usage = list(page).getByRole('group', { name: /^ChatGPT/ }).getByRole('option').last();
  await expect(usage).toContainText('Расходуется подписка ChatGPT');
  await usage.getByText('Лимиты', { exact: true }).click();
  await expect.poll(() => calls(page, 'open_provider_usage')).toEqual([{ provider: 'chatgpt' }]);
  await expect(list(page)).toBeVisible();
});

test('everything that takes the place of the list closes it', async ({ page }) => {
  await note(page);
  await open(page);
  await page.getByRole('heading', { name: 'История разговора', exact: true }).click();
  await expect(list(page)).toHaveCount(0);
  // A window opened over the list gives the focus back to the button once it is closed.
  for (const [take, name, close] of [[() => harness(page, 'hotkeyMenu'), 'Настройки', 'Закрыть настройки'], [() => page.keyboard.press('F1'), 'Горячие клавиши', 'Закрыть горячие клавиши']]) {
    await open(page); await take();
    const dialog = page.getByRole('dialog', { name, exact: true });
    await expect(dialog).toBeVisible();
    await expect(list(page)).toHaveCount(0);
    await dialog.getByRole('button', { name: close, exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(button(page)).toBeFocused();
    await expect(list(page)).toHaveCount(0);
  }
  // The key of an answer is not for the list.
  await open(page);
  await page.keyboard.press('Control+Enter');
  await expect(list(page)).toBeVisible();
  expect(await calls(page, 'request_answer')).toEqual([]);
  await harness(page, 'hotkeyNewRoom');
  await expect(list(page)).toHaveCount(0);
});

test('the services are asked only while the list is open', async ({ page }) => {
  const shown = async () => (await calls(page, 'show_services')).map(call => call.shown);
  await open(page);
  await expect.poll(shown).toEqual([true]);
  await page.keyboard.press('Escape');
  await expect.poll(shown).toEqual([true, false]);
  await open(page);
  await option(page, 'Подключить или настроить…').click();
  await expect(page.getByRole('dialog', { name: 'Модели', exact: true })).toBeVisible();
  await expect.poll(async () => (await shown()).at(-1)).toBe(true);
});

test('a catalog that comes while the list is open moves nothing', async ({ page }) => {
  await open(page);
  const claude = list(page).getByRole('group', { name: /^Claude Code/ }).getByRole('option');
  await option(page, 'Claude — пример · быстро').hover();
  await expect.poll(() => current(page)).toBe('Claude — пример · быстро');
  // The service puts its new model first; the list that is open puts it last.
  await harness(page, 'addModel', 'claude', 'claude-new', 'Claude — новая', true);
  await expect(claude).toHaveText(['Claude — пример', 'Claude — пример · быстро', 'Claude — новая']);
  expect(await current(page)).toBe('Claude — пример · быстро');
  for (let number = 1; number <= 6; number++) await harness(page, 'addModel', 'claude', `claude-more-${number}`, `Claude — ещё ${number}`);
  await expect(page.getByRole('combobox', { name: 'Найти модель', exact: true })).toBeFocused();
  expect(await current(page)).toBe('Claude — пример · быстро');
  await page.keyboard.press('Enter');
  await expect.poll(() => calls(page, 'choose_service')).toEqual([{ provider: 'claude', modelId: 'claude-example-fast' }]);
});

for (const [what, name, come] of [
  ['the models of the service above', 'GPT — пример', page => add(page, 'claude', 3)],
  ['the search', 'Claude — пример · быстро', page => add(page, 'antigravity', 7)],
]) test(`a press takes nothing right after ${what} moved the rows`, async ({ page }) => {
  await open(page);
  const point = await rest(page, name);
  await come(page);
  const other = await beneath(page, point, name);
  // A press that was on its way when the rows moved.
  await page.waitForTimeout(200);
  await pressHere(page);
  // The list stays and shows what a press would take now.
  await expect(list(page)).toBeVisible();
  expect(await calls(page, 'choose_service')).toEqual([]);
  await expect.poll(() => current(page)).toBe(other);
  // The person has seen it by now, so the next press counts.
  await page.waitForTimeout(600);
  await pressHere(page);
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).toContainText(other);
});

test('a screen reader names the row itself, so its press counts even when the rows have just moved', async ({ page }) => {
  await open(page);
  const point = await rest(page, 'GPT — пример');
  await add(page, 'claude', 3);
  await beneath(page, point, 'GPT — пример');
  await option(page, 'GPT — пример').evaluate(row => row.click());
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример');
});

test('a list scrolled by hand has not moved: a press counts at once', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await add(page, 'claude', 21);
  // Antigravity answers and stands last, so the list opens at its end, and the first model is reached by scrolling.
  await choose(page, 'Claude — пример');
  await expect(button(page)).toHaveText('Claude Code · Claude — пример');
});

test('the model chosen earlier keeps its place when the models of its service come', async ({ page }) => {
  await choose(page, 'Claude — пример · быстро');
  await choose(page, 'Gemini — пример');
  // As right after a start: nothing is known but the model chosen earlier.
  for (const id of ['claude-example', 'claude-example-fast']) await harness(page, 'removeModel', 'claude', id);
  await open(page);
  await rest(page, 'claude-example-fast');
  await harness(page, 'readyProviders');
  await expect(list(page).getByRole('group', { name: /^Claude Code/ }).getByRole('option')).toHaveText(['Claude — пример · быстро', 'Claude — пример']);
  // The row has not moved, so a press counts at once.
  await pressHere(page);
  await expect(list(page)).toHaveCount(0);
  expect((await calls(page, 'choose_service')).at(-1)).toEqual({ provider: 'claude', modelId: 'claude-example-fast' });
});

test('rows found by typing take a press at once', async ({ page }) => {
  await add(page, 'claude', 7);
  await open(page);
  await page.keyboard.type('GPT');
  await expect(list(page).getByRole('option')).toHaveText(['GPT — пример', 'GPT — пример · быстро', 'Подключить или настроить…']);
  await option(page, 'GPT — пример').click();
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример');
});

test('a second Enter leads to what the chosen service lacks', async ({ page }) => {
  // Its line is far below in a small window, and it is seen at once.
  await page.setViewportSize({ width: 900, height: 650 });
  await add(page, 'claude', 21);
  await harness(page, 'forcePhase', 'antigravity', 'signedOut');
  await expect(button(page)).toHaveText('Antigravity: нужен вход');
  await button(page).focus();
  await page.keyboard.press('Enter');
  await expect(list(page)).toBeVisible();
  await expect.poll(() => current(page)).toBe('AntigravityНужен вход');
  const [row, area] = [await option(page, 'Antigravity: нужен вход').boundingBox(), await list(page).boundingBox()];
  expect(row.y).toBeGreaterThanOrEqual(area.y);
  expect(row.y + row.height).toBeLessThanOrEqual(area.y + area.height);
  // «Никто» is the first row. Taken by this Enter, it would turn the answers off.
  await page.keyboard.press('Enter');
  await expect(page.getByRole('dialog', { name: 'Модели', exact: true }).getByRole('button', { expanded: true })).toHaveAccessibleName('Подробнее: Antigravity');
  expect(await calls(page, 'choose_service')).toEqual([]);
});

test('the key that opened the list chooses nothing while it is held down', async ({ page }) => {
  await button(page).focus();
  // A key that is held down comes again and again before it goes up.
  for (let time = 0; time < 4; time++) await page.keyboard.down('Enter');
  await page.keyboard.up('Enter');
  await expect(list(page)).toBeVisible();
  expect(await calls(page, 'choose_service')).toEqual([]);
  await page.keyboard.press('Enter');
  await expect(list(page)).toHaveCount(0);
  expect(await calls(page, 'choose_service')).toHaveLength(1);
});

test('a double click on the button leaves the list open, one more click closes it', async ({ page }) => {
  await button(page).dblclick();
  await expect(list(page)).toBeVisible();
  await button(page).click();
  await expect(list(page)).toHaveCount(0);
});

test('a double click chooses once and asks for no answer', async ({ page }) => {
  await note(page);
  await open(page);
  await option(page, 'Claude — пример').dblclick();
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).toHaveText('Claude Code · Claude — пример');
  expect(await calls(page, 'choose_service')).toHaveLength(1);
  expect(await calls(page, 'request_answer')).toEqual([]);
  // The second press of a double click falls on whatever lay under the list, here on the answer.
  await open(page);
  await option(page, 'GPT — пример').evaluate(async row => {
    const answer = document.querySelector('.answer-actions .button-primary');
    row.click();
    // A slow double click takes almost a second in Windows, if one sets it so, and the second press may be held down for a while.
    await new Promise(resolve => setTimeout(resolve, 1200));
    do await new Promise(requestAnimationFrame); while (answer.disabled);
    answer.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 2 }));
  });
  await expect(button(page)).toHaveText('ChatGPT · GPT — пример');
  expect(await calls(page, 'request_answer')).toEqual([]);
  // An ordinary press works as usual, and after it a double click elsewhere has both its presses again.
  await ask(page).click();
  await expect.poll(async () => (await calls(page, 'request_answer')).length).toBe(1);
  await expect(ask(page)).toBeEnabled();
  await ask(page).evaluate(answer => answer.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 2 })));
  await expect.poll(async () => (await calls(page, 'request_answer')).length).toBe(2);
});
