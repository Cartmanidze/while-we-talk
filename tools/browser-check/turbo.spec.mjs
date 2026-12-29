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
const pressed = async page => (await harness(page, 'inspect')).calls.filter(call => call.command === 'turbo_action').map(call => call.args.action);
const commands = async page => (await harness(page, 'inspect')).calls.map(call => call.command);
const main = page => page.getByRole('main');
const settings = page => page.getByRole('dialog', { name: 'Программы и распознавание', exact: true });
const card = page => main(page).getByRole('region', { name: 'Turbo', exact: true });
/** The two models in the settings. */
const block = page => settings(page).getByRole('region', { name: 'Turbo', exact: true });
const usual = page => settings(page).getByRole('region', { name: 'Обычная модель', exact: true });
const recognition = page => page.getByRole('region', { name: 'Распознавание речи', exact: true });
const button = (place, name) => place.getByRole('button', { name, exact: true });

const TOTAL = 2174828879;
const NAME = 'NVIDIA GeForce RTX 5060 Laptop GPU';
const offer = { stage: 'offer', name: NAME, saved: 0, total: TOTAL };
const downloading = { stage: 'downloading', saved: 950000000, total: TOTAL, retrying: false };
const failed = { stage: 'failed', reason: 'Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают.', again: false };
const working = { stage: 'working', name: NAME };

/** Puts a state of Turbo on the screen and waits until its buttons answer: see SETTLE in use-steady-buttons.ts. */
async function show(page, turbo) { await harness(page, 'turbo', turbo); await page.waitForTimeout(450); }
async function createRoom(page) {
  await button(page, 'Создать комнату').click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
}
async function openSettings(page) {
  await button(page, 'Настройки').click();
  await page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('button', { name: 'Программы и распознавание' }).click();
  await expect(usual(page)).toBeVisible();
}

test('the card offers Turbo, and its button starts the download', async ({ page }) => {
  await show(page, offer);
  await expect(card(page)).toContainText('Расшифровка может быть точнее');
  await button(card(page), 'лицензии NVIDIA').click();
  expect(await commands(page)).toEqual(['open_nvidia_license']);
  // The second press of a double click must not fall on "Отменить", which takes the place of the button.
  await button(card(page), 'Установить Turbo · 2,2 ГБ').dblclick();
  await expect(card(page)).toContainText('Скачиваю Turbo');
  expect(await pressed(page)).toEqual(['install']);
  await page.waitForTimeout(450);
  await button(card(page), 'Отменить').click();
  await expect(button(card(page), 'Установить Turbo · 2,2 ГБ')).toBeVisible();
  expect(await pressed(page)).toEqual(['install', 'cancel']);
});

test('the card that is put off goes away, and the settings keep the offer', async ({ page }) => {
  await show(page, offer);
  await button(card(page), 'Не сейчас').click();
  await expect(card(page)).toHaveCount(0);
  expect(await pressed(page)).toEqual(['dismiss']);
  await openSettings(page);
  await expect(button(block(page), 'Установить Turbo · 2,2 ГБ')).toBeVisible();
  await expect(button(block(page), 'Не сейчас')).toHaveCount(0);
  await page.waitForTimeout(450);
  await button(block(page), 'лицензии NVIDIA').click();
  expect((await commands(page)).at(-1)).toBe('open_nvidia_license');
});

test('the card of recognition itself comes first, and during a talk there is none', async ({ page }) => {
  await createRoom(page);
  await show(page, offer);
  await expect(card(page)).toBeVisible();
  await harness(page, 'recognition', { stage: 'startFailed', reason: 'Распознавание не ответило вовремя.', remedy: 'journal' });
  await expect(recognition(page)).toBeVisible();
  await expect(card(page)).toHaveCount(0);
  await harness(page, 'recognition', null);
  await expect(card(page)).toBeVisible();
  await button(page, 'Начать расшифровку').click();
  await expect(button(page, 'Остановить расшифровку')).toBeVisible();
  await expect(card(page)).toHaveCount(0);
  await button(page, 'Остановить расшифровку').click();
  await expect(card(page)).toBeVisible();
});

test('the download shows how far it is', async ({ page }) => {
  await show(page, downloading);
  const bar = card(page).getByRole('progressbar', { name: 'Загрузка Turbo', exact: true });
  await expect(bar).toHaveAttribute('aria-valuetext', '0,9 из 2,2 ГБ');
  await expect(bar).toHaveAttribute('aria-valuenow', '950');
  await expect(card(page)).toContainText('0,9 из 2,2 ГБ');
  // The numbers are not among the words that a screen reader reads out.
  await expect(card(page).getByRole('status')).toHaveText('Скачиваю Turbo');
  await harness(page, 'turbo', { ...downloading, retrying: true });
  await expect(card(page)).toContainText('Связь прервалась, пробую снова…');
});

test('a card that let down can be tried again or switched off', async ({ page }) => {
  await show(page, failed);
  await expect(card(page)).toContainText(failed.reason);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await button(card(page), 'Повторить').click();
  await expect(card(page)).toContainText('Включаю Turbo…');
  await show(page, failed);
  await button(card(page), 'Выключить Turbo').click();
  await expect(card(page)).toHaveCount(0);
  await show(page, { ...failed, reason: 'Файлы Turbo повреждены.', again: true });
  await button(card(page), 'Скачать заново').click();
  await expect(card(page)).toContainText('Скачиваю Turbo');
  expect(await pressed(page)).toEqual(['retry', 'switchOff', 'downloadAgain']);
});

test('the keyboard stays on the card', async ({ page }) => {
  await show(page, failed);
  await button(card(page), 'Повторить').focus();
  await page.keyboard.press('Enter');
  const holds = () => page.evaluate(() => document.activeElement?.closest('[role="region"]')?.getAttribute('aria-label'));
  await expect(card(page)).toContainText('Включаю Turbo…');
  await expect.poll(holds).toBe('Turbo');
  await show(page, failed);
  expect(await holds()).toBe('Turbo');
  await page.keyboard.press('Tab');
  await expect(button(card(page), 'Выключить Turbo')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(button(card(page), 'Повторить')).toBeFocused();
  // Recognition starts anew for another reason: the button rests, and the focus stays on it.
  await harness(page, 'turbo', { ...failed, locked: true });
  await expect(button(card(page), 'Повторить')).toBeDisabled();
  await expect(button(card(page), 'Повторить')).toBeFocused();
  const before = await pressed(page);
  await page.keyboard.press('Enter');
  expect(await pressed(page)).toEqual(before);
});

test('a card that appears or changes takes no focus from the person', async ({ page }) => {
  await createRoom(page);
  const note = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await note.fill('Пишу заметку');
  for (const turbo of [offer, downloading, { stage: 'checkingCard' }, failed, null]) {
    await harness(page, 'turbo', turbo);
    await expect(note).toBeFocused();
  }
});

test('the settings switch Turbo off and on', async ({ page }) => {
  await show(page, working);
  await expect(card(page)).toHaveCount(0);
  await openSettings(page);
  await expect(block(page)).toContainText('Работает');
  await expect(block(page)).toContainText(`На видеокарте ${NAME}.`);
  await expect(usual(page)).toContainText('Запасная: если видеокарта подведёт, расшифровка продолжится на процессоре.');
  await expect(usual(page)).not.toContainText('Работает');
  await page.waitForTimeout(450);
  // One of the two works, so the button of the other is what switches it off.
  await button(usual(page), 'Включить').click();
  await expect(block(page)).toContainText('Установлена, но выключена.');
  await expect(usual(page)).toContainText('Работает');
  await expect(usual(page)).toContainText('На процессоре этого компьютера.');
  await page.waitForTimeout(450);
  await button(block(page), 'Включить').click();
  await expect(block(page)).toContainText('Включаю Turbo…');
  await expect(usual(page)).toContainText('Запасная');
  expect(await pressed(page)).toEqual(['switchOff', 'switchOn']);
  // Nothing of it waits for "Сохранить".
  expect(await commands(page)).toEqual(['turbo_action', 'turbo_action']);
});

test('the removal asks once and says what it costs', async ({ page }) => {
  await show(page, working);
  await openSettings(page);
  await page.waitForTimeout(450);
  // The second press of a double click must not answer the question.
  await button(block(page), 'Удалить · 2,4 ГБ').dblclick();
  await expect(block(page)).toContainText('Удалить Turbo?');
  await expect(block(page)).toContainText('Чтобы вернуть её, придётся снова скачать 2,2 ГБ.');
  await page.waitForTimeout(450);
  await button(block(page), 'Отмена').click();
  await expect(block(page)).toContainText('На видеокарте');
  expect(await pressed(page)).toEqual([]);
  await page.waitForTimeout(450);
  await button(block(page), 'Удалить · 2,4 ГБ').click();
  // A question left without an answer is not there the next time.
  await button(settings(page), 'Закрыть').click();
  await openSettings(page);
  await expect(block(page)).toContainText('На видеокарте');
  await page.waitForTimeout(450);
  await button(block(page), 'Удалить · 2,4 ГБ').click();
  await page.waitForTimeout(450);
  await button(block(page), 'Удалить').click();
  await expect(button(block(page), 'Установить Turbo · 2,2 ГБ')).toBeVisible();
  expect(await pressed(page)).toEqual(['remove']);
  await button(settings(page), 'Закрыть').click();
  await expect(card(page)).toHaveCount(0);
});

test('two quick presses of Enter do not answer the question about the removal', async ({ page }) => {
  await show(page, working);
  await openSettings(page);
  await page.waitForTimeout(450);
  await button(block(page), 'Удалить · 2,4 ГБ').focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await expect(block(page)).toContainText('Удалить Turbo?');
  await expect(button(block(page), 'Удалить')).toBeFocused();
  expect(await pressed(page)).toEqual([]);
  await page.waitForTimeout(450);
  await page.keyboard.press('Enter');
  await expect(button(block(page), 'Установить Turbo · 2,2 ГБ')).toBeVisible();
  expect(await pressed(page)).toEqual(['remove']);
});

test('during a talk only a download can be stopped', async ({ page }) => {
  await createRoom(page);
  await show(page, working);
  await button(page, 'Начать расшифровку').click();
  await openSettings(page);
  await expect(button(usual(page), 'Включить')).toBeDisabled();
  await expect(button(block(page), 'Удалить · 2,4 ГБ')).toBeDisabled();
  await show(page, downloading);
  await expect(button(block(page), 'Отменить')).toBeEnabled();
  await button(block(page), 'Отменить').click();
  await expect(button(block(page), 'Установить Turbo · ещё 1,3 ГБ')).toBeDisabled();
  expect(await pressed(page)).toEqual(['cancel']);
  await show(page, { stage: 'waiting' });
  await expect(block(page)).toContainText('Включится, когда закончится расшифровка.');
});

test('a talk that starts under the question leaves only the way back', async ({ page }) => {
  await show(page, working);
  await openSettings(page);
  await page.waitForTimeout(450);
  await button(block(page), 'Удалить · 2,4 ГБ').click();
  // The hotkey starts a talk with the settings open.
  await show(page, { ...working, locked: true });
  await expect(button(block(page), 'Удалить')).toBeDisabled();
  await button(block(page), 'Отмена').click();
  await expect(block(page)).toContainText('На видеокарте');
  expect(await pressed(page)).toEqual([]);
  // The question goes with the state in which it was asked: nothing can be removed while Turbo starts.
  await show(page, working);
  await button(block(page), 'Удалить · 2,4 ГБ').click();
  await expect(block(page)).toContainText('Удалить Turbo?');
  await harness(page, 'turbo', { stage: 'starting' });
  await expect(block(page)).toContainText('Включаю Turbo…');
  await expect(block(page).getByRole('button')).toHaveCount(0);
});

test('the settings say why Turbo cannot be installed here', async ({ page }) => {
  await show(page, { stage: 'noCard' });
  await expect(card(page)).toHaveCount(0);
  await openSettings(page);
  await expect(block(page)).toContainText('работает только на видеокарте NVIDIA');
  await expect(block(page).getByRole('button')).toHaveCount(0);
  // The model that works comes first then.
  const above = async (first, second) => expect((await first.boundingBox()).y).toBeLessThan((await second.boundingBox()).y);
  await above(usual(page), block(page));
  await harness(page, 'turbo', { stage: 'oldDriver' });
  await expect(block(page)).toContainText('нужно обновить драйвер NVIDIA: подойдёт версия 528.33 или новее.');
  await harness(page, 'turbo', { stage: 'oldCard' });
  await expect(block(page)).toContainText('нужна видеокарта NVIDIA GTX 16, RTX 20 или новее, с памятью от 4 ГБ.');
  await harness(page, 'turbo', offer);
  await above(block(page), usual(page));
  // In Linux there is one model.
  await harness(page, 'turbo', null);
  await expect(block(page)).toHaveCount(0);
  await expect(usual(page)).toContainText('Работает');
});

test('Turbo from the settings brings the usual model first where there is none', async ({ page }) => {
  await harness(page, 'recognition', { stage: 'offer', unopened: false, saved: 0, total: 486212372 });
  await show(page, offer);
  await openSettings(page);
  await page.waitForTimeout(450);
  await button(block(page), 'Установить Turbo · 2,7 ГБ').click();
  await expect(block(page)).toContainText('Скачается сразу после обычной модели.');
  await expect(usual(page)).toContainText('Скачиваю обычную модель');
  await expect(button(usual(page), 'Отменить')).toBeEnabled();
  expect(await commands(page)).toEqual(['turbo_action']);
  await harness(page, 'recognition', null);
  await expect(usual(page)).toContainText('Работает');
  await expect(block(page)).toContainText('Скачиваю Turbo');
});

test('the smallest window holds the card and the room', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await harness(page, 'speech', 'system', 'Последняя фраза разговора.');
  for (const turbo of [{ ...offer, saved: 950000000 }, downloading, { ...failed, again: true },
    { stage: 'downloadFailed', reason: 'Не удалось проверить защищённое соединение с сайтом. Проверь дату на компьютере. Иногда мешает антивирус, который проверяет трафик.', saved: 950000000, total: TOTAL }]) {
    await harness(page, 'turbo', turbo);
    await expect(card(page)).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(900);
    expect(await card(page).evaluate(element => [element.scrollWidth - element.clientWidth, element.scrollHeight - element.clientHeight]), turbo.stage).toEqual([0, 0]);
    for (const one of await card(page).getByRole('button').all()) await expect(one).toBeInViewport({ ratio: 1 });
    await expect(page.getByText('Последняя фраза разговора.', { exact: true })).toBeInViewport({ ratio: 1 });
  }
  // The block with all its buttons fits into the settings.
  await harness(page, 'turbo', failed);
  await openSettings(page);
  expect(await settings(page).evaluate(element => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(0);
  expect(await block(page).evaluate(element => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(0);
});
