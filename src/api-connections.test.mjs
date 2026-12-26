import test from 'node:test';
import assert from 'node:assert/strict';
import { asksTheService, chooseService, draftOf, fieldsOf, findModels, formats, formError, leavesHome, modelToAsk, newFields, readWindow, sameServer, serviceOf, stepOf, whereAndCost } from './api-connections.ts';

const plain = { also: '', group: 'Разработчики моделей', extra: null, key: true, page: 'https://example.com', typed: null };
const deepseek = { ...plain, id: 'deepseek', name: 'DeepSeek', address: 'https://api.deepseek.com' };
const gigachat = { ...plain, id: 'gigachat', name: 'GigaChat', address: 'https://api.giga.chat/v1' };
const azure = { ...plain, id: 'azure', name: 'Microsoft Azure', address: 'https://{}.openai.azure.com/openai/v1', extra: { label: 'Имя ресурса', hint: '' } };
const cloudflare = { ...plain, id: 'cloudflare', name: 'Cloudflare', address: 'https://api.cloudflare.com/client/v4/accounts/{}/ai/v1', extra: { label: 'Номер счёта', hint: '' } };
const ollama = { ...plain, id: 'ollama', name: 'Ollama', address: 'http://127.0.0.1:11434', key: false, page: null };
const custom = { ...plain, id: 'custom', name: 'Другой адрес', address: '', key: false, page: null };
const services = [ollama, gigachat, deepseek, azure, cloudflare, custom];
const PAID = 'ответы, итоги, сжатие длинного разговора, а при включённом переводе - каждая фраза. Чем длиннее разговор и привязанные чаты, тем дороже ответ.';
const filled = (service, change = {}) => ({ ...chooseService(newFields, service, null), ...change });

test('before anything is sent the form says where the conversation goes and what is paid for', () => {
  const words = (service, change) => whereAndCost(service, filled(service, change));
  assert.equal(words(deepseek), `Разговор и снимки экрана будут уходить на api.deepseek.com. Запросы платные: ${PAID}`);
  // It never gets the pictures.
  assert.equal(words(gigachat), `Разговор будет уходить на api.giga.chat. Запросы платные: ${PAID}`);
  assert.equal(words(ollama), 'Модель работает на твоём компьютере: разговор никуда не уходит.');
  // What is typed is a part of the address.
  assert.ok(words(azure, { extra: ' my-company ' }).startsWith('Разговор и снимки экрана будут уходить на my-company.openai.azure.com. Запросы платные:'));
  for (const extra of ['', '  ', 'два слова']) assert.ok(words(azure, { extra }).startsWith('Разговор и снимки экрана будут уходить в Microsoft Azure. Запросы платные:'), extra);
  assert.ok(words(cloudflare).startsWith('Разговор и снимки экрана будут уходить на api.cloudflare.com. Запросы платные:'));
});
test('an address of one\'s own is told by where it leads', () => {
  const words = address => whereAndCost(custom, filled(custom, { address }));
  for (const address of ['http://localhost:1234/v1', 'localhost:1234', '127.0.0.1', 'http://[::1]:8080', 'HTTP://LOCALHOST', '0.0.0.0:8000']) assert.equal(words(address), 'Модель работает на твоём компьютере: разговор никуда не уходит.', address);
  for (const address of ['http://192.168.1.5:8080/v1', '10.0.0.7', '172.16.0.1', '172.31.255.1', 'nas:11434', 'http://server.local', 'llm.lan', 'http://[fd00::1]:80', '169.254.3.4']) {
    assert.equal(words(address), 'Модель работает в местной сети: разговор не уходит в интернет.', address);
  }
  for (const [address, host] of [['https://ai.example.com/v1', 'ai.example.com'], ['ai.example.com', 'ai.example.com'], ['https://ai.example.com:8443', 'ai.example.com:8443'], ['172.32.0.1', '172.32.0.1'], ['http://10.example.com', '10.example.com'], ['8.8.8.8', '8.8.8.8']]) {
    assert.equal(words(address), `Разговор и снимки экрана будут уходить на ${host}. Запросы могут быть платными: ${PAID}`, address);
  }
  for (const address of ['', '   ', 'https://', 'два слова']) assert.equal(words(address), `Разговор и снимки экрана будут уходить на этот адрес. Запросы могут быть платными: ${PAID}`, address);
});
test('a model of the cloud of Ollama is not at home, though Ollama is', () => {
  assert.deepEqual(['gpt-oss:120b-cloud', 'glm-4.6:cloud', 'GLM-4.6:CLOUD '].map(leavesHome), [true, true, true]);
  assert.deepEqual(['llama3.2', 'cloud', 'my-cloud-model', ''].map(leavesHome), [false, false, false, false]);
});
test('another service takes its own name and nothing that was typed for the one before', () => {
  let fields = chooseService(newFields, deepseek, null);
  assert.deepEqual([fields.service, fields.name], ['deepseek', 'DeepSeek']);
  // A key of one service never goes to another.
  fields = chooseService({ ...fields, key: 'sk-secret', extra: 'part', address: 'https://a.example', format: 'ollama', window: '8000', model: 'chat' }, azure, deepseek);
  assert.deepEqual(fields, { ...newFields, service: 'azure', name: 'Microsoft Azure' });
  assert.equal(chooseService(fields, custom, azure).name, 'Своя модель');
  // A name of one's own stays.
  assert.equal(chooseService({ ...fields, name: 'Работа' }, deepseek, azure).name, 'Работа');
  assert.equal(chooseService({ ...fields, name: ' ' }, deepseek, azure).name, 'DeepSeek');
});
test('a change starts from what is kept, without the key', () => {
  const saved = { id: 3, code: 'api-3', service: 'custom', name: 'Дома', format: 'ollama', address: 'http://nas:11434', extra: '', model: 'llama', translationModel: null, window: 32000, keyed: true, about: '', page: false, near: true };
  assert.deepEqual(fieldsOf(saved), { service: 'custom', name: 'Дома', key: '', extra: '', address: 'http://nas:11434', format: 'ollama', window: '32000', model: 'llama' });
  assert.deepEqual([fieldsOf({ ...saved, window: null, model: null }).window, fieldsOf({ ...saved, window: null, model: null }).model], ['', '']);
  // A service that this version does not know is an address of one's own.
  assert.deepEqual([serviceOf(services, 'deepseek').id, serviceOf(services, 'later').id, serviceOf([], 'deepseek')], ['deepseek', 'custom', null]);
  // Only another key or another place is worth asking the service about: a new name is kept even while it is silent.
  const asks = change => asksTheService({ ...fieldsOf(saved), ...change }, saved);
  assert.deepEqual([asks({}), asks({ name: 'Другое' }), asks({ window: '64000' }), asks({ model: 'qwen' }), asks({ address: ' http://nas:11434 ' })], [false, false, false, false, false]);
  assert.deepEqual([asks({ key: 'new' }), asks({ address: 'http://nas:8080' }), asks({ format: 'openaiChat' }), asks({ format: '' }), asks({ extra: 'x' })], [true, true, true, true, true]);
  assert.equal(asksTheService(filled(deepseek), null), true);
});
test('the key that is kept is good only for its own server', () => {
  const saved = { service: 'custom', address: 'https://ai.example.com/v1', extra: '' };
  const same = address => sameServer(custom, filled(custom, { address }), saved);
  assert.deepEqual(['https://ai.example.com/v1', 'https://ai.example.com/other', 'ai.example.com'].map(same), [true, true, true]);
  assert.deepEqual(['https://ai.example.org/v1', 'https://ai.example.com:8443', '', 'http://ai.example.com'].map(same), [false, false, false, false]);
  const resource = { service: 'azure', address: 'https://one.openai.azure.com/openai/v1', extra: 'one' };
  assert.deepEqual(['one', 'two', ''].map(extra => sameServer(azure, filled(azure, { extra }), resource)), [true, false, false]);
});
test('the memory of a model is read the way people write it', () => {
  for (const [text, tokens] of [['', null], ['  ', null], ['8192', 8192], ['128 000', 128000], ['128\u00a0000', 128000], ['128,000', 128000], ['1.048.576', 1048576], ['128k', 128000], ['128K', 128000], ['128 к', 128000], ['32 тыс.', 32000], ['1m', 1000000], ['1,5 млн', 1500000], ['131_072', 131072], ['32000 токенов', 32000], ['1024', 1024]]) {
    assert.equal(readWindow(text), tokens, text);
  }
  for (const text of ['много', '-1', '0', '1023', '12,34', '1e6', '128kk', 'k', '99999999999999']) assert.equal(readWindow(text), undefined, text);
});
test('models are found by any words of their names', () => {
  const models = [{ id: 'deepseek/deepseek-chat-v3.1', name: 'DeepSeek: DeepSeek V3.1' }, { id: 'openai/gpt-5.1-mini', name: 'OpenAI: GPT-5.1 Mini' }, { id: 'gpt-5.1', name: 'gpt-5.1' }];
  const found = text => findModels(models, text).map(model => model.id);
  assert.deepEqual(found(''), models.map(model => model.id));
  assert.deepEqual(found('gpt'), ['openai/gpt-5.1-mini', 'gpt-5.1']);
  assert.deepEqual(found('MINI openai'), ['openai/gpt-5.1-mini']);
  assert.deepEqual(found('chat v3.1'), ['deepseek/deepseek-chat-v3.1']);
  assert.deepEqual(found('нет такой'), []);
});
test('what is typed is asked as it is, and a name from the list by its number', () => {
  const models = [{ id: 'deepseek/deepseek-chat-v3.1', name: 'DeepSeek: DeepSeek V3.1' }, { id: 'GPT', name: 'Two' }, { id: 'gpt', name: 'Two' }];
  assert.deepEqual([' deepseek/deepseek-chat-v3.1 ', 'DeepSeek/DeepSeek-Chat-V3.1', 'deepseek: deepseek v3.1'].map(text => modelToAsk(text, models)), Array(3).fill('deepseek/deepseek-chat-v3.1'));
  // The very same letters come first; what fits two of them is left as typed.
  assert.deepEqual(['gpt', 'GPT', 'Gpt', 'two', 'chat', ' own-model '].map(text => modelToAsk(text, models)), ['gpt', 'GPT', 'Gpt', 'two', 'chat', 'own-model']);
});
test('the app gets the place that the first step has found', () => {
  const fields = filled(custom, { name: ' Дома ', key: ' sk ', address: 'nas:8080', window: '128k', model: 'llama' });
  assert.deepEqual(draftOf(fields, null, null), { id: null, service: 'custom', name: ' Дома ', key: ' sk ', extra: '', address: 'nas:8080', format: null, window: 128000 });
  const place = { format: 'openaiChat', address: 'http://nas:8080/v1', near: true, models: [] };
  assert.deepEqual(draftOf(fields, { id: 7 }, place), { id: 7, service: 'custom', name: ' Дома ', key: ' sk ', extra: '', address: 'http://nas:8080/v1', format: 'openaiChat', window: 128000 });
  assert.deepEqual(draftOf({ ...fields, format: 'ollama', window: 'много' }, null, null).window, null);
});
test('an error brings back the step on which its field stands', () => {
  assert.deepEqual(['key', 'address', 'extra', 'format'].map(field => stepOf(field, 2)), [1, 1, 1, 1]);
  assert.deepEqual(['window', 'model'].map(field => stepOf(field, 1)), [2, 2]);
  assert.deepEqual([stepOf(null, 1), stepOf(null, 2)], [1, 2]);
});
test('whatever a command fails with is told in the form', () => {
  assert.deepEqual(formError({ field: 'key', text: 'Вставь ключ' }), { field: 'key', text: 'Вставь ключ' });
  assert.deepEqual(formError('Запрос не прошёл'), { field: null, text: 'Запрос не прошёл' });
  assert.deepEqual(formError(new Error('Сбой')), { field: null, text: 'Error: Сбой' });
  assert.deepEqual(formError(null), { field: null, text: 'null' });
});
test('seven formats are offered for an address of one\'s own', () => {
  // GigaChat gives access in a way of its own and only at its own address.
  assert.deepEqual(formats.map(([format]) => format), ['openaiChat', 'openaiResponses', 'anthropic', 'googleInteractions', 'googleGenerate', 'ollama', 'cohere']);
  assert.deepEqual(formats.map(([, title]) => title), ['OpenAI Chat Completions', 'OpenAI Responses', 'Anthropic Messages', 'Google Interactions', 'Google generateContent', 'Ollama', 'Cohere']);
});
