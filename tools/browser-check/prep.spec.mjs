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
// While edits are unsaved, the tab's name ends with the hint of its mark, and the panel is named after the tab.
const prepName = /^Подготовка/;
const panel = page => page.getByRole('tabpanel', { name: prepName });
const openPrep = page => page.getByRole('tab', { name: prepName }).click();
const field = (page, name) => panel(page).getByRole('textbox', { name, exact: true });
const button = (page, name) => panel(page).getByRole('button', { name, exact: true });
const prep = { goal: 'Тренирую собеседование', context: 'Резюме: пять лет на Rust', answerStyle: 'Коротко, от первого лица', terms: 'Kubernetes, Иванов' };
async function fillPrep(page, value = prep) {
  await field(page, 'Цель').fill(value.goal);
  await field(page, 'Контекст').fill(value.context);
  await field(page, 'Как отвечать').fill(value.answerStyle);
  await field(page, 'Имена и термины').fill(value.terms);
}
async function savePrep(page) {
  await openPrep(page); await fillPrep(page); await button(page, 'Сохранить').click();
  await expect.poll(async () => (await inspect(page)).state.roomPrep).toEqual(prep);
}
async function startListening(page) {
  await page.getByRole('button', { name: 'Начать расшифровку', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Остановить расшифровку', exact: true })).toBeVisible();
}

test('the preparation is written on its tab and saved for the open room', async ({ page }) => {
  const id = await roomId(page);
  await openPrep(page);
  await expect(panel(page).getByRole('heading', { name: 'Подготовка комнаты', exact: true })).toBeVisible();
  await fillPrep(page);
  await expect(panel(page).getByText('Есть несохранённые изменения')).toBeVisible();
  await button(page, 'Сохранить').click();
  await expect.poll(() => calls(page, 'set_room_prep')).toEqual([{ roomId: id, prep }]);
  await expect(panel(page).getByText('Есть несохранённые изменения')).toHaveCount(0);
  await expect(button(page, 'Сохранить')).toBeDisabled();
  await expect(field(page, 'Цель')).toHaveValue(prep.goal);
});

test('an unsaved preparation waits in its room', async ({ page }) => {
  await page.getByRole('button', { name: 'Переименовать комнату', exact: true }).click();
  await page.getByRole('textbox', { name: 'Название комнаты', exact: true }).fill('Собеседование');
  await page.getByRole('button', { name: 'Сохранить название', exact: true }).click();
  const interview = page.getByRole('button', { name: 'Открыть комнату «Собеседование»', exact: true });
  await expect(interview).toBeVisible();
  await openPrep(page);
  await field(page, 'Контекст').fill('Резюме без сохранения');
  await page.getByRole('tab', { name: 'Разговор', exact: true }).click();
  await openPrep(page);
  await expect(field(page, 'Контекст')).toHaveValue('Резюме без сохранения');
  await page.getByRole('button', { name: 'Новая комната', exact: true }).click();
  await expect(interview).not.toHaveAttribute('aria-current', 'page');
  await openPrep(page);
  await expect(field(page, 'Контекст')).toHaveValue('');
  await interview.click();
  await expect(interview).toHaveAttribute('aria-current', 'page');
  await openPrep(page);
  await expect(field(page, 'Контекст')).toHaveValue('Резюме без сохранения');
  await expect(panel(page).getByText('Есть несохранённые изменения')).toBeVisible();
  expect(await calls(page, 'set_room_prep')).toEqual([]);
});

test('unsaved changes mark the preparation tab, so an answer asked elsewhere is no surprise', async ({ page }) => {
  // An answer uses the saved preparation: from «Разговор» the person must see that the edits are not saved yet.
  const mark = page.locator('#tab-prep .stale-dot');
  await openPrep(page);
  await expect(mark).toHaveCount(0);
  await field(page, 'Как отвечать').fill('Отвечай по-английски');
  await page.getByRole('tab', { name: 'Разговор', exact: true }).click();
  await expect(mark).toBeVisible();
  await expect(mark).toHaveAttribute('title', 'Есть несохранённые изменения');
  await expect(page.locator('#tab-prep')).toHaveAccessibleName(/^Подготовка.*несохранённые изменения$/);
  await openPrep(page);
  await expect(field(page, 'Как отвечать')).toHaveValue('Отвечай по-английски');
  await page.getByRole('button', { name: 'Новая комната', exact: true }).click();
  await expect(mark).toHaveCount(0);
  await openPrep(page);
  await field(page, 'Как отвечать').fill('Отвечай по-английски');
  await expect(mark).toBeVisible();
  await field(page, 'Как отвечать').fill('');
  await expect(mark).toHaveCount(0);
  await field(page, 'Как отвечать').fill('Отвечай по-английски');
  await button(page, 'Сохранить').click();
  await expect(mark).toHaveCount(0);
});

test('the preparation can be saved while listening', async ({ page }) => {
  await startListening(page);
  await openPrep(page);
  await field(page, 'Цель').fill('Цель во время записи');
  await expect(button(page, 'Сохранить')).toBeEnabled();
  await button(page, 'Сохранить').click();
  await expect.poll(async () => (await calls(page, 'set_room_prep')).map(call => call.prep.goal)).toEqual(['Цель во время записи']);
});

test('a new room takes the saved preparation and language but not translation', async ({ page }) => {
  await savePrep(page);
  const first = await roomId(page);
  await language(page).selectOption({ label: 'Английский' });
  const translate = page.getByRole('checkbox', { name: 'Переводить на русский', exact: true });
  await translate.check();
  await expect.poll(() => calls(page, 'set_room_translation')).toEqual([{ roomId: first, translate: true }]);
  await openPrep(page);
  await button(page, 'Новая комната с такой же подготовкой').click();
  await expect.poll(() => calls(page, 'create_room_like')).toEqual([{ roomId: first }]);
  await expect.poll(() => roomId(page)).not.toBe(first);
  await expect(page.getByRole('tab', { name: 'Разговор', exact: true })).toHaveAttribute('aria-selected', 'true');
  await openPrep(page);
  await expect(field(page, 'Цель')).toHaveValue(prep.goal);
  await expect(field(page, 'Контекст')).toHaveValue(prep.context);
  await expect(field(page, 'Как отвечать')).toHaveValue(prep.answerStyle);
  await expect(field(page, 'Имена и термины')).toHaveValue(prep.terms);
  await expect(language(page)).toHaveValue('en');
  await expect(translate).not.toBeChecked();
});

test('the copy waits for saved changes and for a calm room', async ({ page }) => {
  await openPrep(page);
  const copy = button(page, 'Новая комната с такой же подготовкой');
  await expect(copy).toHaveCount(0);
  await savePrep(page);
  await expect(copy).toBeEnabled();
  await field(page, 'Цель').fill('Другая цель');
  await expect(copy).toBeDisabled();
  await expect(panel(page).getByText('Сначала сохрани подготовку', { exact: true })).toBeVisible();
  await button(page, 'Отменить изменения').click();
  await expect(field(page, 'Цель')).toHaveValue(prep.goal);
  await expect(copy).toBeEnabled();
  await page.getByRole('tab', { name: 'Разговор', exact: true }).click();
  await startListening(page);
  await openPrep(page);
  await expect(copy).toBeDisabled();
  await expect(panel(page).getByText('Сначала останови расшифровку. Затем можно сменить комнату или сохранить текст.', { exact: true })).toBeVisible();
});

test('too long a field cannot be saved', async ({ page }) => {
  await openPrep(page);
  await field(page, 'Цель').fill('я'.repeat(501));
  await expect(button(page, 'Сохранить')).toBeDisabled();
  await expect(panel(page).getByText('501 из 500', { exact: true })).toHaveClass(/error-text/);
  await expect(panel(page).getByText('Сократи текст, чтобы сохранить', { exact: true })).toBeVisible();
  await field(page, 'Цель').fill('я'.repeat(500));
  await expect(button(page, 'Сохранить')).toBeEnabled();
  await expect(panel(page).getByText('Сократи текст, чтобы сохранить', { exact: true })).toHaveCount(0);
});

test('a room with nothing but terms can be saved and copied', async ({ page }) => {
  await openPrep(page);
  await expect(panel(page).getByText('Слова для распознавания речи, через запятую или с новой строки. Чем короче список, тем лучше.', { exact: true })).toBeVisible();
  await field(page, 'Имена и термины').fill('Kafka\nRedis');
  await button(page, 'Сохранить').click();
  await expect.poll(async () => (await calls(page, 'set_room_prep')).map(call => call.prep)).toEqual([{ goal: '', context: '', answerStyle: '', terms: 'Kafka\nRedis' }]);
  await expect(button(page, 'Новая комната с такой же подготовкой')).toBeEnabled();
});

test('too long a list of terms cannot be saved', async ({ page }) => {
  await openPrep(page);
  await field(page, 'Имена и термины').fill('я'.repeat(401));
  await expect(button(page, 'Сохранить')).toBeDisabled();
  await expect(panel(page).getByText('401 из 400', { exact: true })).toHaveClass(/error-text/);
  await field(page, 'Имена и термины').fill('я'.repeat(400));
  await expect(button(page, 'Сохранить')).toBeEnabled();
});

test('invisible characters from a pasted resume are saved as spaces', async ({ page }) => {
  await openPrep(page);
  await field(page, 'Контекст').fill('Опыт\u000cRust');
  await button(page, 'Сохранить').click();
  await expect.poll(async () => (await calls(page, 'set_room_prep')).map(call => call.prep.context)).toEqual(['Опыт Rust']);
});
