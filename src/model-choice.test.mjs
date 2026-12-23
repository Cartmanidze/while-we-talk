import test from 'node:test';
import assert from 'node:assert/strict';
import { answerSetup, buttonLabel, keepShown, modelList, reachable, startRow, summarySetup } from './model-choice.ts';

const capital = word => word[0].toUpperCase() + word.slice(1);
const catalogs = { claude: ['sonnet', 'opus', 'haiku'], chatgpt: ['astra', 'luna'], antigravity: ['flash'] };
/** All three services work and Claude answers, unless `parts` say otherwise. `chosen: null`: «Никто». `saved`: the model of Claude in the settings. */
function state({ chosen = 'claude', saved = 'sonnet', busy = false, ...cards } = {}) {
  const providers = Object.fromEntries(Object.entries(catalogs).map(([id, catalog]) => {
    const { models = catalog, ...card } = cards[id] ?? {};
    return [id, { phase: 'working', loading: false, authPending: false, selectedModel: models[0] ?? null, ...card, models: models.map(model => ({ id: model, name: capital(model) })) }];
  }));
  return { busy, summaryBusy: false, providers, settings: { provider: chosen ?? 'claude', onlyTranscription: chosen === null, claudeModel: saved, chatgptModel: 'astra', antigravityModel: 'flash' } };
}
/** The list that has just been opened. */
const open = (parts, query = '', saving = false) => modelList(state(parts), { shown: {}, query, saving });
const label = parts => { const { text, hint, retrying } = buttonLabel(state(parts)); return [text, hint, retrying]; };
const rowsOf = (list, id) => list.groups.find(group => group.id === id)?.rows ?? [];
const kinds = (list, id) => rowsOf(list, id).map(row => row.kind);
const names = (list, id) => rowsOf(list, id).filter(row => row.kind === 'model').map(row => row.name);
const marked = list => [list.nobody, ...list.groups.flatMap(group => group.rows)].filter(row => row?.selected).map(row => row.key);
const many = count => Array.from({ length: count }, (_, index) => `model-${index}`);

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
test('the spending of ChatGPT is named only while it answers', () => {
  assert.equal(kinds(open({ chosen: 'chatgpt' }), 'chatgpt').at(-1), 'usage');
  for (const chosen of ['claude', null]) assert.ok(!kinds(open({ chosen }), 'chatgpt').includes('usage'));
});
