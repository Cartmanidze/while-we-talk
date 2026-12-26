import test from 'node:test';
import assert from 'node:assert/strict';
import { answerSetup, buttonLabel, currentModel, keepShown, modelList, moreModels, reachable, startRow, summarySetup, translationModel } from './model-choice.ts';

const capital = word => word[0].toUpperCase() + word.slice(1);
const catalogs = { claude: ['sonnet', 'opus', 'haiku'], chatgpt: ['astra', 'luna'], antigravity: ['flash'] };
const cardOf = (catalog, { models = catalog, ...card } = {}) => ({ phase: 'working', loading: false, authPending: false, selectedModel: models[0] ?? null, ...card, models: models.map(model => ({ id: model, name: capital(model) })) });
/** All three services work and Claude answers, unless `parts` say otherwise. `chosen: null`: "Никто". `saved`: the model of Claude in the settings.
 *  `keys`: the connections by a key, each with its name, the model saved in it and what its card says. */
function state({ chosen = 'claude', saved = 'sonnet', busy = false, keys = {}, ...cards } = {}) {
  const providers = Object.fromEntries([
    ...Object.entries(catalogs).map(([id, catalog]) => [id, cardOf(catalog, cards[id])]),
    ...Object.entries(keys).map(([code, { name, model, ...card }]) => [code, cardOf(['chat', 'coder'], card)]),
  ]);
  const connections = Object.entries(keys).map(([code, { name, model }]) => ({ code, name, model, translationModel: null }));
  return { busy, summaryBusy: false, providers, settings: { provider: chosen ?? 'claude', onlyTranscription: chosen === null, claudeModel: saved, chatgptModel: 'astra', antigravityModel: 'flash', connections } };
}
/** The list that has just been opened. */
const open = (parts, query = '', saving = false) => modelList(state(parts), { shown: {}, query, saving });
const label = parts => { const { text, hint, retrying } = buttonLabel(state(parts)); return [text, hint, retrying]; };
const rowsOf = (list, id) => list.groups.find(group => group.id === id)?.rows ?? [];
const kinds = (list, id) => rowsOf(list, id).map(row => row.kind);
const names = (list, id) => rowsOf(list, id).filter(row => row.kind === 'model').map(row => row.name);
const marked = list => [list.nobody, ...list.groups.flatMap(group => group.rows)].filter(row => row?.selected).map(row => row.key);
const many = count => Array.from({ length: count }, (_, index) => `model-${index}`);
/** Two connections by a key. `change`: of the first one. */
const keyed = change => ({ 'api-1': { name: 'DeepSeek', model: 'chat', ...change }, 'api-7': { name: 'Дома', model: 'coder', selectedModel: 'coder' } });
/** One key for hundreds of models. */
const hub = change => ({ 'api-1': { name: 'OpenRouter', model: 'model-300', selectedModel: 'model-300', models: many(412), ...change } });

test('the button names the service and its model, or what is missing', () => {
  const expected = {
    working: ['Claude Code · Sonnet', null, false], checking: ['Claude Code · Sonnet', null, false],
    unavailable: ['Claude Code · Sonnet', 'Не отвечает, пробую снова', true],
    limits: ['Claude Code: осталось проверить доплату', null, false], extraUsage: ['Claude Code: включена доплата сверх подписки', null, false],
    model: ['Claude Code: выбери модель', null, false], auth: ['Claude Code: жду входа в браузере…', null, false],
    signedOut: ['Claude Code: нужен вход', null, false], missing: ['Claude Code: не найден', null, false], unsuitable: ['Claude Code: не подходит', null, false],
  };
  for (const [phase, words] of Object.entries(expected)) assert.deepEqual(label({ chosen: 'claude', claude: { phase } }), words, phase);
  assert.deepEqual(label({ chosen: 'chatgpt', chatgpt: { phase: 'limits' } }), ['ChatGPT: осталось проверить лимит', null, false]);
  assert.deepEqual(label({ chosen: null }), ['Только расшифровка', null, false]);
  // Before the list of models: the saved one by its id, and without it only the service.
  assert.equal(label({ chosen: 'claude', claude: { phase: 'checking', models: [], selectedModel: null }, saved: 'sonnet' })[0], 'Claude Code · sonnet');
  assert.equal(label({ chosen: 'claude', claude: { phase: 'checking', models: [], selectedModel: null }, saved: null })[0], 'Claude Code');
});
test('the answer panel says what is missing, and nothing when an answer may be asked', () => {
  assert.deepEqual(answerSetup(state({ chosen: null })), { title: 'Модель не выбрана', text: 'Расшифровка работает и без неё', action: 'Выбрать модель' });
  for (const phase of ['working', 'checking', 'unavailable']) assert.equal(answerSetup(state({ claude: { phase } })), null, phase);
  assert.deepEqual(answerSetup(state({ claude: { phase: 'signedOut', status: '' } })), { title: 'Claude Code: нужен вход', text: 'Расшифровка работает и без этого', action: 'Открыть модели' });
  assert.equal(answerSetup(state({ claude: { phase: 'missing', status: 'Файл Claude Code не найден' } })).text, 'Файл Claude Code не найден');
});
test('the summary names the same thing and sends to the window', () => {
  const reason = parts => summarySetup(state(parts));
  assert.equal(reason({ chosen: null }), 'Сейчас выбрана только расшифровка. Для итога выбери модель.');
  assert.equal(reason({ claude: { phase: 'signedOut' } }), 'Claude Code: нужен вход. Открой «Модели», чтобы подвести итог.');
  // A label that ends with a mark of its own gets no second one.
  assert.equal(reason({ claude: { phase: 'auth' } }), 'Claude Code: жду входа в браузере… Открой «Модели», чтобы подвести итог.');
  assert.equal(reason({ claude: { phase: 'unavailable' } }), null);
});
test('services keep one order and only the model that answers is marked', () => {
  const list = open({ chosen: 'chatgpt' });
  assert.deepEqual(list.groups.map(group => group.id), ['claude', 'chatgpt', 'antigravity']);
  assert.deepEqual(marked(list), ['chatgpt:astra']);
  assert.deepEqual(marked(open({ chosen: null })), ['nobody']);
});
test('a service that lacks something is one line, a silent one keeps its models', () => {
  for (const phase of ['limits', 'extraUsage', 'auth', 'signedOut', 'missing', 'unsuitable']) assert.deepEqual(kinds(open({ claude: { phase } }), 'claude'), ['service'], phase);
  for (const phase of ['working', 'checking', 'unavailable']) assert.deepEqual(kinds(open({ claude: { phase } }), 'claude'), ['model', 'model', 'model'], phase);
  // No list of models yet: the model chosen earlier; none was chosen: the line that opens the window.
  assert.deepEqual(names(open({ claude: { phase: 'unavailable', models: [] }, saved: 'opus' }), 'claude'), ['opus']);
  assert.deepEqual(kinds(open({ claude: { phase: 'checking', models: [] }, saved: null }), 'claude'), ['service']);
});
test('a model that left the catalog is a pale line, and nothing is marked', () => {
  const list = open({ chosen: 'claude', claude: { phase: 'model', selectedModel: null }, saved: 'sonnet-old' });
  const gone = list.groups[0].rows.find(row => row.gone);
  assert.deepEqual([gone.name, gone.disabled, gone.selected], ['sonnet-old', true, false]);
  assert.deepEqual(marked(list), []);
});
test('models that are shown keep their places while the list is open', () => {
  const before = keepShown(state({ claude: { models: ['opus', 'haiku'] } }), {});
  assert.deepEqual(keepShown(state({ claude: { models: ['sonnet', 'haiku', 'opus'] } }), before).claude, ['opus', 'haiku', 'sonnet']);
  assert.deepEqual(keepShown(state({ claude: { models: ['haiku', 'opus'] } }), before).claude, ['opus', 'haiku']);
  // Before the list of models comes, the model chosen earlier is shown, and it keeps its place as well.
  const alone = keepShown(state({ claude: { phase: 'checking', models: [] }, saved: 'opus' }), {});
  assert.deepEqual(keepShown(state({ saved: 'opus' }), alone).claude, ['opus', 'sonnet', 'haiku']);
});
test('the highlight starts on the chosen service, and not on «Никто» when the service lacks something', () => {
  const start = parts => startRow(state(parts), reachable(open(parts))).key;
  assert.equal(start({ chosen: 'chatgpt' }), 'chatgpt:astra');
  assert.equal(start({ chosen: null }), 'nobody');
  for (const phase of ['limits', 'extraUsage', 'auth', 'signedOut', 'missing', 'unsuitable']) assert.equal(start({ claude: { phase } }), 'claude', phase);
  // Its model left the list: the first of the others.
  assert.equal(start({ claude: { phase: 'model', selectedModel: null }, saved: 'sonnet-old' }), 'claude:sonnet');
});
test('the search comes with more than twelve models and looks at models and services', () => {
  // Two models of ChatGPT and one of Antigravity are there too.
  assert.equal(open({ claude: { models: many(9) } }).search, false);
  assert.equal(open({ claude: { models: many(10) } }).search, true);
  assert.deepEqual(open({}, 'claude op').groups.map(group => names({ groups: [group] }, group.id)), [['Opus']]);
  const nothing = open({}, 'нет такой');
  assert.deepEqual([nothing.nobody, nothing.groups, nothing.empty], [null, [], true]);
  // The search is for models: «Никто» is not among them, whatever its words are.
  assert.equal(open({}, 'никто').nobody, null);
  // A catalog that got shorter does not take away a search in which something is typed.
  assert.equal(open({}, 'opus').search, true);
});
test('while a service is being checked by hand only its saved model may be chosen', () => {
  // A saved model is chosen without the client; another one would be refused: the client is taken.
  const list = open({ chosen: 'chatgpt', claude: { phase: 'checking', loading: true }, saved: 'sonnet' });
  assert.deepEqual(list.groups[0].rows.map(row => row.disabled), [false, true, true]);
});
test('an answer on its way locks the choice but not the way to the window', () => {
  const list = open({ busy: true, antigravity: { phase: 'signedOut' } });
  assert.equal(list.notice, 'Модель можно сменить, когда закончится ответ');
  assert.deepEqual(reachable(list).map(row => row.kind), ['service', 'setup']);
  // While a choice is being saved the models wait too, without the line about an answer.
  const saving = open({}, '', true);
  assert.deepEqual([saving.notice, reachable(saving).map(row => row.kind)], [null, ['setup']]);
});
test('a connection by a key stands after the subscriptions and is chosen like them', () => {
  const list = open({ chosen: 'api-7', keys: keyed() });
  assert.deepEqual(list.groups.map(group => [group.id, group.name]), [['claude', 'Claude Code'], ['chatgpt', 'ChatGPT'], ['antigravity', 'Antigravity'], ['api-1', 'DeepSeek'], ['api-7', 'Дома']]);
  assert.deepEqual([marked(list), names(list, 'api-7')], [['api-7:coder'], ['Chat', 'Coder']]);
  assert.deepEqual(label({ chosen: 'api-7', keys: keyed() }), ['Дома · Coder', null, false]);
  assert.deepEqual(open({ keys: keyed() }, 'deepseek').groups.map(group => group.id), ['api-1']);
  // Its list has not come yet: the model chosen earlier is known from the connection.
  const start = keyed({ phase: 'checking', models: [], selectedModel: null });
  assert.deepEqual(names(open({ keys: start }), 'api-1'), ['chat']);
  assert.equal(label({ chosen: 'api-1', keys: start })[0], 'DeepSeek · chat');
});
test('the model that translates is kept where the model for answers is', () => {
  const value = state({ keys: keyed() });
  Object.assign(value.settings, { claudeTranslationModel: 'haiku' });
  value.settings.connections[1].translationModel = 'chat';
  assert.deepEqual(['claude', 'chatgpt', 'api-1', 'api-7'].map(id => translationModel(value.settings, id)), ['haiku', null, null, 'chat']);
  // A connection that has just gone has neither.
  assert.deepEqual([translationModel(value.settings, 'api-4'), currentModel({ ...value, providers: { ...value.providers, 'api-4': { selectedModel: null } } }, 'api-4')], [null, null]);
});
test('a key that the service has refused is named as it is', () => {
  const parts = phase => ({ chosen: 'api-1', keys: keyed({ phase, status: 'Причина словами' }) });
  assert.deepEqual(label(parts('signedOut')), ['DeepSeek: ключ не принят', null, false]);
  assert.deepEqual(label(parts('unsuitable')), ['DeepSeek: не подходит', null, false]);
  assert.deepEqual(answerSetup(state(parts('signedOut'))), { title: 'DeepSeek: ключ не принят', text: 'Причина словами', action: 'Открыть модели' });
  assert.equal(summarySetup(state(parts('signedOut'))), 'DeepSeek: ключ не принят. Открой «Модели», чтобы подвести итог.');
  assert.deepEqual([kinds(open(parts('signedOut')), 'api-1'), kinds(open(parts('unavailable')), 'api-1')], [['service'], ['model', 'model']]);
});
test('hundreds of models behind one key do not push the others away', () => {
  const list = open({ chosen: 'api-1', keys: hub() });
  assert.deepEqual([names(list, 'api-1'), kinds(list, 'api-1'), list.search], [['Model-300'], ['model', 'more'], true]);
  assert.deepEqual([rowsOf(list, 'api-1').at(-1).count, rowsOf(list, 'api-1').at(-1).disabled], [411, true]);
  // The arrows pass that line by.
  assert.deepEqual(reachable(list).filter(row => row.id === 'api-1').map(row => row.kind), ['model']);
  // Another service answers: one press is still enough to go back to the model of this one.
  assert.deepEqual(names(open({ keys: hub() }), 'api-1'), ['Model-300']);
  // Typing looks through all of them.
  const found = open({ chosen: 'api-1', keys: hub() }, 'openrouter 41');
  assert.deepEqual([names(found, 'api-1'), kinds(found, 'api-1').includes('more')], [['Model-41', 'Model-141', 'Model-241', 'Model-341', 'Model-410', 'Model-411'], false]);
  // As many as one looks through are all there, and so are the models of a subscription.
  assert.deepEqual([20, 21].map(count => names(open({ keys: hub({ model: 'model-0', selectedModel: 'model-0', models: many(count) }) }), 'api-1').length), [20, 1]);
  assert.equal(names(open({ claude: { models: many(30) }, saved: 'model-0' }), 'claude').length, 30);
});
test('the line about the other models counts them in Russian', () => {
  assert.deepEqual([1, 2, 5, 11, 21, 104, 411].map(moreModels), ['Ещё 1 модель', 'Ещё 2 модели', 'Ещё 5 моделей', 'Ещё 11 моделей', 'Ещё 21 модель', 'Ещё 104 модели', 'Ещё 411 моделей'].map(words => `${words}: начни вводить название`));
});
test('a second Enter does not turn the answers off when the chosen service has no model to press', () => {
  // The chosen model has left the list, and the others are behind the search.
  const parts = { chosen: 'api-1', keys: hub({ phase: 'model', selectedModel: null, model: 'old' }) };
  assert.deepEqual(rowsOf(open(parts), 'api-1').map(row => [row.kind, row.disabled]), [['model', true], ['more', true]]);
  assert.equal(startRow(state(parts), reachable(open(parts))).key, 'setup');
  // While one types, the first model found is the one that Enter takes.
  assert.equal(startRow(state(parts), reachable(open(parts, 'opus'))).key, 'claude:opus');
});
test('a model is found by the name its service knows it by, too', () => {
  const value = state({ keys: keyed() });
  value.providers['api-1'].models = [{ id: 'openai/gpt-5.1-mini', name: 'OpenAI: GPT-5.1 Mini' }];
  const found = query => modelList(value, { shown: {}, query, saving: false }).groups.map(group => group.id);
  assert.deepEqual([found('gpt-5.1-mini'), found('5.1 mini'), found('openai/')], [['api-1'], ['api-1'], ['api-1']]);
});
test('the spending of ChatGPT is named only while it answers', () => {
  assert.equal(kinds(open({ chosen: 'chatgpt' }), 'chatgpt').at(-1), 'usage');
  for (const chosen of ['claude', null]) assert.ok(!kinds(open({ chosen }), 'chatgpt').includes('usage'));
});
