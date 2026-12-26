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
  // Antigravity is signed in and answers.
  await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
  await expect(page.getByRole('textbox', { name: 'Вопрос или заметка' })).toBeVisible();
});
test.afterEach(async ({ page }) => expect(outside.get(page)).toEqual([]));

const harness = (page, call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
const inspect = page => harness(page, 'inspect');
const calls = async (page, command) => (await inspect(page)).calls.filter(call => call.command === command).map(call => call.args);
const dialog = page => page.getByRole('dialog', { name: 'Модели', exact: true });
const row = (page, name) => dialog(page).getByRole('region', { name, exact: true });
const press = (page, name, words) => row(page, name).getByRole('button', { name: words, exact: true }).click();
const label = (page, name) => row(page, name).locator('.service-state');
const circle = (page, name) => dialog(page).getByRole('radio', { name, exact: true });
const answers = page => dialog(page).getByRole('radio', { checked: true });
const more = (page, name) => row(page, name).getByRole('button', { name: `Подробнее: ${name}`, exact: true });
const answerPanel = page => page.getByRole('region', { name: 'Ответ', exact: true });
const expanded = page => dialog(page).locator('.service-more').evaluateAll(arrows => arrows.filter(arrow => arrow.getAttribute('aria-expanded') === 'true').map(arrow => arrow.getAttribute('aria-label').replace('Подробнее: ', '')));
async function openModels(page) {
  await page.getByRole('complementary', { name: 'Комнаты', exact: true }).getByRole('button', { name: 'Модели', exact: true }).click();
  await expect(dialog(page)).toBeVisible();
}
async function closeModels(page) { await dialog(page).getByRole('button', { name: 'Закрыть модели', exact: true }).click(); await expect(dialog(page)).toBeHidden(); }
async function expand(page, name) { if (!(await expanded(page)).includes(name)) await more(page, name).click(); }
async function note(page) {
  await page.getByRole('textbox', { name: 'Вопрос или заметка' }).fill('Проверка независимых подключений и выбора модели.');
  await page.getByRole('button', { name: 'Сохранить реплику', exact: true }).click();
  await expect(page.getByRole('log')).toContainText('независимых подключений');
}

test('the window opens from every place, each time on the row that matters', async ({ page }) => {
  await harness(page, 'readyProviders');
  await harness(page, 'forcePhase', 'chatgpt', 'signedOut');
  const quickList = page.getByRole('button', { name: /^Кто отвечает:/ });
  // From the quick list: on the service that answers, or on the one whose line was pressed.
  await quickList.click();
  await page.getByRole('option', { name: 'Подключить или настроить…', exact: true }).click();
  await expect.poll(() => expanded(page)).toEqual(['Antigravity']);
  // The row opened by hand is not remembered: the next opening starts anew.
  await more(page, 'Claude Code').click();
  await expect.poll(() => expanded(page)).toEqual(['Claude Code']);
  await more(page, 'Claude Code').click();
  await expect.poll(() => expanded(page)).toEqual([]);
  await closeModels(page);
  await expect(quickList).toBeFocused();
  await quickList.click();
  await page.getByRole('option', { name: 'ChatGPT: нужен вход', exact: true }).click();
  await expect.poll(() => expanded(page)).toEqual(['ChatGPT']);
  await closeModels(page);
  // From the settings, where the name of the answering model stands beside the button.
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  const settings = page.getByRole('dialog', { name: 'Настройки', exact: true });
  const answering = settings.getByRole('region', { name: 'Кто отвечает', exact: true });
  await expect(answering).toContainText('Antigravity · Gemini — пример');
  await answering.getByRole('button', { name: 'Модели', exact: true }).click();
  await expect(settings).toBeHidden();
  await expect.poll(() => expanded(page)).toEqual(['Antigravity']);
  await closeModels(page);
  // From the left panel, also with no room open: the button beside the tabs is not there then.
  await harness(page, 'reset');
  await expect(quickList).toHaveCount(0);
  await openModels(page);
  await expect(answers(page)).toHaveAccessibleName('Antigravity');
  await closeModels(page);
  await expect(page.getByRole('button', { name: 'Модели', exact: true })).toBeFocused();
});

test('three services connect independently and retain a single selected service', async ({ page }) => {
  await harness(page, 'disconnectProviders');
  await openModels(page);
  await press(page, 'ChatGPT', 'Продолжить с ChatGPT');
  // The row of a sign-in opens by itself: what is left to do stands there.
  await expect.poll(() => expanded(page)).toEqual(['ChatGPT']);
  await press(page, 'Claude Code', 'Войти');
  await expect.poll(() => expanded(page)).toEqual(['Claude Code']);
  // The app notices the sign-in itself: nothing is pressed after it.
  await press(page, 'Antigravity', 'Войти');
  await expect.poll(async () => Object.values((await inspect(page)).state.providers).every(provider => provider.connected)).toBe(true);
  let data = await inspect(page);
  expect(data.state.providers.chatgpt.budgetConfirmed).toBe(false);
  expect(data.state.providers.claude.budgetConfirmed).toBe(false);
  await expand(page, 'ChatGPT');
  await row(page, 'ChatGPT').getByRole('checkbox', { name: /Лимит приложения 30%/ }).click();
  await expand(page, 'Claude Code');
  await row(page, 'Claude Code').getByRole('checkbox', { name: 'Доплата выключена', exact: true }).click();
  await expect(dialog(page).locator('.service-state.working')).toHaveText(['Работает', 'Работает', 'Работает']);
  await expect(answers(page)).toHaveCount(1);
  data = await inspect(page);
  expect(data.state.settings.provider).toBe('antigravity');
  expect(data.state.providers.chatgpt.budgetConfirmed).toBe(true);
  expect(data.state.providers.claude.budgetConfirmed).toBe(true);
  expect(data.calls.some(call => ['request_answer', 'summarize_room', 'start_listening', 'choose_service'].includes(call.command))).toBe(false);
});

test('Claude Code reports the paid use itself: off needs no checkbox, on stops answers', async ({ page }) => {
  await harness(page, 'disconnectProviders');
  await harness(page, 'reportClaudeExtraUsage', 'off');
  await openModels(page);
  const claude = row(page, 'Claude Code');
  await expand(page, 'Claude Code');
  await expect(claude).toContainText('После входа приложение само проверит, выключена ли доплата сверх подписки.');
  await press(page, 'Claude Code', 'Войти');
  await expect(claude).toContainText('Claude Code проверил: доплата сверх подписки выключена.');
  await expect(label(page, 'Claude Code')).toHaveText('Работает');
  await expect(claude.getByRole('checkbox')).toHaveCount(0);
  // Turned on in the account: the next check stops answers until it is off again.
  await harness(page, 'reportClaudeExtraUsage', 'on');
  await press(page, 'Claude Code', 'Проверить сейчас');
  await expect(label(page, 'Claude Code')).toHaveText('Включена доплата сверх подписки');
  await expect(claude.locator('.service-reason')).toHaveText('Включена доплата сверх подписки. Выключи Extra usage в настройках Claude и нажми «Проверить сейчас»');
  await expect(claude.getByRole('checkbox')).toHaveCount(0);
  // It may be chosen, but nothing can be asked of it.
  await circle(page, 'Claude Code').click();
  await expect.poll(async () => (await inspect(page)).state.settings.provider).toBe('claude');
  await closeModels(page);
  await answerPanel(page).getByRole('button', { name: 'Открыть модели', exact: true }).click();
  await expect.poll(() => expanded(page)).toEqual(['Claude Code']);
  // No clear word from Claude Code: the person confirms by hand, as before.
  await harness(page, 'reportClaudeExtraUsage', 'unknown');
  await press(page, 'Claude Code', 'Проверить сейчас');
  await claude.getByRole('checkbox', { name: 'Доплата выключена', exact: true }).click();
  await expect(label(page, 'Claude Code')).toHaveText('Работает');
  const data = await inspect(page);
  expect(data.calls.filter(call => call.command === 'confirm_claude_subscription')).toHaveLength(1);
  expect(data.calls.some(call => ['request_answer', 'summarize_room'].includes(call.command))).toBe(false);
});

test('Claude billing gate blocks answering until explicit confirmation, then only the chosen model answers', async ({ page }) => {
  await note(page); await openModels(page);
  await harness(page, 'forcePhase', 'claude', 'signedOut');
  await press(page, 'Claude Code', 'Войти');
  await expect.poll(async () => (await inspect(page)).state.providers.claude.connected).toBe(true);
  await expect(label(page, 'Claude Code')).toHaveText('Осталось проверить доплату');
  await circle(page, 'Claude Code').click();
  await expect(answers(page)).toHaveAccessibleName('Claude Code');
  await closeModels(page);
  const answer = answerPanel(page);
  await expect(answer.getByRole('button', { name: 'Открыть модели', exact: true })).toBeEnabled();
  expect(await calls(page, 'request_answer')).toEqual([]);
  await answer.getByRole('button', { name: 'Открыть модели', exact: true }).click();
  await harness(page, 'addModel', 'claude', 'claude-selected-test', 'Claude выбранная модель');
  await row(page, 'Claude Code').getByRole('combobox', { name: 'Модель Claude Code', exact: true }).selectOption('claude-selected-test');
  await row(page, 'Claude Code').getByRole('checkbox', { name: 'Доплата выключена', exact: true }).click();
  await expect.poll(async () => (await inspect(page)).state.providers.claude.budgetConfirmed).toBe(true);
  await closeModels(page);
  await answer.getByRole('button', { name: /^Получить ответ/ }).click();
  await expect(answer).toContainText('контекст разговоров');
  const data = await inspect(page);
  expect(data.calls.filter(call => call.command === 'request_answer')).toHaveLength(1);
  expect(data.state.answer.model).toBe('claude-selected-test');
  expect(data.state.settings.claudeModel).toBe('claude-selected-test');
  expect(data.state.providers.antigravity.connected).toBe(true);
  expect(data.state.providers.antigravity.selectedModel).toBe('fixture-model');
});

test('cancelling one login does not cancel another service login', async ({ page }) => {
  await harness(page, 'disconnectProviders');
  for (const id of ['chatgpt', 'claude']) await harness(page, 'delayAuth', id, 2500);
  await openModels(page);
  await press(page, 'ChatGPT', 'Продолжить с ChatGPT');
  await press(page, 'Claude Code', 'Войти');
  await press(page, 'ChatGPT', 'Отменить');
  await expect(label(page, 'ChatGPT')).toHaveText('Нужен вход');
  await expect.poll(async () => (await inspect(page)).state.providers.claude.connected).toBe(true);
  const data = await inspect(page);
  expect(data.state.providers.chatgpt.connected).toBe(false);
  expect(data.state.providers.chatgpt.authPending).toBe(false);
  expect(data.calls.filter(call => call.command === 'cancel_provider_login').map(call => call.args.provider)).toEqual(['chatgpt']);
  expect(data.state.settings.provider).toBe('antigravity');
});

test('refresh pending for one service does not block another refresh or an answer from the selected service', async ({ page }) => {
  await note(page);
  await harness(page, 'readyProviders');
  await harness(page, 'delayCommand', 'refresh_models', 'chatgpt', 2500);
  await harness(page, 'delayCommand', 'refresh_models', 'claude', 2000);
  await openModels(page);
  await expand(page, 'ChatGPT');
  await press(page, 'ChatGPT', 'Проверить сейчас');
  await expect(label(page, 'ChatGPT')).toHaveText('Проверяю…');
  await expand(page, 'Claude Code');
  await press(page, 'Claude Code', 'Проверить сейчас');
  await expect.poll(async () => (await calls(page, 'refresh_models')).length).toBe(2);
  const pending = await inspect(page);
  expect([pending.state.providers.chatgpt.phase, pending.state.providers.claude.phase]).toEqual(['checking', 'checking']);
  await closeModels(page);
  const answer = answerPanel(page);
  await answer.getByRole('button', { name: /^Получить ответ/ }).click();
  await expect(answer).toContainText('контекст разговоров');
  expect((await inspect(page)).state.answer.model).toBe('antigravity-example');
});

test('a cancelled sign-in of Antigravity leaves the service as it was', async ({ page }) => {
  await harness(page, 'disconnectProviders');
  await harness(page, 'delayAuth', 'antigravity', 700);
  await openModels(page);
  await press(page, 'Antigravity', 'Войти');
  await expect(label(page, 'Antigravity')).toHaveText('Жду входа в браузере…');
  await expect(row(page, 'Antigravity').getByRole('button', { name: 'Проверить сейчас', exact: true })).toBeDisabled();
  await press(page, 'Antigravity', 'Отменить');
  await expect(label(page, 'Antigravity')).toHaveText('Нужен вход');
  // The end of the cancelled sign-in changes nothing.
  await page.waitForTimeout(900);
  await expect(label(page, 'Antigravity')).toHaveText('Нужен вход');
  await expect(row(page, 'Antigravity').getByRole('button', { name: 'Проверить сейчас', exact: true })).toBeEnabled();
});

test('the app knows while the window is open: once when it opens, once when it closes', async ({ page }) => {
  const shown = async () => (await calls(page, 'show_services')).map(call => call.shown);
  expect(await shown()).toEqual([]);
  await openModels(page);
  await expect.poll(shown).toEqual([true]);
  await harness(page, 'readyProviders');
  await expect(label(page, 'ChatGPT')).toHaveText('Работает');
  expect(await shown()).toEqual([true]);
  await closeModels(page);
  await expect.poll(shown).toEqual([true, false]);
  await openModels(page);
  await expect.poll(shown).toEqual([true, false, true]);
});

test('Ctrl+Enter over the window asks for no answer', async ({ page }) => {
  await harness(page, 'readyProviders');
  await note(page);
  await openModels(page);
  // No text field has the focus, so only the open window keeps the shortcut from the answer under it.
  await expect(dialog(page).getByRole('button', { name: 'Закрыть модели', exact: true })).toBeFocused();
  await page.keyboard.press('Control+Enter');
  expect(await calls(page, 'request_answer')).toEqual([]);
  await expect(answerPanel(page).getByRole('button', { name: /^Получить ответ/, includeHidden: true })).toBeEnabled();
});

test('a silent service says so in its row, and an answer may still be asked of it', async ({ page }) => {
  await note(page);
  await harness(page, 'forcePhase', 'antigravity', 'unavailable', 'Нет связи');
  await openModels(page);
  const antigravity = row(page, 'Antigravity');
  await expect(label(page, 'Antigravity')).toHaveText('Не отвечает, пробую снова');
  await expect(antigravity.locator('.service-reason')).toHaveText('Нет связи');
  await expect(antigravity.getByRole('combobox', { name: 'Модель Antigravity', exact: true })).toBeEnabled();
  await expect(dialog(page).getByRole('alert')).toHaveCount(0);
  await closeModels(page);
  await expect(page.getByRole('alert')).toHaveCount(0);
  const answer = answerPanel(page);
  await answer.getByRole('button', { name: /^Получить ответ/ }).click();
  await expect(answer).toContainText('контекст разговоров');
  // The settings name the same state.
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  const answering = page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('region', { name: 'Кто отвечает', exact: true });
  await expect(answering).toContainText('Antigravity · Тестовая модель');
  await expect(answering).toContainText('Не отвечает, пробую снова');
});

test('ChatGPT is signed out of and signed in with another account from its row', async ({ page }) => {
  await harness(page, 'readyProviders'); await openModels(page);
  const chatgpt = row(page, 'ChatGPT');
  await expand(page, 'ChatGPT');
  await press(page, 'ChatGPT', 'Выйти');
  await expect(label(page, 'ChatGPT')).toHaveText('Нужен вход');
  await expect(chatgpt.getByRole('button', { name: 'Выйти', exact: true })).toHaveCount(0);
  await expect(chatgpt.getByRole('button', { name: 'Продолжить с ChatGPT', exact: true })).toBeEnabled();
  await press(page, 'ChatGPT', 'Войти другим аккаунтом');
  await expect(label(page, 'ChatGPT')).toHaveText('Осталось проверить лимит');
  const logins = (await inspect(page)).calls.filter(call => ['connect_chatgpt', 'sign_out_chatgpt'].includes(call.command));
  expect(logins).toEqual([{ command: 'sign_out_chatgpt', args: {} }, { command: 'connect_chatgpt', args: { otherAccount: true } }]);
  // The limit is asked again, and the other services stay as they were.
  await expect(chatgpt.getByRole('checkbox', { name: /Лимит приложения 30%/ })).not.toBeChecked();
  await expect(dialog(page).locator('.service-state.working')).toHaveCount(2);
  // Another account of Claude Code is an ordinary sign-in of its program.
  await expand(page, 'Claude Code');
  await press(page, 'Claude Code', 'Войти другим аккаунтом');
  await expect.poll(() => calls(page, 'connect_provider')).toEqual([{ provider: 'claude' }]);
});

test('a model in a row does not change who answers', async ({ page }) => {
  await harness(page, 'readyProviders'); await openModels(page);
  await circle(page, 'Claude Code').click();
  await expect(answers(page)).toHaveAccessibleName('Claude Code');
  await row(page, 'ChatGPT').getByRole('combobox', { name: 'Модель ChatGPT', exact: true }).selectOption('chatgpt-example-fast');
  await expect.poll(() => calls(page, 'select_model')).toEqual([{ provider: 'chatgpt', modelId: 'chatgpt-example-fast' }]);
  await expect(answers(page)).toHaveAccessibleName('Claude Code');
  let { state } = await inspect(page);
  expect([state.settings.provider, state.providers.chatgpt.selectedModel, state.providers.claude.selectedModel]).toEqual(['claude', 'chatgpt-example-fast', 'claude-example']);
  // Chosen later, the service answers with the model it was given here.
  await circle(page, 'ChatGPT').click();
  await expect(answers(page)).toHaveAccessibleName('ChatGPT');
  ({ state } = await inspect(page));
  expect([state.settings.provider, state.providers.chatgpt.selectedModel]).toEqual(['chatgpt', 'chatgpt-example-fast']);
  expect(Object.values(state.providers).every(provider => provider.connected)).toBe(true);
  // The choice has a command of its own: the settings form is not sent for it.
  expect(await calls(page, 'choose_service')).toEqual([{ provider: 'claude', modelId: null }, { provider: 'chatgpt', modelId: null }]);
  expect((await inspect(page)).calls.some(call => ['update_settings', 'request_answer', 'summarize_room', 'start_listening'].includes(call.command))).toBe(false);
});

// A choice is kept at once, so a model on the way to the wanted one would answer or translate, and it may cost more.
test('a key only opens a closed list of models, and Enter chooses there', async ({ page }) => {
  await harness(page, 'readyProviders'); await openModels(page);
  // Antigravity answers, so its row is open and has both lists.
  for (const [name, command, modelId] of [['Модель Antigravity', 'select_model', 'antigravity-example-fast'], ['Модель для перевода', 'select_translation_model', 'antigravity-example']]) {
    const list = row(page, 'Antigravity').getByRole('combobox', { name, exact: true });
    const expectOpen = (wanted, after) => expect.poll(() => list.evaluate(element => element.matches(':open')), { message: `${name}: is it open after ${after}` }).toBe(wanted);
    await list.focus();
    for (const key of ['ArrowDown', 'ArrowUp', 'End', 'g']) {
      await page.keyboard.press(key); await expectOpen(true, key);
      await page.keyboard.press('Escape'); await expectOpen(false, `${key} and Escape`);
      await expect(list, key).toBeFocused();
    }
    expect(await calls(page, command), name).toEqual([]);
    await page.keyboard.press('ArrowDown'); await expectOpen(true, 'ArrowDown');
    await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter');
    await expect.poll(() => calls(page, command), name).toEqual([{ provider: 'antigravity', modelId }]);
    await expect(list).toHaveValue(modelId);
  }
});

// An arrow is pressed to go down the window too, and the service it passes would get the next answer and the phrases to translate.
test('the arrows only walk the circles, and a space or Enter chooses who answers', async ({ page }) => {
  const NOBODY = 'Никто, только расшифровка';
  await harness(page, 'readyProviders');
  await harness(page, 'forcePhase', 'claude', 'signedOut');
  // Long enough for a look at the wait on a busy computer.
  await harness(page, 'delayCommand', 'choose_service', 'chatgpt', 1500);
  await openModels(page);
  await circle(page, 'Antigravity').click();
  // Past the last circle comes the first one. Claude Code cannot be chosen now, so the arrows pass it by.
  for (const [key, name] of [['ArrowDown', NOBODY], ['ArrowUp', 'Antigravity'], ['ArrowLeft', 'ChatGPT'], ['ArrowUp', NOBODY], ['ArrowRight', 'ChatGPT']]) {
    await page.keyboard.press(key);
    await expect(circle(page, name), key).toBeFocused();
    // The person sees where the keyboard is, and that the choice is the same.
    expect(await circle(page, name).evaluate(element => element.matches(':focus-visible')), key).toBe(true);
    await expect(answers(page), key).toHaveAccessibleName('Antigravity');
  }
  expect(await calls(page, 'choose_service')).toEqual([]);
  await page.keyboard.press('Space');
  // While the choice is being saved the circle waits, and the keyboard stays on it.
  await expect(circle(page, 'ChatGPT')).toHaveAttribute('aria-disabled', 'true');
  await expect(circle(page, 'ChatGPT')).toBeFocused();
  await expect(answers(page)).toHaveAccessibleName('ChatGPT');
  await expect(circle(page, 'ChatGPT')).not.toHaveAttribute('aria-disabled', 'true');
  await expect(circle(page, 'ChatGPT')).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('Enter');
  await expect(answers(page)).toHaveAccessibleName(NOBODY);
  await expect(circle(page, NOBODY)).toBeFocused();
  expect((await calls(page, 'choose_service')).map(call => call.provider)).toEqual(['chatgpt', null]);
});

test('a sign-in without a chosen model makes its service answer', async ({ page }) => {
  await harness(page, 'disconnectProviders');
  await harness(page, 'chooseNobody');
  await openModels(page);
  await expect(answers(page)).toHaveAccessibleName('Никто, только расшифровка');
  expect(await expanded(page)).toEqual([]);
  await press(page, 'Claude Code', 'Войти');
  await expect(answers(page)).toHaveAccessibleName('Claude Code');
  // The next one changes nothing: a service answers already.
  await press(page, 'ChatGPT', 'Продолжить с ChatGPT');
  await expect.poll(async () => (await inspect(page)).state.providers.chatgpt.connected).toBe(true);
  await expect(answers(page)).toHaveAccessibleName('Claude Code');
  const { settings } = (await inspect(page)).state;
  expect([settings.provider, settings.onlyTranscription]).toEqual(['claude', false]);
});

test('a failed action says so in the window', async ({ page }) => {
  await harness(page, 'readyProviders'); await openModels(page);
  await harness(page, 'failNext', 'refresh_models');
  await press(page, 'Antigravity', 'Проверить сейчас');
  await expect(dialog(page).getByRole('alert')).toContainText('Тест: операция не удалась');
  await dialog(page).getByRole('alert').getByRole('button', { name: 'Закрыть сообщение об ошибке', exact: true }).click();
  await expect(dialog(page).getByRole('alert')).toHaveCount(0);
  // A choice that is not saved goes back to the circle it was on.
  await harness(page, 'failNext', 'choose_service');
  await circle(page, 'Claude Code').click();
  await expect(dialog(page).getByRole('alert')).toContainText('Тест: операция не удалась');
  await expect(answers(page)).toHaveAccessibleName('Antigravity');
});

test('a service without its program leads to the path of the program', async ({ page }) => {
  await harness(page, 'forcePhase', 'claude', 'missing', 'Файл Claude Code не найден');
  await openModels(page);
  await press(page, 'Claude Code', 'Указать программу');
  await expect(dialog(page)).toBeHidden();
  const programs = page.getByRole('dialog', { name: 'Программы и распознавание', exact: true });
  await expect(programs.getByRole('textbox', { name: 'Программа Claude Code', exact: true })).toBeInViewport({ ratio: 1 });
  // Without such a need the paths are out of sight.
  await programs.getByRole('button', { name: 'Закрыть', exact: true }).click();
  await page.getByRole('button', { name: 'Настройки', exact: true }).click();
  await page.getByRole('dialog', { name: 'Настройки', exact: true }).getByRole('button', { name: 'Программы и распознавание', exact: true }).click();
  await expect(programs).toBeVisible();
  await expect(programs.getByRole('textbox', { name: 'Программа Claude Code', exact: true })).toBeHidden();
});

test('every state fits a small window', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 });
  await harness(page, 'readyProviders');
  await harness(page, 'addModel', 'claude', 'claude-long', 'Claude с очень длинным названием модели, которое не помещается в строку');
  await openModels(page);
  const reasons = { extraUsage: 'Включена доплата сверх подписки. Выключи Extra usage в настройках Claude и нажми «Проверить сейчас»', unsuitable: 'Подписку этого аккаунта ChatGPT нельзя использовать в других приложениях', missing: 'Файл Claude Code не найден: C:\\Program Files\\ClaudeCodeWithAVeryLongFolderNameThatHasNoSpaces\\claude.exe' };
  // What is cut off or reaches out of its row or of the window.
  const cut = () => dialog(page).evaluate(element => {
    const area = element.getBoundingClientRect();
    return [element, ...element.querySelectorAll('.service-row, .service-row :not(option)')].filter(part => {
      const box = part.getBoundingClientRect();
      const around = part.closest('.service-row')?.getBoundingClientRect() ?? area;
      const clipped = part.scrollWidth > part.clientWidth + 1 && getComputedStyle(part).display !== 'inline' && !['SELECT', 'INPUT', 'svg'].includes(part.tagName);
      return clipped || box.right > around.right + 1 || box.left < around.left - 1 || around.right > area.right + 1;
    }).map(part => `${part.tagName}.${part.className}`);
  });
  for (const [id, name] of [['claude', 'Claude Code'], ['chatgpt', 'ChatGPT'], ['antigravity', 'Antigravity']]) {
    await expand(page, name);
    for (const phase of ['working', 'checking', 'unavailable', 'limits', 'extraUsage', 'model', 'auth', 'signedOut', 'missing', 'unsuitable']) {
      await harness(page, 'forcePhase', id, phase, reasons[phase] ?? 'Нет связи');
      await expect(label(page, name)).toHaveClass(`service-state ${phase}`);
      expect(await cut(), `${name}: ${phase}`).toEqual([]);
      expect(await dialog(page).evaluate(element => element.getBoundingClientRect().bottom)).toBeLessThanOrEqual(650);
    }
    // The last button of the row can be reached.
    const last = row(page, name).getByRole('button').last();
    await last.scrollIntoViewIfNeeded();
    await expect(last).toBeInViewport({ ratio: 1 });
  }
});
