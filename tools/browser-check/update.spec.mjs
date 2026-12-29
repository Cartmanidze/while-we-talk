import { test, expect } from '@playwright/test';

test.beforeEach(async ({ page }) => { await page.goto('/tools/browser-check/harness.html'); });

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const pressed = async page => (await harness(page, 'inspect')).calls.filter(call => call.command === 'update_action').map(call => call.args.action);
const rooms = page => page.getByRole('complementary', { name: 'Комнаты', exact: true });
const notice = page => rooms(page).getByRole('region', { name: 'Обновление', exact: true });
const settings = page => page.getByRole('dialog', { name: 'Настройки', exact: true });
const button = (place, name) => place.getByRole('button', { name, exact: true });

const newer = (stage, more = {}) => ({ stage, version: '0.16.0', bytes: 133136133, byHand: false, ...more });
/** Puts a state of the update on the screen and waits until its buttons answer: see SETTLE in use-steady-buttons.ts. */
async function show(page, update) { await harness(page, 'update', update); await page.waitForTimeout(450); }

test('the settings name the version of the app and ask for a newer one', async ({ page }) => {
  await button(page, 'Настройки').click();
  await expect(settings(page).getByText('While We Talk 0.9.1', { exact: true })).toBeVisible();
  await page.waitForTimeout(450);
  await button(settings(page), 'Проверить обновления').click();
  await expect(settings(page)).toContainText('Проверяю обновления…');
  await show(page, { stage: 'latest', byHand: false });
  await expect(settings(page)).toContainText('Это последняя версия');
  await button(settings(page), 'Что нового').click();
  await show(page, { stage: 'checkFailed', reason: 'GitHub не отвечает. Проверь интернет.', byHand: false });
  await expect(settings(page)).toContainText('GitHub не отвечает. Проверь интернет.');
  await button(settings(page), 'Повторить').click();
  expect(await pressed(page)).toEqual(['check', 'news', 'check']);
  await expect(notice(page)).toHaveCount(0);
});

test('from the offer to the restart', async ({ page }) => {
  await expect(notice(page)).toHaveCount(0);
  await show(page, newer('offer'));
  // The second press of a double click must not fall on the cross, which comes in its place.
  await button(notice(page), 'Обновить до 0.16.0').dblclick();
  await expect(notice(page)).toContainText('Скачиваю обновление: 0%');
  expect(await pressed(page)).toEqual(['install']);
  expect(await page.evaluate(() => String(getSelection())), 'nor choose a word there').toBe('');
  await harness(page, 'update', newer('downloading', { saved: 60000000, retrying: false }));
  await expect(notice(page)).toContainText('Скачиваю обновление: 45%');
  await expect(notice(page).getByRole('progressbar', { name: 'Загрузка обновления' })).toHaveAttribute('aria-valuenow', '45');
  await harness(page, 'update', newer('downloading', { saved: 60000000, retrying: true }));
  await expect(notice(page)).toContainText('Связь прервалась, пробую снова: 45%');
  await show(page, newer('verifying'));
  await expect(notice(page)).toContainText('Проверяю обновление…');
  await show(page, newer('ready'));
  await expect(notice(page)).toContainText('Или закрой приложение: обновление поставится само.');
  await button(notice(page), 'Перезапустить и обновить').click();
  expect(await pressed(page)).toEqual(['install', 'restart']);
});

test('a download is cancelled beside the rooms and in the settings', async ({ page }) => {
  await show(page, newer('downloading', { saved: 60000000, retrying: false }));
  await button(notice(page), 'Отменить загрузку обновления').click();
  await expect(button(notice(page), 'Обновить до 0.16.0')).toBeVisible();
  await show(page, newer('downloading', { saved: 60000000, retrying: false }));
  await button(page, 'Настройки').click();
  await page.waitForTimeout(450);
  await expect(settings(page)).toContainText('Скачиваю обновление: 45%');
  await button(settings(page), 'Отменить').click();
  await expect(button(settings(page), 'Обновить до 0.16.0')).toBeVisible();
  expect(await pressed(page)).toEqual(['cancel', 'cancel']);
});

test('a talk is not cut short by the restart', async ({ page }) => {
  const restart = button(notice(page), 'Перезапустить и обновить');
  await button(page, 'Создать комнату').click();
  await show(page, newer('ready'));
  await button(page, 'Начать расшифровку').click();
  await expect(restart).toBeDisabled();
  await expect(restart).toHaveAttribute('title', 'Сначала останови расшифровку');
  // The keyboard still finds it, and with it the reason.
  await restart.focus();
  await expect(restart).toBeFocused();
  await page.keyboard.press('Enter');
  expect(await pressed(page)).toEqual([]);
  await button(page, 'Настройки').click();
  await expect(button(settings(page), 'Перезапустить и обновить')).toBeDisabled();
  await button(settings(page), 'Закрыть настройки').click();
  await button(page, 'Остановить расшифровку').click();
  await expect(restart).toBeEnabled();
});

test('a failure stays with its reason and its button', async ({ page }) => {
  await show(page, newer('downloadFailed', { reason: 'На диске C: не хватает места: освободи ещё 300 МБ.' }));
  await expect(notice(page)).toContainText('Обновление не скачалось.');
  await expect(notice(page)).toContainText('На диске C: не хватает места: освободи ещё 300 МБ.');
  await button(notice(page), 'Повторить').click();
  await expect(notice(page)).toContainText('Скачиваю обновление');
  await show(page, newer('notInstalled', { reason: '' }));
  await expect(notice(page)).toContainText('скачай установщик');
  await show(page, newer('notInstalled', { reason: 'На диске C: не хватает места: освободи ещё 200 МБ.' }));
  await expect(notice(page)).toContainText('освободи ещё 200 МБ');
  await expect(notice(page)).toContainText('Обновление до 0.16.0 не поставилось.');
  await button(notice(page), 'Повторить').click();
  await expect(button(notice(page), 'Перезапустить и обновить')).toBeVisible();
  expect(await pressed(page)).toEqual(['install', 'install']);
});

test('a screen reader hears of a newer version from a place it already knows', async ({ page }) => {
  // The list of rooms has other places of this kind; this one is empty and still in the tree.
  const place = rooms(page).locator('.rooms-local-note').getByRole('status');
  await expect(place).toHaveCount(1);
  await expect(place).toHaveText('');
  const before = await place.elementHandle();
  await show(page, newer('offer'));
  await expect(place).toHaveText('Вышла версия 0.16.0');
  await show(page, newer('ready'));
  await expect(place).toHaveText('Обновление скачано');
  expect(await place.evaluate((now, before) => now === before, before), 'the same element').toBe(true);
  // Others see it from the button alone: the line is cut to one point.
  expect(await place.evaluate(element => element.parentElement.getBoundingClientRect().width)).toBe(1);
});

test('the folded panel keeps a sign, and it opens the panel', async ({ page }) => {
  await show(page, newer('downloading', { saved: 60000000, retrying: false }));
  await button(page, 'Свернуть список комнат').click();
  await expect(rooms(page).getByText('Скачиваю обновление')).toHaveCount(0);
  await button(rooms(page), 'Скачиваю обновление: 45%').click();
  await expect(notice(page)).toContainText('Скачиваю обновление: 45%');
  expect(await pressed(page)).toEqual([]);
});

test('the keyboard goes on where the button was', async ({ page }) => {
  await show(page, newer('offer'));
  await button(notice(page), 'Обновить до 0.16.0').focus();
  await page.keyboard.press('Enter');
  await expect(button(notice(page), 'Отменить загрузку обновления')).toBeFocused();
  await show(page, newer('ready'));
  await expect(button(notice(page), 'Перезапустить и обновить')).toBeFocused();
});

test('a copy that does not replace itself sends to the page', async ({ page }) => {
  await show(page, newer('offer', { byHand: true }));
  await button(notice(page), 'Вышла версия 0.16.0').click();
  await button(page, 'Настройки').click();
  await expect(button(settings(page), 'Вышла версия 0.16.0')).toBeVisible();
  await expect(button(settings(page), 'Что нового')).toHaveCount(0);
  expect(await pressed(page)).toEqual(['install']);
});

test('in the smallest window the rooms keep their place, and the reason is in a hint and in the settings', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await button(page, 'Создать комнату').click();
  for (const update of [newer('offer'), newer('downloading', { saved: 60000000, retrying: true }), newer('ready'), newer('downloadFailed', { reason: 'На диске C: не хватает места: освободи ещё 300 МБ.' })]) {
    await show(page, update);
    const wide = await rooms(page).evaluate(panel => panel.scrollWidth - panel.clientWidth);
    expect(wide, update.stage).toBeLessThanOrEqual(0);
    await expect(button(page, 'Настройки')).toBeInViewport();
    const list = await page.getByLabel('Сохранённые комнаты').evaluate(element => element.clientHeight);
    expect(list, `the list of rooms beside ${update.stage}`).toBeGreaterThan(100);
  }
  const reason = 'На диске C: не хватает места: освободи ещё 300 МБ.';
  await expect(notice(page)).toHaveAttribute('title', reason);
  await button(page, 'Настройки').click();
  await expect(settings(page).getByText(reason)).toBeVisible();
});
