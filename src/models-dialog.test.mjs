import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createServer } from 'vite';
import react from '@vitejs/plugin-react';

const server = await createServer({ configFile: false, cacheDir: 'node_modules/.vite-test-models', plugins: [react()], server: { middlewareMode: true, hmr: false, watch: null }, appType: 'custom', logLevel: 'silent' });
after(() => server.close());
const { ModelsDialog } = await server.ssrLoadModule('/src/models-dialog.tsx');
const { ServiceRow } = await server.ssrLoadModule('/src/service-row.tsx');
const { connectionPhase, serviceName } = await server.ssrLoadModule('/src/provider-connection.ts');
const { emptyState } = await server.ssrLoadModule('/src/types.ts');

const services = ['claude', 'chatgpt', 'antigravity'];
const phases = ['working', 'checking', 'unavailable', 'limits', 'extraUsage', 'model', 'auth', 'signedOut', 'missing', 'unsuitable'];
const names = Object.fromEntries(services.map(id => [id, serviceName(emptyState.settings, id)]));
/** Every service works, Antigravity answers. */
function state() {
  const value = structuredClone(emptyState);
  Object.assign(value.settings, { provider: 'antigravity', onlyTranscription: false });
  for (const id of services) {
    value.providers[id] = { connected: true, loading: false, authPending: false, budgetConfirmed: true, phase: 'working', status: '', selectedModel: `${id}-from-catalog`, models: [{ id: `${id}-from-catalog`, name: `${id} catalog model` }, { id: `${id}-second`, name: `${id} second model` }] };
  }
  return value;
}
/** DeepSeek is connected by a key as well. `card`: what its state is, `connection`: what is known of it. */
function withKey(card = {}, connection = {}) {
  const value = state();
  value.settings.connections = [{ id: 3, code: 'api-3', service: 'deepseek', name: 'Работа', format: 'openaiChat', address: 'https://api.deepseek.com', extra: '', model: 'chat', translationModel: null, ownModels: [], window: null, keyed: true,
    about: 'DeepSeek, OpenAI Chat Completions, api.deepseek.com', page: true, near: false, ...connection }];
  value.providers['api-3'] = { ...value.providers.antigravity, selectedModel: 'chat', models: [{ id: 'chat', name: 'DeepSeek Chat' }, { id: 'coder', name: 'DeepSeek Coder' }], ...card };
  return value;
}
function put(id, change) { const value = state(); Object.assign(value.providers[id], change, change.phase === 'auth' ? { authPending: true } : {}); return value; }
let calls = 0;
const run = async () => { calls++; return true; };
const nothing = () => {};
function dialog(value, extra = {}) {
  return renderToStaticMarkup(createElement(ModelsDialog, { open: true, focus: null, state: value, connected: true, pending: new Set(), run, error: null, limits: null, onDismissError: nothing, onClose: nothing, onPrograms: nothing, onConnection: nothing, ...extra }));
}
function row(id, value, extra = {}) {
  return renderToStaticMarkup(createElement(ServiceRow, { id, state: value, connected: true, pending: new Set(), run, expanded: true, onExpand: nothing, onPrograms: nothing, onConnection: nothing, ...extra }));
}
const text = html => html.replace(/<option[^]*?<\/option>/g, '').replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').replaceAll('&quot;', '"').trim();
/** The button with these words, or null. */
function button(html, words) {
  const found = [...html.matchAll(/<button([^>]*)>([^]*?)<\/button>/g)].find(([, , inside]) => text(inside) === words);
  return found ? { disabled: found[1].includes('disabled=""') } : null;
}
const buttons = html => [...html.matchAll(/<button[^>]*>([^]*?)<\/button>/g)].map(([, inside]) => text(inside)).filter(Boolean);
const circles = html => [...html.matchAll(/<input type="radio"([^>]*)\/>/g)].map(([, attributes]) => ({ of: attributes.match(/aria-labelledby="answering-([^"]+)"/)[1], checked: attributes.includes('checked=""'), disabled: attributes.includes(' disabled=""'), waits: attributes.includes('aria-disabled="true"') }));
const checkbox = html => html.match(/<label class="budget-confirmation"><input([^>]*)\/><span>([^<]*)<\/span>/)?.slice(1);
/** The list with this name or with these words beside it: whether it is closed, what is chosen and what may be. */
function select(html, name) {
  const label = html.match(new RegExp(`<label for="([^"]+)">${name}</label>`));
  const found = html.match(new RegExp(`<select[^>]*${label ? `id="${label[1]}"` : `aria-label="${name}"`}([^>]*)>([^]*?)</select>`));
  if (!found) return null;
  const options = [...found[2].matchAll(/<option([^>]*)>([^]*?)<\/option>/g)].map(([, attributes, words]) => ({ words, chosen: attributes.includes('selected=""'), closed: attributes.includes('disabled=""') }));
  return { disabled: found[0].slice(0, found[0].indexOf('>')).includes('disabled=""'), options: options.map(option => option.words), chosen: options.find(option => option.chosen)?.words, closed: options.filter(option => option.closed).map(option => option.words) };
}
const opened = html => [...html.matchAll(/<button[^>]*aria-expanded="(true|false)"[^>]*aria-label="Подробнее: ([^"]+)"/g)].filter(([, expanded]) => expanded === 'true').map(([, , name]) => name);

test('the window says who answers, in the order of the list, and does nothing by itself', () => {
  const value = state(); const before = structuredClone(value); calls = 0;
  const html = dialog(value);
  assert.match(text(html), /^Модели Расшифровка работает и без модели\. Модель нужна для ответов, итогов и перевода\. Кто отвечает Никто, только расшифровка Вход не нужен Claude Code Работает .*ChatGPT Работает .*Antigravity Работает/);
  assert.deepEqual(circles(html).map(circle => circle.of), ['nobody', 'claude', 'chatgpt', 'antigravity']);
  assert.deepEqual(circles(html).filter(circle => circle.checked).map(circle => circle.of), ['antigravity']);
  value.settings.onlyTranscription = true;
  assert.deepEqual(circles(dialog(value)).filter(circle => circle.checked).map(circle => circle.of), ['nobody']);
  value.settings.onlyTranscription = false;
  assert.equal(calls, 0); assert.deepEqual(value, before);
  assert.doesNotMatch(html, /type="password"|type="email"/);
});

test('under the services stands who translates, and what goes where', () => {
  const value = withKey();
  const translator = (extra = {}) => select(dialog(value, extra), 'Кто переводит');
  const all = ['Тот же, кто отвечает', 'Claude Code', 'ChatGPT', 'Antigravity', 'Работа'];
  assert.deepEqual(translator(), { disabled: false, options: all, chosen: 'Тот же, кто отвечает', closed: [] });
  assert.ok(text(dialog(value)).endsWith('Подключить по API Кто переводит Фразы для перевода, ответы, итоги и сжатие уходят в "Antigravity".'));
  value.settings.translationProvider = 'claude';
  assert.equal(translator().chosen, 'Claude Code');
  assert.ok(text(dialog(value)).endsWith('в "Claude Code" уходит каждая новая фраза и до шести предыдущих. Ответы, итоги и сжатие - в "Antigravity".'));
  // The translator was removed: that is not a choice, the person makes one.
  value.settings.translationProvider = 'nobody';
  assert.deepEqual(translator(), { disabled: false, options: ['Выбери, кто переводит', ...all], chosen: 'Выбери, кто переводит', closed: ['Выбери, кто переводит'] });
  // An answer on its way does not mind the choice, and a choice being saved keeps the keyboard here.
  Object.assign(value, { busy: true });
  assert.equal(translator().disabled, false);
  assert.deepEqual([translator({ connected: false }).disabled, translator({ pending: new Set(['choose_translator']) }).disabled], [true, false]);
  assert.match(dialog(value, { pending: new Set(['choose_translator']) }), /<select[^>]*id="translator"[^>]*aria-disabled="true"/);
});

test('a service that lacks something cannot be chosen to translate, and the list says why', () => {
  const value = withKey({ phase: 'signedOut' }); value.settings.translationProvider = 'claude';
  Object.assign(value.providers.chatgpt, { phase: 'missing' });
  const lacks = ['ChatGPT - не найден', 'Работа - ключ не принят'];
  assert.deepEqual(select(dialog(value), 'Кто переводит'), { disabled: false, options: ['Тот же, кто отвечает', 'Claude Code', lacks[0], 'Antigravity', lacks[1]], chosen: 'Claude Code', closed: lacks });
  for (const phase of phases) {
    Object.assign(value.providers.claude, { phase });
    const { chosen, closed } = select(dialog(value), 'Кто переводит');
    const { canChoose, label } = connectionPhase('claude', value.providers.claude);
    // The chosen one stays chosen whatever happens to it.
    const words = canChoose ? 'Claude Code' : `Claude Code - ${label[0].toLowerCase()}${label.slice(1)}`;
    assert.deepEqual([chosen, closed.includes(words)], [words, !canChoose], phase);
  }
});

test('one row is open: the one the window was opened on, else the service that answers', () => {
  const value = state();
  assert.deepEqual(opened(dialog(value)), ['Antigravity']);
  assert.deepEqual(opened(dialog(value, { focus: 'claude' })), ['Claude Code']);
  value.settings.onlyTranscription = true;
  assert.deepEqual(opened(dialog(value)), []);
  assert.deepEqual(opened(dialog(value, { focus: 'chatgpt' })), ['ChatGPT']);
  assert.doesNotMatch(dialog(value), /Модель для перевода/);
});

test('a circle is open in the states in which the service may be chosen, and the chosen one stays marked', () => {
  for (const id of services) for (const phase of phases) {
    const value = put(id, { phase });
    const [circle] = circles(row(id, value));
    assert.deepEqual(circle, { of: id, checked: id === 'antigravity', disabled: !connectionPhase(id, value.providers[id]).canChoose, waits: false }, `${id}: ${phase}`);
  }
  const [nobody] = circles(dialog(put('antigravity', { phase: 'signedOut', connected: false, models: [] })));
  assert.deepEqual([nobody.checked, nobody.disabled], [false, false]);
});

test('on the right stands the one thing the state asks for', () => {
  const doing = { auth: 'Отменить', signedOut: 'Войти', unsuitable: 'Войти', missing: 'Указать программу' };
  for (const id of services) for (const phase of phases) {
    const html = row(id, put(id, { phase }), { expanded: false });
    const wanted = id === 'chatgpt' && doing[phase] === 'Войти' ? 'Продолжить с ChatGPT' : doing[phase];
    assert.deepEqual(buttons(html), wanted ? [wanted] : [], `${id}: ${phase}`);
    assert.equal(Boolean(select(html, `Модель ${names[id]}`)), !wanted, `${id}: ${phase}`);
    if (wanted) assert.deepEqual(button(html, wanted), { disabled: false }, `${id}: ${phase}`);
  }
});

test('under the name stands the state, and the reason when there is one', () => {
  for (const id of services) for (const phase of phases) for (const expanded of [true, false]) {
    const value = put(id, { phase });
    const name = names[id]; const { label } = connectionPhase(id, value.providers[id]);
    assert.ok(text(row(id, value, { expanded })).startsWith(`${name} ${label}`), `${id}: ${phase}`);
    assert.doesNotMatch(row(id, value, { expanded }), /class="service-reason"/);
    value.providers[id].status = 'Причина словами';
    assert.ok(text(row(id, value, { expanded })).startsWith(`${name} ${label} Причина словами`), `${id}: ${phase}`);
  }
});

test('the lists name a saved model that the catalog does not have', () => {
  const value = state(); const claude = value.providers.claude;
  const lists = () => ['Модель Claude Code', 'Модель для перевода'].map(name => select(row('claude', value), name));
  let [answers, translation] = lists();
  assert.deepEqual(answers, { disabled: false, options: ['claude catalog model', 'claude second model'], chosen: 'claude catalog model', closed: [] });
  assert.deepEqual(translation, { disabled: false, options: ['Та же', 'claude catalog model', 'claude second model'], chosen: 'Та же', closed: [] });
  // Both chosen models left the catalog.
  Object.assign(value.settings, { claudeModel: 'claude-old', claudeTranslationModel: 'claude-older' });
  Object.assign(claude, { phase: 'model', selectedModel: null });
  [answers, translation] = lists();
  assert.deepEqual([answers.disabled, answers.chosen, answers.closed], [false, 'claude-old — нет в каталоге', ['claude-old — нет в каталоге']]);
  assert.deepEqual([translation.disabled, translation.chosen, translation.closed], [false, 'claude-older — нет в каталоге', ['claude-older — нет в каталоге']]);
  // No catalog in this run yet: the saved models are named, and there is nothing to choose from.
  Object.assign(claude, { phase: 'unavailable', connected: false, models: [] });
  [answers, translation] = lists();
  assert.deepEqual(answers, { disabled: true, options: ['claude-old'], chosen: 'claude-old', closed: [] });
  assert.deepEqual([translation.disabled, translation.chosen], [false, 'claude-older'], 'от своей модели перевода можно отказаться и без каталога');
  // Nothing was ever chosen.
  Object.assign(value.settings, { claudeModel: null, claudeTranslationModel: null });
  assert.deepEqual(lists().map(list => [list.disabled, list.chosen]), [[true, 'Пока нет моделей'], [true, 'Та же']]);
  Object.assign(claude, { phase: 'checking', loading: true });
  assert.equal(lists()[0].chosen, 'Загружаю модели…');
  Object.assign(claude, { phase: 'model', loading: false, connected: true, models: [{ id: 'claude-new', name: 'Claude new' }] });
  assert.deepEqual([lists()[0].chosen, lists()[0].closed], ['Выбери модель', ['Выбери модель']]);
});

test('ChatGPT shows its account and lets the person change it or sign out', () => {
  const chatgpt = change => row('chatgpt', put('chatgpt', { account: 'someone@example.com', registered: true, ...change }));
  assert.match(text(chatgpt({})), /Аккаунт: someone@example\.com/);
  assert.deepEqual(buttons(chatgpt({})), ['Лимиты ChatGPT', 'Проверить сейчас', 'Войти другим аккаунтом', 'Выйти']);
  assert.deepEqual(buttons(chatgpt({ registered: false })), ['Лимиты ChatGPT', 'Проверить сейчас', 'Выйти']);
  const out = chatgpt({ phase: 'signedOut', connected: false, budgetConfirmed: false, account: null, models: [], selectedModel: null });
  assert.doesNotMatch(out, /Аккаунт/);
  assert.deepEqual(buttons(out), ['Продолжить с ChatGPT', 'Лимиты ChatGPT', 'Проверить сейчас', 'Войти другим аккаунтом']);
  assert.deepEqual(button(out, 'Проверить сейчас'), { disabled: true }, 'без входа проверять нечего');
});

test('Claude Code and Antigravity offer what they have', () => {
  const value = state();
  assert.deepEqual(buttons(row('claude', value)), ['Лимиты Claude', 'Проверить сейчас', 'Войти другим аккаунтом']);
  // The button on the right signs in already.
  assert.deepEqual(buttons(row('claude', put('claude', { phase: 'signedOut' }))), ['Войти', 'Лимиты Claude', 'Проверить сейчас']);
  assert.deepEqual(buttons(row('antigravity', value)), ['Проверить сейчас']);
  assert.match(text(row('antigravity', value)), /While We Talk запрашивает ответы без дополнительных кредитов Antigravity\./);
  assert.doesNotMatch(row('antigravity', value), /Лимиты/);
});

test('ChatGPT asks once for its limit, by the name the app has there', () => {
  const value = state(); const chatgpt = value.providers.chatgpt; calls = 0;
  Object.assign(chatgpt, { phase: 'limits', budgetConfirmed: false });
  let html = row('chatgpt', value);
  assert.match(html, /Ответы расходуют подписку ChatGPT\. Поставь в её настройках лимит 30% для приложения While We Talk и выключи платные кредиты/);
  const [attributes, words] = checkbox(html);
  assert.equal(words, 'Лимит приложения 30%, платные кредиты выключены');
  assert.doesNotMatch(attributes, /checked|disabled/);
  // The service may be chosen already: only its answers wait.
  assert.equal(circles(html)[0].disabled, false);
  assert.equal(calls, 0);
  chatgpt.appName = 'Local Speech Subscription Check';
  assert.match(row('chatgpt', value), /для приложения Local Speech Subscription Check и выключи/);
  Object.assign(chatgpt, { phase: 'working', budgetConfirmed: true });
  html = row('chatgpt', value);
  assert.match(html, /Лимит 30% проверен, платные кредиты выключены\./); assert.equal(checkbox(html), undefined);
  Object.assign(chatgpt, { phase: 'signedOut', connected: false, budgetConfirmed: false });
  assert.equal(checkbox(row('chatgpt', value)), undefined, 'до входа подтверждать нечего');
});

test('Claude Code reports the paid use itself, and the checkbox stays only where its word is not enough', () => {
  const value = state(); const claude = value.providers.claude;
  // Off: confirmed by the check, nothing to tick.
  Object.assign(claude, { budgetConfirmed: true, extraUsage: 'off' });
  let html = row('claude', value);
  assert.match(html, /Claude Code проверил: доплата сверх подписки выключена\./); assert.equal(checkbox(html), undefined);
  // On, as Claude Code says: only its next word counts, so there is nothing to tick.
  Object.assign(claude, { phase: 'extraUsage', status: 'Включена доплата сверх подписки. Выключи Extra usage', budgetConfirmed: false, extraUsage: 'on', overageSeen: false });
  html = row('claude', value);
  assert.match(html, />Включена доплата сверх подписки</); assert.equal(checkbox(html), undefined);
  // On, because a request was already paid for: only the person lifts that.
  Object.assign(claude, { status: 'Запрос к Claude уже уходил в доплату', overageSeen: true });
  html = row('claude', value);
  assert.match(html, /Запрос к Claude уже уходил в доплату/); assert.equal(checkbox(html)[1], 'Доплата выключена');
  assert.doesNotMatch(checkbox(html)[0], /checked|disabled/);
  // Before the login there is nothing to tick: the check comes with the login.
  Object.assign(claude, { phase: 'signedOut', status: '', connected: false, extraUsage: 'unknown', overageSeen: false });
  html = row('claude', value);
  assert.match(html, /После входа приложение само проверит, выключена ли доплата сверх подписки\./); assert.equal(checkbox(html), undefined);
  // Signed in without a clear answer: the person ticks the box.
  Object.assign(claude, { phase: 'limits', connected: true });
  html = row('claude', value);
  assert.match(html, /Claude Code не сообщил, выключена ли доплата сверх подписки\. Выключи Extra usage в настройках Claude\./);
  assert.equal(checkbox(html)[1], 'Доплата выключена');
  // A confirmation by hand keeps its own words.
  Object.assign(claude, { phase: 'working', budgetConfirmed: true });
  html = row('claude', value);
  assert.match(html, />Доплата сверх подписки выключена\.</); assert.doesNotMatch(html, /Claude Code проверил/);
});

test('an answer or a summary on its way closes every change, and the window says why', () => {
  const notice = 'Модель можно сменить, когда закончится ответ';
  assert.doesNotMatch(dialog(state()), new RegExp(notice));
  for (const going of ['busy', 'summaryBusy']) {
    const value = put('claude', { phase: 'limits', budgetConfirmed: false }); value[going] = true;
    Object.assign(value.providers.chatgpt, { phase: 'signedOut', connected: false });
    const html = dialog(value, { focus: 'claude' });
    assert.ok(text(html).includes(notice), going);
    assert.deepEqual(circles(html).map(circle => circle.disabled), Array(4).fill(true), going);
    for (const name of ['Модель Claude Code', 'Модель для перевода', 'Модель Antigravity']) assert.equal(select(html, name).disabled, true, `${going}: ${name}`);
    for (const words of ['Продолжить с ChatGPT', 'Проверить сейчас', 'Войти другим аккаунтом']) assert.deepEqual(button(html, words), { disabled: true }, `${going}: ${words}`);
    assert.match(checkbox(html)[0], /disabled/);
    // A sign-in is cancelled at any time, and the limits are only looked at.
    assert.deepEqual(button(html, 'Лимиты Claude'), { disabled: false });
    Object.assign(value.providers.antigravity, { phase: 'auth', authPending: true });
    assert.deepEqual(button(row('antigravity', value), 'Отменить'), { disabled: false });
  }
});

test('while a choice is being saved the circles wait, and nothing else does', () => {
  const html = dialog(state(), { pending: new Set(['choose_service']) });
  // Not `disabled`: the circle under the keyboard would lose the focus at every choice.
  assert.deepEqual(circles(html).map(circle => [circle.disabled, circle.waits]), Array(4).fill([false, true]));
  for (const name of services.map(id => `Модель ${names[id]}`)) assert.equal(select(html, name).disabled, false, name);
});

test('a row is closed for other changes while one of them goes', () => {
  const left = (id, change = {}, pending = []) => {
    const html = row(id, put(id, { phase: 'limits', registered: true, budgetConfirmed: false, ...change }), { pending: new Set(pending) });
    const open = ['Войти другим аккаунтом', 'Выйти'].filter(words => button(html, words)?.disabled === false);
    if (select(html, `Модель ${names[id]}`)?.disabled === false) open.push('модель');
    if (!checkbox(html)[0].includes('disabled')) open.push('галочка');
    return open;
  };
  const all = ['Войти другим аккаунтом', 'Выйти', 'модель', 'галочка'];
  assert.deepEqual(left('chatgpt'), all);
  assert.deepEqual(left('chatgpt', { loading: true }), [], 'идёт проверка');
  assert.deepEqual(left('chatgpt', { phase: 'auth' }), [], 'открыта страница входа');
  for (const request of ['connect_chatgpt', 'sign_out_chatgpt']) assert.deepEqual(left('chatgpt', {}, [request]), ['модель', 'галочка'], request);
  assert.deepEqual(left('chatgpt', {}, ['confirm_budget']), all.filter(change => change !== 'галочка'));
  assert.deepEqual(left('claude', {}, ['confirm_claude_subscription']), ['Войти другим аккаунтом', 'модель']);
  assert.deepEqual(left('claude', {}, ['connect_provider:claude']), ['модель', 'галочка']);
  // What goes in another service does not touch this one.
  assert.deepEqual(left('claude', {}, ['refresh_models:chatgpt', 'connect_provider:antigravity', 'select_model:chatgpt']), ['Войти другим аккаунтом', 'модель', 'галочка']);
  for (const pending of ['select_model:claude', 'select_translation_model:claude']) assert.equal(select(row('claude', state(), { pending: new Set([pending]) }), 'Модель для перевода').disabled, true, pending);
});

test('a service that waits for the browser offers only to cancel the sign-in', () => {
  for (const id of services) {
    const html = row(id, put(id, { phase: 'auth', registered: true, account: 'someone@example.com' }));
    assert.match(html, /Жду входа в браузере…/);
    assert.deepEqual(button(html, 'Отменить'), { disabled: false }, id);
    assert.deepEqual(button(html, 'Проверить сейчас'), { disabled: true }, id);
    for (const words of ['Войти', 'Продолжить с ChatGPT', 'Войти другим аккаунтом', 'Выйти']) assert.equal(button(html, words), null, `${id}: ${words}`);
  }
  const cancelling = row('claude', put('claude', { phase: 'auth' }), { pending: new Set(['cancel_provider_login:claude']) });
  assert.deepEqual(button(cancelling, 'Отменить'), { disabled: true });
});

test('a connection by a key has a row after the subscriptions, with the same lists', () => {
  const value = withKey({}, { translationModel: 'coder' });
  const html = dialog(value, { focus: 'api-3' });
  assert.deepEqual(circles(html).map(circle => circle.of), ['nobody', ...services, 'api-3']);
  assert.deepEqual(opened(html), ['Работа']);
  assert.equal(select(html, 'Модель Работа').chosen, 'DeepSeek Chat');
  assert.deepEqual(select(html, 'Модель для перевода'), { disabled: false, options: ['Та же', 'DeepSeek Chat', 'DeepSeek Coder'], chosen: 'DeepSeek Coder', closed: [] });
  value.settings.provider = 'api-3';
  assert.deepEqual(circles(dialog(value)).filter(circle => circle.checked).map(circle => circle.of), ['api-3']);
  assert.deepEqual(opened(dialog(value)), ['Работа']);
});

test('behind the arrow of a connection stands who answers and what may be done with the key', () => {
  const html = row('api-3', withKey());
  assert.match(text(html), /^Работа Работает .*DeepSeek, OpenAI Chat Completions, api\.deepseek\.com/);
  assert.deepEqual(buttons(html), ['Проверить сейчас', 'Изменить', 'Ключи и расходы', 'Отключить']);
  assert.deepEqual(buttons(row('api-3', withKey({}, { page: false }))), ['Проверить сейчас', 'Изменить', 'Отключить'], 'своя страница известна не у каждого сервиса');
  // What belongs to a subscription has no place here.
  assert.doesNotMatch(html, /Войти|Выйти|Лимит|доплат|подписк/);
});

test('in place of the models of a connection stands what it lacks', () => {
  const lacks = { signedOut: 'Заменить ключ', unsuitable: 'Изменить' };
  for (const phase of ['working', 'checking', 'unavailable', 'model', 'signedOut', 'unsuitable']) {
    const value = withKey({ phase, status: 'Причина словами' });
    const html = row('api-3', value, { expanded: false });
    assert.deepEqual(buttons(html), lacks[phase] ? [lacks[phase]] : [], phase);
    assert.equal(Boolean(select(html, 'Модель Работа')), !lacks[phase], phase);
    assert.ok(text(html).startsWith(`Работа ${connectionPhase('api-3', value.providers['api-3']).label} Причина словами`), phase);
    // A key that was refused may be checked again: the person may have mended it on the page of the service.
    if (phase !== 'checking') assert.deepEqual(button(row('api-3', value), 'Проверить сейчас'), { disabled: false }, phase);
  }
});

test('an answer on its way closes the changes of a connection, a check of it closes only its own', () => {
  const closed = (value, extra) => { const html = dialog(value, { focus: 'api-3', ...extra }); return ['Проверить сейчас', 'Изменить', 'Ключи и расходы', 'Отключить', 'Подключить по API'].filter(words => button(html, words).disabled); };
  assert.deepEqual(closed(withKey()), []);
  for (const going of ['busy', 'summaryBusy']) assert.deepEqual(closed({ ...withKey(), [going]: true }), ['Проверить сейчас', 'Изменить', 'Отключить', 'Подключить по API'], going);
  assert.deepEqual(closed(withKey({ loading: true })), ['Проверить сейчас', 'Изменить', 'Отключить']);
  assert.deepEqual(closed(withKey(), { connected: false }), ['Проверить сейчас', 'Изменить', 'Отключить', 'Подключить по API']);
  assert.deepEqual(closed(withKey(), { pending: new Set(['disconnect_api:api-3']) }), ['Проверить сейчас', 'Изменить', 'Отключить']);
  assert.deepEqual(closed(withKey(), { pending: new Set(['disconnect_api:api-4', 'refresh_models:claude']) }), []);
  assert.deepEqual(button(row('api-3', { ...withKey({ phase: 'signedOut' }), busy: true }), 'Заменить ключ'), { disabled: true });
});

test('no row keeps the words of the old window or guesses the gender of the person', () => {
  for (const id of services) for (const phase of phases) {
    for (const change of [{}, { connected: false, budgetConfirmed: false }, { budgetConfirmed: false }, { budgetConfirmed: false, overageSeen: true }]) {
      const html = dialog(put(id, { phase, registered: true, ...change }), { focus: id });
      assert.doesNotMatch(html, /Подключени|Проверить вход|Войти заново|Войти через|Как для ответов|[Тт]ы вошёл|[Тт]ы подтвердил|поставь её сам/, `${id}: ${phase}`);
    }
  }
});
