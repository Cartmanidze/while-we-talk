import { test, expect } from '@playwright/test';
import fs from 'node:fs/promises';
import path from 'node:path';

test.beforeEach(async ({ page }) => {
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    return url.hostname === '127.0.0.1' ? route.continue() : route.abort();
  });
  await page.goto('/tools/browser-check/harness.html');
  await expect(page.getByRole('button', { name: 'Создать комнату', exact: true })).toBeEnabled();
});

async function createRoom(page) {
  await page.getByRole('button', { name: 'Новая комната', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
}
async function addMessage(page, text) {
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill(text);
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('log', { name: 'История комнаты' })).toContainText(text);
}
async function inspected(page) { return page.evaluate(() => window.__SOBESEDNIK_TEST__.inspect()); }

test('writing reports and build outputs does not reload a draft', async ({ page }) => {
  await createRoom(page);
  const input = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await input.fill('Черновик остаётся при записи отчёта проверки.');
  let reloads = 0; page.on('domcontentloaded', () => reloads++);
  const project = path.resolve(import.meta.dirname, '../..');
  const suffix = `watch-probe-${crypto.randomUUID()}.html`;
  const probes = [path.join(project, 'artifacts', suffix), path.join(project, 'src-tauri', 'target', suffix)];
  try {
    for (const probe of probes) await fs.writeFile(probe, '<!doctype html><p>test-only output</p>', { flag: 'wx' });
    await page.waitForTimeout(1000);
    expect(reloads).toBe(0);
    await expect(input).toHaveValue('Черновик остаётся при записи отчёта проверки.');
  } finally { for (const probe of probes) await fs.unlink(probe).catch(() => {}); }
});

test('one click creates a room without audio capture or model requests', async ({ page }) => {
  await expect(page.getByRole('button', { name: 'Начать расшифровку' })).toHaveCount(0);
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Новая комната', exact: true })).toBeVisible();
  const data = await inspected(page);
  expect(data.rooms).toHaveLength(1); expect(data.state.listening).toBe(false);
  expect(data.calls.map(c => c.command)).toEqual(['create_room']);
});

test('typed Ctrl+Enter adds history and never requests a model', async ({ page }) => {
  await createRoom(page);
  const input = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await input.fill('Обсуждаем сохранение длинной истории комнаты.'); await input.press('Control+Enter');
  await expect(page.getByRole('log')).toContainText('длинной истории');
  await expect(input).toHaveValue('');
  expect((await inspected(page)).calls.some(c => ['request_answer', 'summarize_room'].includes(c.command))).toBe(false);
});

test('summary runs only from its button and does not replace the answer', async ({ page }) => {
  await createRoom(page); await addMessage(page, 'Решили сохранять историю после каждого сообщения.');
  await page.getByRole('tab', { name: 'Итог', exact: true }).click();
  expect((await inspected(page)).calls.filter(c => c.command === 'summarize_room')).toHaveLength(0);
  await page.getByRole('button', { name: 'Подвести итог', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Обновить итог', exact: true })).toBeVisible();
  const data = await inspected(page); expect(data.state.roomSummary).toContain('сохранять историю'); expect(data.state.answer.text).toBe('');
});

test('old history is accessible across all pages without losing the earliest entry', async ({ page }) => {
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.seedLong(450));
  await expect(page.getByRole('log')).toContainText('Запись 450.');
  await expect(page.getByRole('log')).not.toContainText('АЛЬФА-731');
  await page.getByRole('button', { name: 'Ещё записи · 200' }).click();
  await page.getByRole('button', { name: 'Ещё записи · 50' }).click();
  await page.locator('[data-entry-id="5"] > details > summary').click();
  await expect(page.getByRole('log')).toContainText('АЛЬФА-731');
  expect((await inspected(page)).state.transcript).toHaveLength(450);
});

test('failed message save preserves its draft', async ({ page }) => {
  await createRoom(page); const input = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await input.fill('Эта заметка должна пережить ошибку записи.');
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.failNext('add_message'));
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('операция не удалась');
  await expect(input).toHaveValue('Эта заметка должна пережить ошибку записи.');
  expect((await inspected(page)).rooms[0].entries).toHaveLength(0);
});

test('disabled audio sources have a visible explanation', async ({ page }) => {
  await createRoom(page);
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.clearAudioSources());
  await expect(page.getByRole('button', { name: 'Начать расшифровку', exact: true })).toBeDisabled();
  await expect(page.getByText('Выбери источник звука', { exact: true })).toBeVisible();
});

test('Windows can follow the default output after previously pinning a playback device', async ({ page }) => {
  await createRoom(page);
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  const output = page.getByRole('combobox', { name: 'Устройство: звук компьютера', exact: true });
  const before = (await inspected(page)).state.settings;
  await output.selectOption('test-system');
  await expect.poll(async () => (await inspected(page)).state.settings.systemDeviceId).toBe('test-system');
  await output.selectOption({ label: 'Автоматически · Тестовый системный звук' });
  await expect.poll(async () => (await inspected(page)).state.settings.systemDeviceId).toBe(null);
  await expect(page.getByRole('status').filter({ hasText: 'Звук переключается вместе' })).toBeVisible();
  expect((await inspected(page)).state.settings.micDeviceId).toBe(before.micDeviceId);
});

test('opening the settings reads the device list again without counting as a user action', async ({ page }) => {
  await createRoom(page);
  expect((await inspected(page)).deviceRefreshes).toBe(0);
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await expect.poll(async () => (await inspected(page)).deviceRefreshes).toBeGreaterThan(0);
  expect((await inspected(page)).calls.map(c => c.command)).toEqual(['create_room']);
});

test('while listening each source shows its device or the device it waits for', async ({ page }) => {
  await createRoom(page);
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioRoutes('Тестовый микрофон', 'Жду устройство «Наушники»', 'Гарнитура'));
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioTick(0.2, null));
  const live = page.locator('.live-source');
  await expect(live.filter({ hasText: 'Звук компьютера' })).toContainText('Жду устройство');
  await expect(live.filter({ hasText: 'Микрофон' }).getByRole('meter')).toBeVisible();
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Настройки', exact: true });
  await expect(dialog.getByRole('status').filter({ hasText: 'Сейчас: Тестовый микрофон' })).toBeVisible();
  await expect(dialog.getByRole('status').filter({ hasText: 'Жду устройство «Наушники»' })).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Остановить расшифровку', exact: true }).click();
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioRoutes(null, null, 'Гарнитура'));
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await expect(dialog.getByRole('status').filter({ hasText: 'Микрофон «Гарнитура» пропущен' })).toBeVisible();
});

test('names and terms are saved from the recognition section', async ({ page }) => {
  await createRoom(page);
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await page.getByRole('button', { name: 'Программы и распознавание', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Программы и распознавание', exact: true });
  await dialog.getByRole('textbox', { name: 'Имена и термины', exact: true }).fill('SSR, метатеги, спринт');
  await dialog.getByRole('button', { name: 'Сохранить', exact: true }).click();
  await expect(dialog).toBeHidden();
  expect((await inspected(page)).state.settings.whisperHint).toBe('SSR, метатеги, спринт');
});

test('an error remains visible inside the open settings dialog', async ({ page }) => {
  await createRoom(page);
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Настройки', exact: true });
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.failNext('update_settings'));
  await dialog.getByRole('checkbox', { name: 'Использовать микрофон', exact: true }).press('Space');
  await expect(dialog.getByRole('alert')).toContainText('операция не удалась');
});

test('draft survives summary tab and stays isolated between rooms', async ({ page }) => {
  await createRoom(page);
  await page.getByRole('button', { name: 'Переименовать комнату', exact: true }).click();
  await page.getByRole('textbox', { name: 'Название комнаты', exact: true }).fill('Создай комнату для разговора');
  await page.getByRole('button', { name: 'Сохранить название', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Создай комнату для разговора', exact: true })).toBeVisible();
  const input = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await input.fill('Несохранённый черновик первой комнаты');
  await page.getByRole('tab', { name: 'Итог', exact: true }).click();
  await page.getByRole('tab', { name: /Разговор/ }).click();
  await expect(input).toHaveValue('Несохранённый черновик первой комнаты');
  await createRoom(page); await expect(input).toHaveValue(''); await input.fill('Черновик второй комнаты');
  await page.getByRole('button', { name: 'Открыть комнату «Создай комнату для разговора»', exact: true }).click();
  await expect(input).toHaveValue('Несохранённый черновик первой комнаты');
});

test('cancelled summary leaves no generated result behind', async ({ page }) => {
  await createRoom(page); await addMessage(page, 'Материалы для отменённого итога.');
  await page.getByRole('tab', { name: 'Итог', exact: true }).click();
  await page.getByRole('button', { name: 'Подвести итог', exact: true }).click();
  await page.getByRole('button', { name: 'Отменить подготовку итога', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Подвести итог', exact: true })).toBeEnabled();
  await page.waitForTimeout(600);
  expect((await inspected(page)).state.roomSummary).toBe('');
});

test('room tabs support keyboard navigation', async ({ page }) => {
  await createRoom(page); await page.getByRole('tab', { name: /Разговор/ }).focus();
  await page.keyboard.press('ArrowRight');
  await expect(page.getByRole('tab', { name: 'Итог', exact: true })).toBeFocused();
  await expect(page.getByRole('tab', { name: 'Итог', exact: true })).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('ArrowRight');
  await expect(page.getByRole('tab', { name: 'Подготовка', exact: true })).toBeFocused();
  await expect(page.getByRole('tab', { name: 'Подготовка', exact: true })).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('ArrowRight');
  await expect(page.getByRole('tab', { name: /Разговор/ })).toBeFocused();
  await expect(page.getByRole('tab', { name: /Разговор/ })).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('End');
  await expect(page.getByRole('tab', { name: 'Подготовка', exact: true })).toBeFocused();
  await page.keyboard.press('Home');
  await expect(page.getByRole('tab', { name: /Разговор/ })).toBeFocused();
});

test('Markdown displays code and tables without executing HTML or fetching images', async ({ page }) => {
  await createRoom(page);
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.setSummary('## Рабочий итог\n\n**Важный факт**\n\n```rust\n    let value = 42;\n```\n\n| Имя | Значение |\n| --- | --- |\n| Тест | 42 |\n\n<script>window.BAD=1</script>\n<img src="https://example.invalid/pixel" onerror="window.BAD=2">\n![Фото](https://example.invalid/image)\n[опасная ссылка](javascript:alert(1))'));
  await page.getByRole('tab', { name: 'Итог', exact: true }).click();
  const panel = page.getByRole('tabpanel', { name: 'Итог', exact: true });
  await expect(panel.getByRole('heading', { name: 'Рабочий итог' })).toBeVisible();
  await expect(panel.locator('table')).toHaveCount(1);
  await expect(panel.locator('pre code')).toContainText('    let value = 42;');
  expect(await panel.locator('img, script, a[href^="javascript:"]').count()).toBe(0);
  expect(await page.evaluate(() => window.BAD)).toBeUndefined();
});

test('full history search finds an old entry and opens it in view', async ({ page }) => {
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.seedLong(450));
  await page.getByRole('searchbox', { name: /Поиск/ }).fill('АЛЬФА-731');
  await expect(page.getByRole('complementary', { name: 'Комнаты', exact: true })).toContainText('АЛЬФА-731');
  await page.getByRole('button', { name: /Открыть комнату «Длинная тестовая комната»/ }).click();
  await expect(page.getByRole('log')).toContainText('АЛЬФА-731');
  expect((await inspected(page)).state.focusEntryId).toBe('5');
  await expect(page.locator('[data-entry-id="5"] details')).toHaveAttribute('open', '');
});

test('collapsed rooms keep search and settings reachable with the keyboard', async ({ page }) => {
  await createRoom(page);
  const sidebar = page.getByRole('complementary', { name: 'Комнаты' });
  const fullWidth = (await sidebar.boundingBox()).width;
  await sidebar.getByRole('button', { name: 'Свернуть список комнат' }).press('Enter');
  expect((await sidebar.boundingBox()).width).toBeLessThan(fullWidth / 2);
  await expect(sidebar.getByRole('button', { name: 'Развернуть список комнат' })).toHaveAttribute('aria-expanded', 'false');
  for (const name of ['Модели', 'Настройки']) {
    await sidebar.getByRole('button', { name, exact: true }).press('Enter');
    await expect(page.getByRole('dialog', { name, exact: true })).toBeVisible();
    await page.keyboard.press('Escape');
  }
  await sidebar.getByRole('button', { name: 'Открыть поиск по комнатам' }).press('Enter');
  const search = sidebar.getByRole('searchbox');
  await expect(search).toBeFocused();
  await search.fill('комната');
  await expect(sidebar.getByText('Найдено: 1')).toBeVisible();
});

test('an answer stays on the right and its history row expands independently', async ({ page }) => {
  await createRoom(page);
  await addMessage(page, 'Как разделить историю встреч?');
  await page.getByRole('button', { name: /^Получить ответ/ }).click();
  const history = page.getByRole('log');
  const row = history.locator('details');
  const answer = page.getByRole('region', { name: 'Ответ', exact: true });
  await expect(answer.getByText(/Комнаты разделяют/)).toBeVisible();
  await expect(row.locator('summary')).toBeVisible();
  await expect(row).not.toHaveAttribute('open', '');
  await row.locator('summary').press('Enter');
  await expect(row.locator('pre code')).toBeVisible();
  await row.locator('summary').press('Enter');
  await expect(row.locator('pre code')).toHaveCount(0);
  await expect(answer.locator('pre code')).toBeVisible();
});

test('live source meters and a draft work at 900px without committing the text', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioTick(.64, 0));
  const header = page.locator('.session-header');
  await expect(header.getByRole('meter', { name: /микрофон/ })).toHaveAttribute('aria-valuenow', '-4');
  await expect(header.getByRole('meter', { name: /звук компьютера/ })).toHaveAttribute('aria-valuenow', '-60');
  await expect(header.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeInViewport({ ratio: 1 });
  const draft = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await draft.fill('Уточнить, кто проверит макет');
  await draft.press('Control+Enter');
  await expect(page.getByRole('button', { name: 'Сохранить реплику', exact: true })).toBeDisabled();
  expect((await inspected(page)).calls.some(c => ['add_message', 'request_answer'].includes(c.command))).toBe(false);
  await page.getByRole('button', { name: 'Свернуть список комнат' }).click();
  await page.locator('.desktop-shell').screenshot({ path: testInfo.outputPath('live-draft.png') });
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioTick(0, .83));
  await expect(header.getByRole('meter', { name: /звук компьютера/ })).toHaveAttribute('aria-valuenow', '-2');
  await header.getByRole('button', { name: 'Остановить расшифровку', exact: true }).click();
  await expect(draft).toHaveValue('Уточнить, кто проверит макет');
  await expect(header.getByRole('meter')).toHaveCount(0);
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('log')).toContainText('Уточнить, кто проверит макет');
});

test('while listening an empty note is one line, and typing opens the full field with its reminder', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioTick(.3, .3));
  const draft = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  // The line with the reminder and the save button.
  const footer = page.locator('.composer-footer');
  await expect(footer).toContainText('Останови расшифровку, чтобы сохранить реплику.');
  await expect(draft).toHaveAttribute('placeholder', 'Заметка. Сохранить можно после остановки');
  expect((await draft.boundingBox()).height).toBeLessThan(44);
  // The reminder stays available to screen readers, but takes no room on the screen.
  expect((await footer.boundingBox()).width).toBeLessThanOrEqual(1);
  // The conversation gets the height: before this layout it had 175 px in a window of this size.
  expect((await page.getByRole('log', { name: 'История комнаты' }).boundingBox()).height).toBeGreaterThan(280);
  await draft.fill('Уточнить сроки');
  expect((await draft.boundingBox()).height).toBeGreaterThan(50);
  expect((await footer.boundingBox()).width).toBeGreaterThan(100);
  await expect(page.getByRole('button', { name: 'Сохранить реплику', exact: true })).toBeDisabled();
});

test('typing a note while listening keeps the latest phrase in view', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await page.evaluate(async () => {
    for (let number = 1; number <= 12; number++) await window.__SOBESEDNIK_TEST__.speech(number % 2 ? 'system' : 'microphone', `Фраза номер ${number} в разговоре.`);
  });
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  const last = page.getByRole('log', { name: 'История комнаты' }).getByText('Фраза номер 12 в разговоре.', { exact: true });
  await expect(last).toBeInViewport({ ratio: 1 });
  // The note field opens and takes height from the history; the newest phrase must not slide under it.
  const draft = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await draft.fill('Уточнить сроки');
  await expect(last).toBeInViewport({ ratio: 1 });
  await draft.fill('');
  await expect(last).toBeInViewport({ ratio: 1 });
});

test('a reader who scrolled up stays in place when the note field opens', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await page.evaluate(async () => {
    for (let number = 1; number <= 12; number++) await window.__SOBESEDNIK_TEST__.speech(number % 2 ? 'system' : 'microphone', `Фраза номер ${number} в разговоре.`);
  });
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  const log = page.getByRole('log', { name: 'История комнаты' });
  await log.evaluate(element => { element.scrollTop = 0; element.dispatchEvent(new Event('scroll')); });
  const draft = page.getByRole('textbox', { name: 'Вопрос или заметка' });
  await draft.fill('Уточнить сроки');
  expect((await draft.boundingBox()).height).toBeGreaterThan(50);
  await expect(log.getByText('Фраза номер 1 в разговоре.', { exact: true })).toBeInViewport({ ratio: 1 });
  expect(await log.evaluate(element => element.scrollTop)).toBe(0);
});

test('while listening the line under the note field shows only what the model is doing', async ({ page }) => {
  await createRoom(page); await addMessage(page, 'Как разделить историю встреч?');
  const stored = page.getByText('Реплики сохраняются на этом компьютере', { exact: true });
  const line = page.locator('.context-footer');
  await expect(stored).toBeVisible();
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeVisible();
  await expect(line).toHaveCount(0);
  await page.locator('body').press('Control+Enter');
  await expect(line).toHaveText('Собираю реплики для ответа…');
  await expect(page.getByRole('region', { name: 'Ответ', exact: true }).getByText(/Комнаты разделяют/)).toBeVisible();
  await expect(line).toHaveCount(0);
  await page.getByRole('button', { name: 'Остановить расшифровку', exact: true }).click();
  await expect(stored).toBeVisible();
});

test('the room title stays whole while listening in a window of the default size', async ({ page }) => {
  await createRoom(page);
  await page.getByRole('button', { name: 'Переименовать комнату', exact: true }).click();
  await page.getByRole('textbox', { name: 'Название комнаты', exact: true }).fill('Планёрка по спринту и планы на декабрь');
  await page.getByRole('button', { name: 'Сохранить название', exact: true }).click();
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioTick(.3, .3));
  const title = page.getByRole('heading', { name: 'Планёрка по спринту и планы на декабрь', exact: true });
  await expect(page.locator('.session-header').getByRole('meter')).toHaveCount(2);
  expect(await title.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true);
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeInViewport({ ratio: 1 });
});

test('phrases that follow each other from one source read as a block with one heading', async ({ page }) => {
  await createRoom(page);
  await page.evaluate(async () => {
    const T = window.__SOBESEDNIK_TEST__;
    const at = (minute, second) => new Date(new Date().getFullYear(), 11, 4, 19, minute, second).toISOString();
    await T.speech('system', 'Первая фраза собеседника.', at(16, 4));
    await T.speech('system', 'Вторая фраза собеседника.', at(16, 12));
    await T.speech('microphone', 'Мой ответ.', at(16, 30));
    await T.speech('microphone', 'Моя фраза после долгой паузы.', at(19, 0));
    await T.speech('system', 'Фраза на следующий день.', new Date(new Date().getFullYear(), 11, 5, 9, 0, 0).toISOString());
  });
  const log = page.getByRole('log', { name: 'История комнаты' });
  await expect(log.locator('article')).toHaveCount(5);
  await expect(log.locator('.entry-meta')).toHaveText([/Звук компьютера\s*19:16/, /Микрофон\s*19:16/, /Микрофон\s*19:19/, /Звук компьютера\s*09:00/]);
  await expect(log.locator('.transcript-day')).toHaveText(['4 декабря', '5 декабря']);
  // A phrase inside a block keeps its exact time in a tooltip.
  await expect(log.getByText('Вторая фраза собеседника.', { exact: true })).toHaveAttribute('title', /19:16/);
});

test('long speech repeats its time every five minutes', async ({ page }) => {
  await createRoom(page);
  await page.evaluate(async () => {
    const T = window.__SOBESEDNIK_TEST__;
    // A phrase every minute: no pause is long enough for a heading of its own.
    for (let minute = 3; minute <= 10; minute++) {
      await T.speech('system', `Фраза в 19:${String(minute).padStart(2, '0')}.`, new Date(new Date().getFullYear(), 11, 4, 19, minute, 0).toISOString());
    }
  });
  const log = page.getByRole('log', { name: 'История комнаты' });
  await expect(log.locator('article')).toHaveCount(8);
  await expect(log.locator('.entry-meta')).toHaveText([/Звук компьютера\s*19:03/, /Звук компьютера\s*19:05/, /Звук компьютера\s*19:10/]);
});

test('a screenshot from Ctrl+Alt+S shows in the history as a picture', async ({ page }) => {
  await createRoom(page); await addMessage(page, 'Посмотри на задачу на экране.');
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.screenshot());
  const log = page.getByRole('log', { name: 'История комнаты' });
  const picture = log.getByRole('img', { name: 'Снимок экрана' });
  await expect(picture).toBeVisible();
  expect(await picture.evaluate(image => image.complete && image.naturalWidth > 0)).toBe(true);
  await expect(log.locator('.entry-meta').last()).toHaveText(/Снимок экрана\s*\d\d:\d\d/);
  // The picture fits the history: it is never wider than the column.
  const [shown, column] = [await picture.boundingBox(), await log.boundingBox()];
  expect(shown.width).toBeLessThanOrEqual(column.width);
  // The history asks the app only for this picture of this room.
  const data = await inspected(page);
  const reads = data.calls.filter(call => call.command === 'read_screenshot');
  expect(reads.length).toBeGreaterThan(0);
  for (const call of reads) expect(call.args).toEqual({ roomId: data.state.activeRoomId, image: 'fixture-screenshot.png' });
});

test('a screenshot whose file is lost says so instead of showing a broken picture', async ({ page }) => {
  await createRoom(page);
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.screenshot('missing.png'));
  const log = page.getByRole('log', { name: 'История комнаты' });
  await expect(log).toContainText('Не удалось показать снимок');
  await expect(log.getByRole('img')).toHaveCount(0);
});

test('the answer panel folds away and the window remembers it', async ({ page }) => {
  await createRoom(page); await addMessage(page, 'Как разделить историю встреч?');
  const log = page.getByRole('log', { name: 'История комнаты' });
  const narrow = (await log.boundingBox()).width;
  await page.getByRole('button', { name: 'Свернуть ответ', exact: true }).click();
  const show = page.getByRole('button', { name: 'Показать ответ', exact: true });
  await expect(show).toHaveAttribute('aria-expanded', 'false');
  expect((await log.boundingBox()).width).toBeGreaterThan(narrow * 1.4);
  // The choice belongs to the window, so it survives a restart.
  await page.reload();
  await createRoom(page);
  await show.click();
  await expect(page.getByRole('button', { name: 'Свернуть ответ', exact: true })).toHaveAttribute('aria-expanded', 'true');
  expect(Math.abs((await log.boundingBox()).width - narrow)).toBeLessThan(2);
});

test('asking for an answer opens the folded panel, from its button and from the keyboard', async ({ page }) => {
  await createRoom(page); await addMessage(page, 'Как разделить историю встреч?');
  const answer = page.getByRole('region', { name: 'Ответ', exact: true });
  const fold = page.getByRole('button', { name: 'Свернуть ответ', exact: true });
  const ask = page.getByRole('button', { name: 'Получить ответ', exact: true });
  await fold.click();
  await ask.click();
  await expect(answer.getByText(/Комнаты разделяют/)).toBeVisible();
  await expect(fold).toHaveAttribute('aria-expanded', 'true');
  await fold.click();
  await expect(answer.getByText(/Комнаты разделяют/)).toHaveCount(0);
  await expect(ask).toBeEnabled();
  await page.locator('body').press('Control+Enter');
  await expect(answer.getByText(/Комнаты разделяют/)).toBeVisible();
  expect((await inspected(page)).calls.filter(c => c.command === 'request_answer')).toHaveLength(2);
  // The window opens the way it was left, whichever way the answer was asked for.
  await page.reload();
  await createRoom(page);
  await expect(fold).toBeVisible();
});

test('folding the answer panel from the keyboard keeps the focus on its toggle', async ({ page }) => {
  await createRoom(page);
  const fold = page.getByRole('button', { name: 'Свернуть ответ', exact: true });
  const show = page.getByRole('button', { name: 'Показать ответ', exact: true });
  await fold.focus();
  await page.keyboard.press('Enter');
  await expect(show).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(fold).toBeFocused();
});

test('new speech keeps the reading position, ignores old pages and resumes following after a jump', async ({ page }) => {
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.seedLong(450));
  const log = page.getByRole('log');
  await expect(log).toContainText('Запись 450.');
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  await log.evaluate(el => { el.scrollTop = 0; el.dispatchEvent(new Event('scroll')); });
  const old = log.locator('[data-entry-id="251"]');
  await expect(old).toBeInViewport();
  const top = (await old.boundingBox()).y;
  for (const word of ['Один', 'Два', 'Три']) {
    await page.evaluate(t => window.__SOBESEDNIK_TEST__.audioTick(.5, 0, t), word);
  }
  const jump = page.getByRole('button', { name: '3 новые реплики' });
  await expect(jump).toBeVisible();
  expect(Math.abs((await old.boundingBox()).y - top)).toBeLessThan(2);
  await page.getByRole('button', { name: 'Остановить расшифровку', exact: true }).click();
  await page.getByRole('button', { name: 'Ещё записи · 200' }).click();
  await expect(log.locator('[data-entry-id="51"]')).toHaveCount(1);
  await expect(jump).toBeVisible();
  await jump.click();
  await expect(log.getByText('Три', { exact: true })).toBeInViewport();
  await expect(jump).toHaveCount(0);
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.audioTick(.5, 0, 'Четыре'));
  await expect(log.getByText('Четыре', { exact: true })).toBeInViewport();
  await expect(page.locator('.jump-latest')).toHaveCount(0);
});

test('a phrase that comes above the last one leaves the last one in view', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await createRoom(page);
  await page.evaluate(async () => {
    for (let number = 1; number <= 12; number++) await window.__SOBESEDNIK_TEST__.speech(number % 2 ? 'system' : 'microphone', `Фраза номер ${number} в разговоре.`);
  });
  await page.getByRole('button', { name: 'Начать расшифровку' }).click();
  const log = page.getByRole('log', { name: 'История комнаты' });
  const last = log.getByText('Фраза номер 12 в разговоре.', { exact: true });
  await expect(last).toBeInViewport({ ratio: 1 });
  // It began before the short reply that is already here, and its text came after it.
  const above = text => page.evaluate(text => window.__SOBESEDNIK_TEST__.speech('system', text, undefined, undefined, 1), text);
  await above('Длинный вопрос собеседника. '.repeat(20).trim());
  await expect(log.locator('[data-entry-id]').nth(-2)).toContainText('Длинный вопрос собеседника.');
  await expect(last).toBeInViewport({ ratio: 1 });
  // The one who reads above is told about such a phrase as about any other.
  await log.evaluate(element => { element.scrollTop = 0; element.dispatchEvent(new Event('scroll')); });
  await above('Ещё один вопрос.');
  await page.getByRole('button', { name: '1 новая реплика' }).click();
  await expect(log.locator('[data-entry-id]').nth(-2)).toContainText('Ещё один вопрос.');
  await expect(last).toBeInViewport({ ratio: 1 });
});

test('an older search response cannot replace results of a newer query', async ({ page }) => {
  await page.evaluate(async () => { await window.__SOBESEDNIK_TEST__.seedLong(450); window.__SOBESEDNIK_TEST__.delaySearch('АЛЬФА', 900); });
  const input = page.getByRole('searchbox', { name: /Поиск/ });
  await input.fill('АЛЬФА');
  await expect.poll(async () => (await inspected(page)).calls.some(c => c.command === 'search_rooms' && c.args.query === 'АЛЬФА')).toBe(true);
  await input.fill('НЕСУЩЕСТВУЮЩИЙ');
  await expect(page.getByText('Ничего не нашлось. Попробуй другое слово.', { exact: true })).toBeVisible();
  await page.waitForTimeout(1000);
  await expect(page.getByText('Ничего не нашлось. Попробуй другое слово.', { exact: true })).toBeVisible();
  await expect(input).toHaveValue('НЕСУЩЕСТВУЮЩИЙ');
});

test('recovery requires a separate confirmation and shows preserved file paths', async ({ page }) => {
  await page.evaluate(() => window.__SOBESEDNIK_TEST__.seedRecovery());
  await page.getByRole('button', { name: 'Восстановить из копии', exact: true }).click();
  expect((await inspected(page)).calls.filter(c => c.command === 'recover_room')).toHaveLength(0);
  await page.getByRole('button', { name: 'Восстановить', exact: true }).click();
  await expect(page.getByRole('log')).toContainText('История из резервной копии.');
  await expect(page.getByText(/test-room.corrupt/)).toBeVisible();
  await expect(page.getByText(/test-room.unsaved/)).toBeVisible();
  expect((await inspected(page)).calls.filter(c => c.command === 'recover_room')).toHaveLength(1);
});

test('failed recovery remains explicit and can be retried without losing the recovery offer', async ({ page }) => {
  await page.evaluate(async () => { await window.__SOBESEDNIK_TEST__.seedRecovery(); window.__SOBESEDNIK_TEST__.failNext('recover_room'); });
  await page.getByRole('button', { name: 'Восстановить из копии', exact: true }).click();
  await page.getByRole('button', { name: 'Восстановить', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('операция не удалась');
  expect((await inspected(page)).state.roomRecoveries).toHaveLength(1);
  expect((await inspected(page)).rooms).toHaveLength(0);
});

for (const viewport of [{ width: 1220, height: 820 }, { width: 900, height: 650 }]) {
  test(`layout ${viewport.width} keeps actions and text within the window`, async ({ page }) => {
    await page.setViewportSize(viewport); await createRoom(page); await addMessage(page, 'Проверка расположения элементов в небольшой комнате.');
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    await expect(page.getByRole('button', { name: 'Настройки', exact: true })).toBeVisible();
    await page.getByRole('button', { name: /Получить ответ/ }).click();
    await expect(page.getByRole('region', { name: 'Ответ', exact: true })).toContainText('контекст разговоров');
    const history = await page.locator('.history-panel').boundingBox();
    const answer = await page.locator('.answer-panel').boundingBox();
    expect(history.x + history.width).toBeLessThanOrEqual(answer.x + 1);
    expect(Math.abs(history.y - answer.y)).toBeLessThanOrEqual(1);
    await expect(page.getByRole('button', { name: /^Получить ответ/ })).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeInViewport({ ratio: 1 });
    expect(await page.locator('.answer-scroll').evaluate(element => element.clientHeight)).toBeGreaterThanOrEqual(100);
    await page.screenshot({ path: `../../artifacts/rooms-test-${viewport.width}.png`, fullPage: true });
  });
}
