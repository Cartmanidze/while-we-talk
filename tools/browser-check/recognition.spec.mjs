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
const commands = async page => (await inspect(page)).calls.map(call => call.command);
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const card = page => page.getByRole('region', { name: 'Распознавание речи', exact: true });
const button = (page, name) => card(page).getByRole('button', { name, exact: true });
const settings = page => page.getByRole('dialog', { name: 'Программы и распознавание', exact: true });
const holdsFocus = page => page.evaluate(() => document.activeElement?.closest('[role="region"]')?.getAttribute('aria-label') === 'Распознавание речи');

const TOTAL = 486212372;
const offer = { stage: 'offer', unopened: null, saved: 0, total: TOTAL };
const downloading = { stage: 'downloading', saved: 212000000, total: TOTAL, retrying: false };
const NO_ANSWER = 'Сайт с моделью не отвечает. Проверь интернет. Если другие сайты открываются, включи или выключи VPN.';

/** Puts a card on the screen and waits until its button answers: see SETTLE in recognition-card.tsx. */
async function show(page, state) { await harness(page, 'recognition', state); await page.waitForTimeout(450); }
async function createRoom(page) {
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
}

test('a new person sees one button with the size of the download', async ({ page }) => {
  await harness(page, 'firstRun');
  await show(page, offer);
  await expect(card(page)).toContainText('Расшифровка ещё не установлена');
  await expect(card(page).getByRole('button')).toHaveCount(1);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await createRoom(page);
  await expect(page.locator('.listening-status')).toHaveText('Расшифровка не установлена');
  await button(page, 'Установить расшифровку · 486 МБ').click();
  await expect(card(page)).toContainText('Скачиваю модель распознавания');
  expect(await calls(page, 'install_recognition')).toEqual([{ fresh: false }]);
  // Nothing was asked of any service, and none of them was looked at.
  expect(await commands(page)).toEqual(['create_room', 'install_recognition']);
});

test('the download shows how far it is and can be cancelled', async ({ page }) => {
  await show(page, downloading);
  const bar = card(page).getByRole('progressbar', { name: 'Загрузка модели', exact: true });
  await expect(bar).toHaveAttribute('aria-valuenow', '212');
  await expect(bar).toHaveAttribute('aria-valuemax', '486');
  await expect(card(page)).toContainText('212 из 486 МБ');
  await harness(page, 'recognition', { ...downloading, retrying: true });
  await expect(card(page)).toContainText('Связь прервалась, пробую снова…');
  await button(page, 'Отменить').click();
  expect(await calls(page, 'cancel_recognition_install')).toHaveLength(1);
  await expect(button(page, 'Продолжить загрузку · 274 МБ')).toBeVisible();
  await expect(card(page)).toContainText('Скачано 212 из 486 МБ.');
});

test('a failed download tells why and goes on', async ({ page }) => {
  await show(page, { stage: 'downloadFailed', reason: NO_ANSWER, saved: 212000000, total: TOTAL });
  await expect(card(page)).toContainText('Не удалось скачать модель');
  await expect(card(page)).toContainText(NO_ANSWER);
  await expect(card(page)).toContainText('Скачано 212 из 486 МБ, эта часть сохранена.');
  await expect(page.getByRole('alert')).toHaveCount(0);
  await button(page, 'Повторить').click();
  expect(await calls(page, 'install_recognition')).toEqual([{ fresh: false }]);
  await expect(button(page, 'Отменить')).toBeVisible();
});

test('every remedy has its button', async ({ page }) => {
  const failed = remedy => ({ stage: 'startFailed', reason: 'Причина словами.', remedy });
  await show(page, failed('settings'));
  await button(page, 'Открыть настройки').click();
  // The section is open, and the model, which this reason is about, is ready for typing.
  await expect(settings(page).getByRole('combobox', { name: 'Модель распознавания', exact: true })).toBeFocused();
  await settings(page).getByRole('button', { name: 'Закрыть', exact: true }).click();
  await expect(settings(page)).toBeHidden();
  expect(await commands(page)).toEqual([]);
  await show(page, failed('journal'));
  await button(page, 'Открыть журнал').click();
  expect(await commands(page)).toEqual(['open_journal_folder']);
  await button(page, 'Повторить').click();
  await expect(card(page)).toContainText('Включаю распознавание…');
  await show(page, failed('builtInPython'));
  await button(page, 'Включить встроенный Python').click();
  await expect(card(page)).toContainText('Включаю распознавание…');
  await show(page, failed('downloadAgain'));
  await button(page, 'Скачать модель заново').click();
  await expect(card(page)).toContainText('Скачиваю модель распознавания');
  expect(await commands(page)).toEqual(['open_journal_folder', 'retry_recognition', 'use_built_in_python', 'install_recognition']);
  expect(await calls(page, 'install_recognition')).toEqual([{ fresh: true }]);
});

test('a second press right after the first does not cancel', async ({ page }) => {
  await show(page, offer);
  await card(page).getByRole('button').dblclick();
  await expect(button(page, 'Отменить')).toBeVisible();
  expect(await commands(page)).toEqual(['install_recognition']);
  await page.waitForTimeout(500);
  await button(page, 'Отменить').click();
  await expect(button(page, 'Установить расшифровку · 486 МБ')).toBeVisible();
  expect(await commands(page)).toEqual(['install_recognition', 'cancel_recognition_install']);
  // Two quick presses of Enter, then the key held down until long after the button has got its new work.
  for (const held of [false, true]) {
    await harness(page, 'reset');
    await show(page, offer);
    await card(page).getByRole('button').focus();
    if (held) await page.keyboard.down('Enter');
    else { await page.keyboard.press('Enter'); await page.keyboard.press('Enter'); }
    await expect(button(page, 'Отменить')).toBeVisible();
    if (held) {
      await page.waitForTimeout(500);
      for (let repeat = 0; repeat < 3; repeat++) await page.keyboard.down('Enter');
      await page.keyboard.up('Enter');
    }
    expect(await commands(page)).toEqual(['install_recognition']);
  }
  await page.waitForTimeout(500);
  await page.keyboard.press('Enter');
  await expect(button(page, 'Установить расшифровку · 486 МБ')).toBeVisible();
});

test('the keyboard stays on the card', async ({ page }) => {
  await show(page, offer);
  await card(page).getByRole('button').focus();
  await page.keyboard.press('Enter');
  await expect(button(page, 'Отменить')).toBeFocused();
  // The person looks at another window meanwhile. All the page hears of it is this event: the button stays the active element.
  await button(page, 'Отменить').dispatchEvent('focusout');
  for (const state of [{ ...downloading, retrying: true }, { stage: 'checking' }, { stage: 'starting' }]) {
    await harness(page, 'recognition', state);
    await expect.poll(() => holdsFocus(page), state.stage).toBe(true);
  }
  await show(page, { stage: 'startFailed', reason: 'Файлы модели повреждены.', remedy: 'downloadAgain' });
  expect(await holdsFocus(page)).toBe(true);
  await page.keyboard.press('Tab');
  await expect(button(page, 'Скачать модель заново')).toBeFocused();
  // This button is gone in the next state, and the focus must not fall out of the card with it.
  await page.keyboard.press('Enter');
  await expect(button(page, 'Отменить')).toBeFocused();
  expect(await calls(page, 'install_recognition')).toEqual([{ fresh: false }, { fresh: true }]);
});

test('a card that appears or changes takes no focus from the person', async ({ page }) => {
  await createRoom(page);
  const note = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await note.fill('Пишу заметку');
  for (const state of [offer, downloading, { stage: 'checking' }, { stage: 'startFailed', reason: 'Причина.', remedy: null }, null]) {
    await harness(page, 'recognition', state);
    await expect(note).toBeFocused();
  }
});

test('only a change of state is announced', async ({ page }) => {
  // With a room open the line under the listening button announces its changes too.
  await createRoom(page);
  await show(page, { ...downloading, saved: 10000000 });
  const status = card(page).getByRole('status');
  const line = page.locator('.listening-status');
  await expect(status).toHaveText('Скачиваю модель распознавания');
  await expect(line).toHaveText('Скачиваю модель: 2 %');
  await page.evaluate(() => {
    window.announced = [];
    const heard = node => !(node.nodeType === Node.ELEMENT_NODE ? node : node.parentElement).closest('[aria-hidden="true"]');
    const observer = new MutationObserver(changes => window.announced.push(...changes.filter(change => heard(change.target)).map(change => change.target.textContent)));
    for (const region of document.querySelectorAll('[role="status"]')) observer.observe(region, { childList: true, characterData: true, subtree: true });
  });
  for (const saved of [50000000, 212000000, 400000000]) await harness(page, 'recognition', { ...downloading, saved });
  await expect(card(page)).toContainText('400 из 486 МБ');
  await expect(line).toHaveText('Скачиваю модель: 82 %');
  expect(await page.evaluate(() => window.announced)).toEqual([]);
  await harness(page, 'recognition', { stage: 'checking' });
  await expect(status).toHaveText('Проверяю скачанное…');
  expect((await page.evaluate(() => window.announced)).length).toBeGreaterThan(0);
});

test('the place that announces is there before the first card', async ({ page }) => {
  // A screen reader follows only the regions it has seen; one that comes together with its words may stay silent.
  await expect(card(page)).toHaveCount(0);
  const before = await page.locator('main [role="status"]').first().elementHandle();
  expect(await before.textContent()).toBe('');
  await harness(page, 'recognition', offer);
  await expect(card(page)).toBeVisible();
  expect(await before.textContent()).toContain('Расшифровка ещё не установлена');
});

test('listening waits for recognition', async ({ page }) => {
  await createRoom(page);
  const start = page.getByRole('button', { name: 'Начать расшифровку', exact: true });
  await expect(start).toBeEnabled();
  await harness(page, 'recognition', offer);
  await expect(start).toBeDisabled();
  await expect(start).toHaveAttribute('title', 'Расшифровка пока не работает. Что сделать, написано вверху окна.');
  await harness(page, 'recognition', downloading);
  await expect(page.locator('.listening-status')).toHaveText('Скачиваю модель: 44 %');
  await harness(page, 'recognition', null);
  await expect(card(page)).toHaveCount(0);
  await expect(start).toBeEnabled();
  await expect(page.locator('.listening-status')).toHaveText('Можно начинать');
});

test('the smallest window holds the card and the room', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await harness(page, 'speech', 'system', 'Последняя фраза разговора.');
  const long = `C:\\Users\\Человек\\AppData\\Local\\${'ОченьДлиннаяПапкаБезПробелов'.repeat(5)}\\python.exe`;
  for (const state of [
    { stage: 'startFailed', reason: `Python не найден: ${long}. Этот путь указан в настройках.`, remedy: 'builtInPython' },
    { stage: 'downloadFailed', reason: 'Не удалось проверить защищённое соединение с сайтом. Проверь дату на компьютере. Иногда мешает антивирус, который проверяет трафик.', saved: 212000000, total: TOTAL },
    { ...offer, unopened: 'large-v3-turbo', saved: 212000000 },
    downloading,
  ]) {
    await harness(page, 'recognition', state);
    await expect(card(page)).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(900);
    expect(await page.locator('main').evaluate(element => element.scrollWidth - element.clientWidth), state.stage).toBeLessThanOrEqual(0);
    expect(await card(page).evaluate(element => [element.scrollWidth - element.clientWidth, element.scrollHeight - element.clientHeight]), state.stage).toEqual([0, 0]);
    for (const one of await card(page).getByRole('button').all()) await expect(one).toBeInViewport({ ratio: 1 });
    await expect(page.getByText('Последняя фраза разговора.', { exact: true })).toBeInViewport({ ratio: 1 });
  }
  // What no longer fits under the card is a turn of the wheel away.
  const save = page.getByRole('button', { name: 'Сохранить реплику', exact: true });
  await page.mouse.move(700, 60);
  await page.mouse.wheel(0, 600);
  await expect(save).toBeInViewport({ ratio: 1 });
});

test('the settings explain auto', async ({ page }) => {
  const python = '"auto" - встроенный, ставить ничего не нужно. Свой путь нужен, только если ты сам настроил Python с пакетом faster-whisper.';
  const nvidia = '"auto" - распознавание на процессоре. Чтобы включить видеокарту NVIDIA, укажи папку, в которой есть nvidia\\cublas\\bin и nvidia\\cudnn\\bin.';
  const open = async () => {
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('button', { name: 'Программы и распознавание' }).click();
    if (!await settings(page).getByRole('textbox', { name: 'Python для Whisper', exact: true }).isVisible()) await settings(page).getByText('Распознавание речи', { exact: true }).click();
    await expect(settings(page).getByRole('textbox', { name: 'Python для Whisper', exact: true })).toHaveValue('auto');
  };
  await open();
  await expect(settings(page).getByRole('textbox', { name: 'Python для Whisper', exact: true })).toHaveAccessibleDescription(python);
  await expect(settings(page).getByRole('textbox', { name: 'Папка с библиотеками NVIDIA', exact: true })).toHaveAccessibleDescription(nvidia);
  await settings(page).getByRole('button', { name: 'Закрыть', exact: true }).click();
  await harness(page, 'platform', 'linux');
  await open();
  await expect(settings(page)).not.toContainText('встроенный');
  await expect(settings(page)).not.toContainText('NVIDIA');
});
