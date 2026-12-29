import React from 'react';
import ReactDOM from 'react-dom/client';
import { mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { App } from '../app';
import { AnswerWindow } from '../answer-window';
import { emptyState, type ApiCode, type ApiConnection, type AppState, type ChatInfo, type ExtraUsage, type LinkedChat, type Phase, type ModelOption, type ProviderId, type ProviderState, type RecognitionCard, type RoomInfo, type RoomPrep, type SpeechLanguage, type Subscription, type TranscriptEntry, type TranslationState, type TurboView, type UpdateView } from '../types';
import { connectionOf, isApi, serviceIds, serviceName } from '../provider-connection';
import { CUSTOM, formats, type ApiDraft, type ApiField, type ApiFormError, type ApiPlace, type ApiService } from '../api-connections';
import { savedModel } from '../model-choice';
import { fieldsOverLimit } from '../room-prep';
import { MAX_LINKED_CHATS } from '../linked-chats';
import '../styles.css';

if (!import.meta.env.DEV) throw new Error('The test harness is available only through the development server');
Object.defineProperty(window, 'isTauri', { value: true, configurable: true });
const style = document.createElement('style');
style.textContent = '.desktop-shell {height:calc(100dvh - 24px)}'; document.head.append(style);

type FixtureRoom = { info: RoomInfo; entries: TranscriptEntry[]; answer: AppState['answer']; language: SpeechLanguage; translate: boolean; prep: RoomPrep; chats: LinkedChat[] };
/** A stand-in for a screenshot: a screen of 1920×1080 with a window and lines of text. */
const lineWidths = [1100, 900, 1240, 640, 980, 1180, 720, 1040, 560];
const FIXTURE_SCREENSHOT = `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="1920" height="1080" viewBox="0 0 1920 1080"><rect width="1920" height="1080" fill="#20242c"/><rect x="160" y="120" width="1600" height="840" rx="18" fill="#f5f6f8"/><rect x="160" y="120" width="1600" height="72" rx="18" fill="#dde1e8"/>${lineWidths.map((width, line) => `<rect x="240" y="${260 + line * 70}" width="${width}" height="26" rx="13" fill="#9aa3b2"/>`).join('')}</svg>`)}`;
let state: AppState;
let rooms: FixtureRoom[];
let trashed: FixtureRoom[];
/** The chats of Claude Code and Codex on this computer. */
let computerChats: ChatInfo[] = [];
const authGenerations = { chatgpt: 0, antigravity: 0, claude: 0 };
const calls: { command: string; args: Record<string, unknown> }[] = [];
let serial = 0;
let failCommand: string | null = null;
let failTimes = 1;
const FAILED = 'Тест: операция не удалась. Данные сохранены.';
let failText = FAILED;
let answerDelay = 450;
// «Проверить сейчас» is under way.
const checking = new Set<ProviderId>();
// A state the checks put on a service by hand, over the one its card gives.
const forced = new Map<ProviderId, { phase: Phase; status: string }>();
/** The state of a service from its card, in the order of Link::phase in connection.rs. */
function phaseOf(id: ProviderId, provider: ProviderState): Phase {
  if (provider.authPending) return 'auth';
  if (checking.has(id)) return 'checking';
  if (!provider.connected) return 'signedOut';
  if (provider.extraUsage === 'on') return 'extraUsage';
  if ((id === 'chatgpt' || id === 'claude') && !provider.budgetConfirmed) return 'limits';
  return provider.models.some(model => model.id === provider.selectedModel) ? 'working' : 'model';
}
/** CHATGPT_LIMIT in providers.rs. */
const LIMIT_TEXT = 'Достигнут лимит подписки ChatGPT или лимит приложения в её настройках';
/** What paid_use_text in providers.rs says. */
const paidUse = (provider: ProviderState) => provider.overageSeen
  ? 'Запрос к Claude уже уходил в доплату. Выключи Extra usage в настройках Claude и поставь галочку «Доплата выключена»'
  : 'Включена доплата сверх подписки. Выключи Extra usage в настройках Claude и нажми «Проверить сейчас»';
// What the stand-in Claude Code answers to `get_usage` at each check of the connection.
let claudeExtraUsage: ExtraUsage = 'unknown';
// The answer settles the confirmation as the Claude client does: without a clear word an earlier "off" stands
// and an earlier "on" gives the checkbox back.
function hearExtraUsage(provider: ProviderState) {
  if (claudeExtraUsage !== 'unknown') { provider.extraUsage = claudeExtraUsage; provider.budgetConfirmed = claudeExtraUsage === 'off'; }
  else if (provider.extraUsage === 'on') provider.extraUsage = 'unknown';
}
/** One service of each kind from the table in services.rs. */
const plain = { also: '', extra: null, key: true, page: 'https://example.com/keys', typed: null };
const API_SERVICES: ApiService[] = [
  { ...plain, id: 'ollama', name: 'Ollama', group: 'На этом компьютере', address: 'http://127.0.0.1:11434', key: false, page: null },
  { ...plain, id: 'gigachat', name: 'GigaChat', also: 'Сбер', group: 'Российские', address: 'https://api.giga.chat/v1' },
  { ...plain, id: 'yandex', name: 'YandexGPT', also: 'Yandex AI Studio', group: 'Российские', address: 'https://ai.api.cloud.yandex.net/v1', extra: { label: 'Идентификатор каталога', hint: 'Стоит в консоли рядом с названием каталога, начинается с b1g' } },
  { ...plain, id: 'deepseek', name: 'DeepSeek', group: 'Разработчики моделей', address: 'https://api.deepseek.com' },
  { ...plain, id: 'openrouter', name: 'OpenRouter', group: 'Много моделей по одному ключу', address: 'https://openrouter.ai/api/v1' },
  { ...plain, id: 'azure', name: 'Microsoft Azure', also: 'Azure OpenAI', group: 'Много моделей по одному ключу', address: 'https://{}.openai.azure.com/openai/v1', extra: { label: 'Имя ресурса', hint: 'Начало адреса ресурса, до .openai.azure.com' }, typed: 'Имя развёртывания (deployment), как оно названо в Azure' },
  { ...plain, id: CUSTOM, name: 'Другой адрес', group: 'Другой адрес', address: '', key: false, page: null },
];
const apiModels = (service: string): ModelOption[] => service === 'azure' ? []
  : service === 'openrouter' ? Array.from({ length: 412 }, (_, index) => ({ id: `maker-${index % 9}/model-${index}`, name: `Maker ${index % 9}: Model ${index}` }))
  : service === 'ollama' ? [{ id: 'llama3.2:latest', name: 'llama3.2:latest' }, { id: 'gpt-oss:120b-cloud', name: 'gpt-oss:120b-cloud' }]
  : [{ id: 'deepseek-chat', name: 'DeepSeek V3.2' }, { id: 'deepseek-reasoner', name: 'DeepSeek V3.2 Thinking' }];
/** What the next command of the form comes to instead of its usual end. */
let apiRefusal: { command: string; error: ApiFormError } | null = null;
/** A new try of the form or its end: what goes on since before that is cancelled. */
let apiTry = 0;
const refuse = (field: ApiField | null, text: string): never => { throw { field, text } satisfies ApiFormError; };
/** `Desk::read` in api_connections.rs, as far as the checks of the window need it. */
function readDraft(draft: ApiDraft) {
  const saved = state.settings.connections.find(known => known.id === draft.id) ?? null;
  const service = API_SERVICES.find(service => service.id === (saved?.service ?? draft.service)) ?? refuse(null, 'Выбери сервис из списка');
  if (service.extra && !draft.extra.trim()) refuse('extra', 'Без этого поля сервис не ответит');
  if (service.id === CUSTOM && !draft.address.trim()) refuse('address', 'Вставь адрес');
  const address = service.id === CUSTOM ? draft.address.trim() : service.address.replace('{}', draft.extra.trim());
  if (!draft.key.trim() && saved?.keyed && new URL(address).origin !== new URL(saved.address).origin) refuse('key', 'Это другой сервер. Вставь ключ для него');
  if (!draft.key.trim() && !saved && service.key) refuse('key', 'Вставь ключ');
  return { saved, service, address };
}
/** What the window gets of a connection: `ConnectionView` in core.rs. */
function putConnection(connection: Omit<ApiConnection, 'code' | 'about' | 'page' | 'near'>) {
  const service = API_SERVICES.find(service => service.id === connection.service);
  const { host, hostname } = new URL(connection.address);
  const format = [...formats, ['gigachat', 'GigaChat']].find(([format]) => format === connection.format)![1];
  const code: ApiCode = `api-${connection.id}`;
  const view = { ...connection, code, about: [service?.name, format, host].filter(Boolean).join(', '), page: Boolean(service?.page), near: hostname === '127.0.0.1' };
  const place = state.settings.connections.findIndex(known => known.code === code);
  if (place < 0) state.settings.connections.push(view); else state.settings.connections[place] = view;
  // A name that the list does not have stays in it, as `own_models` in api.rs.
  const { model } = connection; const listed = apiModels(connection.service);
  const own = model === null || listed.some(({ id }) => id === model) ? [] : [{ id: model, name: model }];
  state.providers[code] = { ...structuredClone(emptyState.providers.antigravity), connected: true, models: [...listed, ...own], selectedModel: model };
  forced.delete(code);
  return code;
}
/** Turbo as the checks put it, before the talk and the card of recognition have their say. */
let turbo: TurboView | null = null;
const TURBO_SIZE = 2174828879;
/** The states that are worth a card in the main window: `stage` in turbo.rs. */
const TURBO_CARDS = ['offer', 'downloading', 'checking', 'checkingCard', 'downloadFailed', 'refused', 'starting', 'failed'];
const turboState = (state: Record<string, unknown>) => ({ card: TURBO_CARDS.includes(String(state.stage)), locked: false, ...state }) as TurboView;
const turboOffer = (saved: number, card = true) => turboState({ stage: 'offer', name: 'NVIDIA GeForce RTX 5060 Laptop GPU', saved, total: TURBO_SIZE, card });
const turboDownload = (saved: number) => turboState({ stage: 'downloading', saved, total: TURBO_SIZE, retrying: false });
/** `Card::offers_download` in recognition.rs. */
const offersDownload = (card: RecognitionCard | null, fresh: boolean) => card?.stage === 'offer' || card?.stage === 'downloadFailed' || fresh && card?.stage === 'startFailed' && card.remedy === 'downloadAgain';
/** `Known::rests` in turbo.rs. */
function turboRests({ stage }: TurboView) {
  const card = state.recognition;
  if (state.listening) return true;
  if (!card) return !state.audioReady;
  if (offersDownload(card, true)) return false;
  return !(['waiting', 'starting', 'working', 'off', 'failed'].includes(stage) && card.stage === 'startFailed');
}
/** `Backend::install_usual` in lib.rs. */
function installUsual(fresh: boolean) {
  const card = state.recognition;
  if (offersDownload(card, fresh)) state.recognition = { stage: 'downloading', saved: !fresh && card && 'saved' in card ? card.saved : 0, total: 486212372, retrying: false };
}
let generation = 0;
let menuRequestSequence = 0;
let deviceRefreshes = 0;
const searchDelays = new Map<string, number>();
const commandDelays = new Map<string, number>();
const authDelays = new Map<ProviderId, number>();
let lastApi = 0;
function reset() {
  state = { ...structuredClone(emptyState), limitText: LIMIT_TEXT }; rooms = []; trashed = []; computerChats = []; calls.length = 0; serial = 0; generation++; deviceRefreshes = 0;
  apiRefusal = null; apiTry++;
  searchDelays.clear(); commandDelays.clear(); authDelays.clear(); checking.clear(); forced.clear(); failCommand = null; claudeExtraUsage = 'unknown'; turbo = null;
  authGenerations.chatgpt++; authGenerations.antigravity++; authGenerations.claude++;
  state.audioReady = true; state.audioStatus = 'Тестовый звук · оборудование не используется';
  const initialMenuId = Number(new URLSearchParams(location.search).get('menuRequestId') ?? 0);
  Object.assign(state, { menuRequestId: Number.isSafeInteger(initialMenuId) && initialMenuId >= 0 ? initialMenuId : 0, hotkeyError: new URLSearchParams(location.search).get('hotkeyError') });
  menuRequestSequence = initialMenuId || 0;
  state.windowAppearanceApplied = true;
  state.platform = 'windows'; state.version = '0.9.1';
  state.settings.provider = 'antigravity';
  Object.assign(state.settings, { whisperHint: '', claudePath: 'claude.exe' });
  state.devices = { microphones: [{ id: 'test-mic', name: 'Тестовый микрофон' }], system: [{ id: 'test-system', name: 'Тестовый системный звук' }], defaultMicrophoneId: 'test-mic', defaultSystemId: 'test-system' };
  Object.assign(state.providers.antigravity, { connected: true, models: [{ id: 'fixture-model', name: 'Тестовая модель' }], selectedModel: 'fixture-model' });
}
reset();
function saveModel(id: ProviderId, modelId: string) {
  state.providers[id].selectedModel = modelId;
  if (isApi(id)) connectionOf(state.settings, id)!.model = modelId; else state.settings[`${id}Model`] = modelId;
}
function current() { const room = rooms.find(room => room.info.id === state.activeRoomId); if (!room) throw new Error('Комната не открыта'); return room; }
function sync() {
  state.rooms = rooms.map(room => ({ ...room.info, entryCount: room.entries.length }));
  for (const id of serviceIds(state.settings)) {
    const provider = state.providers[id]; const phase = phaseOf(id, provider);
    Object.assign(provider, forced.get(id) ?? { phase, status: phase === 'extraUsage' ? paidUse(provider) : '' });
  }
  // As Turbo::view in turbo.rs.
  state.turbo = turbo && { ...turbo, card: turbo.card && !state.listening && !state.recognition, locked: turbo.locked || turboRests(turbo) };
  if (state.activeRoomId) {
    const room = current(); state.roomTitle = room.info.title; state.roomSummary = room.info.summary;
    state.summaryStale = room.info.summaryStale; state.historyTotal = room.entries.length;
    state.transcript = room.entries.slice(-state.historyLimit); state.answer = room.answer;
    state.roomLanguage = room.language; state.roomTranslate = room.translate; state.roomPrep = structuredClone(room.prep); state.linkedChats = structuredClone(room.chats);
  } else {
    state.transcript = []; state.historyTotal = 0; state.roomTitle = ''; state.roomSummary = ''; state.summaryStale = false; state.answer = structuredClone(emptyState.answer); state.focusEntryId = null;
    state.roomLanguage = 'ru'; state.roomTranslate = false; state.translation = structuredClone(emptyState.translation);
    state.roomPrep = structuredClone(emptyState.roomPrep); state.linkedChats = [];
  }
}
async function publish() { sync(); await emit('app-state', structuredClone(state)); }
function create() {
  const now = new Date().toISOString();
  const room: FixtureRoom = { info: { id: `test-${++serial}`, title: 'Новая комната', pinned: false, createdAt: now, updatedAt: now, entryCount: 0, summary: '', summaryStale: false }, entries: [], answer: structuredClone(emptyState.answer), language: 'ru', translate: false, prep: structuredClone(emptyState.roomPrep), chats: [] };
  rooms.push(room); state.activeRoomId = room.info.id; state.historyLimit = 200; state.translation = structuredClone(emptyState.translation); Object.assign(state, { menuRequestId: 0 }); return room;
}
mockIPC(async (command, payload) => {
  const args = (payload ?? {}) as Record<string, unknown>;
  if (command === 'get_state') { sync(); return structuredClone(state); }
  // Like get_state, re-reading the device list is a background read and not an action of the user.
  if (command === 'refresh_devices') { deviceRefreshes++; await publish(); return null; }
  calls.push({ command, args: structuredClone(args) });
  if (command === failCommand) { if (--failTimes <= 0) failCommand = null; throw new Error(failText); }
  const thisTry = ['look_up_api', 'connect_api', 'cancel_api_check'].includes(command) ? ++apiTry : apiTry;
  const commandDelay = commandDelays.get(`${command}:${String(args.provider ?? '')}`) ?? 0;
  if (commandDelay && command !== 'refresh_models') await new Promise(resolve => setTimeout(resolve, commandDelay));
  switch (command) {
    case 'create_room': create(); break;
    case 'open_room': {
      state.activeRoomId = String(args.roomId); const room = current();
      const index = room.entries.findIndex(entry => entry.id === args.entryId);
      state.historyLimit = index >= 0 ? Math.max(200, room.entries.length - index) : 200;
      Object.assign(state, { focusEntryId: index >= 0 ? String(args.entryId) : null });
      break;
    }
    case 'rename_room': current().info.title = String(args.title); break;
    case 'pin_room': { const room = rooms.find(room => room.info.id === args.roomId); if (room) room.info.pinned = Boolean(args.pinned); break; }
    case 'trash_room': {
      if (state.listening || state.busy) throw new Error('Перед удалением останови расшифровку');
      const index = rooms.findIndex(room => room.info.id === args.roomId);
      if (index < 0) throw new Error('Комната не найдена');
      const room = rooms.splice(index, 1)[0]; trashed.push(room);
      state.trashRooms.push({ id: room.info.id, title: room.info.title, deletedAt: new Date().toISOString(), entryCount: room.entries.length });
      state.deletionNotice = room.info.id;
      if (state.activeRoomId === room.info.id) state.activeRoomId = null;
      break;
    }
    case 'restore_room': {
      if (state.listening || state.busy) throw new Error('Останови расшифровку перед восстановлением');
      const index = trashed.findIndex(room => room.info.id === args.roomId);
      if (index < 0) throw new Error('Комната не найдена в корзине');
      rooms.push(trashed.splice(index, 1)[0]);
      state.trashRooms = state.trashRooms.filter(room => room.id !== args.roomId);
      if (state.deletionNotice === args.roomId) state.deletionNotice = null;
      break;
    }
    case 'add_message': {
      const room = current(); const text = String(args.text);
      room.entries.push({ id: `${Date.now()}-${room.entries.length}`, source: 'user', text, at: new Date().toISOString() });
      if (room.info.title === 'Новая комната') room.info.title = text.slice(0, 60);
      if (room.info.summary) room.info.summaryStale = true;
      break;
    }
    case 'load_more_history': {
      const first = Math.max(0, state.historyTotal - state.historyLimit);
      const before = typeof args.before === 'number' ? Math.min(first, args.before) : first;
      state.historyLimit = Math.max(200, state.historyTotal - Math.max(0, before - 200)); break;
    }
    case 'start_listening': state.listening = true; break;
    case 'stop_listening': state.listening = false; break;
    case 'update_settings': {
      // As update_settings in lib.rs: who answers, the models and the window's look have commands of their own. A browser
      // check of this proves nothing about the backend; the Rust test the_choice_never_comes_from_the_settings_form does.
      const previous = state.settings;
      state.settings = { ...(args.settings as AppState['settings']), provider: previous.provider, onlyTranscription: previous.onlyTranscription, translationProvider: previous.translationProvider, connections: previous.connections, chatgptModel: previous.chatgptModel, antigravityModel: previous.antigravityModel, claudeModel: previous.claudeModel,
        chatgptTranslationModel: previous.chatgptTranslationModel, antigravityTranslationModel: previous.antigravityTranslationModel, claudeTranslationModel: previous.claudeTranslationModel,
        hideFromCapture: previous.hideFromCapture, windowOpacity: previous.windowOpacity, loneKeys: previous.loneKeys, answerOut: previous.answerOut };
      break;
    }
    case 'set_room_language':
    case 'set_room_translation':
    case 'continue_translation':
    case 'translate_missed': {
      if (args.roomId !== state.activeRoomId) throw new Error('Комната уже сменилась. Повтори действие в открытой комнате.');
      const room = current();
      if (command === 'set_room_language') room.language = args.language as SpeechLanguage;
      else if (command === 'set_room_translation') {
        room.translate = Boolean(args.translate);
        if (!room.translate) Object.assign(state.translation, { working: false, stopped: null, missedRunning: false, waiting: null });
      } else if (command === 'continue_translation') Object.assign(state.translation, { stopped: null, waiting: null });
      else if (!room.translate) throw new Error('Включи перевод в шапке комнаты');
      else Object.assign(state.translation, { stopped: null, missedRunning: true });
      break;
    }
    // As set_room_prep in lib.rs: it works during listening and answers, only in the open room.
    case 'set_room_prep': {
      if (args.roomId !== state.activeRoomId) throw new Error('Комната уже сменилась. Повтори действие в открытой комнате.');
      const prep = args.prep as RoomPrep;
      if (fieldsOverLimit(prep).length) throw new Error('Тест: подготовка длиннее предела');
      current().prep = structuredClone(prep);
      break;
    }
    case 'list_chats': return structuredClone(computerChats);
    // As link_chat and unlink_chat in lib.rs: like the preparation, they work during listening and answers.
    case 'link_chat':
    case 'unlink_chat': {
      if (args.roomId !== state.activeRoomId) throw new Error('Комната уже сменилась. Повтори действие в открытой комнате.');
      const room = current(); const same = (chat: ChatInfo | LinkedChat) => chat.program === args.program && chat.id === args.id;
      if (command === 'unlink_chat') { room.chats = room.chats.filter(chat => !same(chat)); break; }
      const chat = computerChats.find(same);
      if (!chat) throw new Error('Этого чата больше нет на компьютере. Закрой список и открой его заново.');
      if (room.chats.some(same)) break;
      if (room.chats.length >= MAX_LINKED_CHATS) throw new Error('К комнате можно привязать до 5 чатов. Отвяжи лишний и попробуй ещё раз.');
      room.chats.push({ program: chat.program, id: chat.id, title: chat.title, project: chat.project, state: 'ready', bytes: 20_000, beginningLost: false, room: 20_000 });
      break;
    }
    // As create_room_like in lib.rs: the rules of a room change, then a room with the same preparation, chats and language.
    case 'create_room_like': {
      if (state.listening || state.busy) throw new Error('Останови расшифровку и дождись окончания запроса');
      if (args.roomId !== state.activeRoomId) throw new Error('Комната уже сменилась. Повтори действие в открытой комнате.');
      const source = current(); const room = create();
      room.prep = structuredClone(source.prep); room.chats = structuredClone(source.chats); room.language = source.language;
      break;
    }
    case 'select_translation_model': {
      const id = args.provider as ProviderId; const modelId = args.modelId === null ? null : String(args.modelId);
      if (modelId !== null && !state.providers[id].models.some(model => model.id === modelId)) throw new Error('Модель отсутствует в каталоге. Обнови список моделей.');
      if (isApi(id)) connectionOf(state.settings, id)!.translationModel = modelId; else state.settings[`${id}TranslationModel`] = modelId;
      break;
    }
    // As choose_translator in lib.rs: who answers stays, and an answer on its way does not mind. A stop of the one before is lifted.
    case 'choose_translator': {
      const id = args.provider as ProviderId | null;
      if (id !== null && !serviceIds(state.settings).includes(id)) throw new Error('Этого подключения больше нет');
      state.settings.translationProvider = id;
      Object.assign(state.translation, { stopped: null, waiting: null });
      break;
    }
    case 'update_window_appearance':
      state.settings.hideFromCapture = Boolean(args.hideFromCapture);
      state.settings.windowOpacity = Number(args.windowOpacity);
      state.windowAppearanceApplied = true;
      break;
    case 'set_answer_out': state.settings.answerOut = Boolean(args.out); break;
    case 'set_lone_keys': state.settings.loneKeys = Boolean(args.enabled); break;
    case 'show_models': break;
    case 'select_model': {
      const id = args.provider as ProviderId; const modelId = String(args.modelId);
      if (!state.providers[id].models.some(model => model.id === modelId)) throw new Error('Модель отсутствует в тестовом каталоге');
      saveModel(id, modelId);
      break;
    }
    // As choose_service in lib.rs: a model of the list or the saved one, together with the service.
    case 'choose_service': {
      const id = args.provider as ProviderId | null; const modelId = args.modelId as string | null;
      if (state.busy) throw new Error('Дождись ответа или отмени его');
      if (id !== null && modelId !== null) {
        const known = savedModel(state.settings, id) === modelId || state.providers[id].models.some(model => model.id === modelId);
        if (!known) throw new Error('Модель отсутствует в каталоге. Обнови список моделей.');
        saveModel(id, modelId);
      }
      if (id !== null) state.settings.provider = id;
      state.settings.onlyTranscription = id === null;
      break;
    }
    case 'connect_chatgpt':
    case 'connect_provider': {
      const id = command === 'connect_chatgpt' ? 'chatgpt' : args.provider as 'antigravity' | 'claude';
      const provider = state.providers[id]; const epoch = ++authGenerations[id];
      provider.authPending = true; forced.delete(id);
      setTimeout(() => {
        if (authGenerations[id] !== epoch) return;
        const names = { chatgpt: 'ChatGPT тест', antigravity: 'Antigravity тест', claude: 'Claude тест' };
        Object.assign(provider, { connected: true, authPending: false, budgetConfirmed: false, models: [{ id: `${id}-test`, name: names[id] }], selectedModel: `${id}-test` });
        if (id === 'chatgpt') provider.registered = true;
        // As choose_after_login in lib.rs.
        if (state.settings.onlyTranscription && state.settings.translationProvider !== id) Object.assign(state.settings, { provider: id, onlyTranscription: false });
        if (id === 'claude') { provider.extraUsage = 'unknown'; provider.overageSeen = false; hearExtraUsage(provider); }
        void publish();
      }, authDelays.get(id) ?? 120);
      break;
    }
    // The registration stays: the next sign-in is for the same account.
    case 'sign_out_chatgpt':
      forced.delete('chatgpt');
      Object.assign(state.providers.chatgpt, { connected: false, models: [], selectedModel: null, budgetConfirmed: false });
      break;
    case 'show_services': break;
    case 'cancel_provider_login': {
      const id = args.provider as 'chatgpt' | 'antigravity' | 'claude'; authGenerations[id]++;
      state.providers[id].authPending = false;
      break;
    }
    case 'confirm_budget': state.providers.chatgpt.budgetConfirmed = true; break;
    case 'confirm_claude_subscription':
      if (state.providers.claude.extraUsage === 'on' && !state.providers.claude.overageSeen) throw new Error(paidUse(state.providers.claude));
      Object.assign(state.providers.claude, { budgetConfirmed: true, extraUsage: 'unknown', overageSeen: false }); break;
    // As the commands in api_connections.rs.
    case 'api_services': return structuredClone(API_SERVICES);
    case 'open_api_page': break;
    case 'cancel_api_check': return null;
    case 'look_up_api':
    case 'connect_api': {
      const draft = args.draft as ApiDraft;
      if (thisTry !== apiTry) refuse(null, 'Запрос отменён');
      const { saved, service, address } = readDraft(draft);
      if (apiRefusal?.command === command) { const { field, text } = apiRefusal.error; apiRefusal = null; refuse(field, text); }
      const format = draft.format ?? (service.id === 'ollama' ? 'ollama' : service.id === 'gigachat' ? 'gigachat' : 'openaiChat');
      if (command === 'look_up_api') return { format, address, near: new URL(address).hostname === '127.0.0.1', models: apiModels(service.id) } satisfies ApiPlace;
      const model = String(args.model).trim();
      if (!model) refuse('model', 'Выбери модель или впиши её имя');
      const others = serviceIds(state.settings).filter(id => id !== `api-${saved?.id}`).map(id => serviceName(state.settings, id));
      let name = draft.name.trim() || service.name;
      for (let number = 2; others.includes(name); number++) name = `${draft.name.trim() || service.name} ${number}`;
      const code = putConnection({ ...(saved ?? { id: ++lastApi, translationModel: null }), service: service.id, name, format, address, extra: draft.extra.trim(), model,
        window: draft.window, keyed: Boolean(draft.key.trim()) || (saved?.keyed ?? false) });
      if (!saved && state.settings.onlyTranscription) Object.assign(state.settings, { provider: code, onlyTranscription: false });
      await publish();
      return code;
    }
    case 'disconnect_api': {
      const id = args.provider as ApiCode;
      state.settings.connections = state.settings.connections.filter(connection => connection.code !== id);
      delete state.providers[id]; forced.delete(id);
      if (state.settings.provider === id) Object.assign(state.settings, { provider: 'chatgpt', onlyTranscription: true });
      if (state.settings.translationProvider === id) state.settings.translationProvider = 'nobody';
      break;
    }
    case 'open_provider_usage': break;
    case 'refresh_models': {
      const id = args.provider as ProviderId;
      const provider = state.providers[id];
      checking.add(id); forced.delete(id); await publish();
      if (commandDelay) await new Promise(resolve => setTimeout(resolve, commandDelay));
      if (id === 'claude' && provider.connected) hearExtraUsage(provider);
      checking.delete(id);
      break;
    }
    // As the commands of recognition in lib.rs: the card changes at once, the rest comes later through `recognition`.
    case 'install_recognition':
      // The person has chosen between the two models: Turbo is not offered right after that.
      if (state.recognition?.stage === 'offer' && turbo && ['offer', 'downloadFailed', 'refused'].includes(turbo.stage)) turbo = { ...turbo, card: false };
      installUsual(Boolean(args.fresh)); break;
    case 'cancel_recognition_install':
      if (turbo?.stage === 'queued') turbo = turboOffer(turbo.saved);
      if (state.recognition?.stage === 'downloading') state.recognition = { stage: 'offer', unopened: false, manual: false, saved: state.recognition.saved, total: state.recognition.total };
      break;
    case 'retry_recognition': state.recognition = { stage: 'starting' }; break;
    // As Turbo::press in turbo.rs, with what the app does next.
    case 'turbo_action': {
      const saved = turbo && 'saved' in turbo ? turbo.saved : 0;
      function download() {
        if (!offersDownload(state.recognition, true)) { turbo = turboDownload(saved); return; }
        turbo = turboState({ stage: 'queued', saved, total: TURBO_SIZE }); installUsual(!offersDownload(state.recognition, false));
      }
      switch (args.action) {
        case 'install': case 'downloadAgain': download(); break;
        case 'cancel': turbo = turboOffer(saved); break;
        case 'dismiss': turbo = turbo && { ...turbo, card: false }; break;
        case 'retry': if (turbo?.stage === 'failed') turbo = turboState({ stage: 'starting' }); else download(); break;
        case 'switchOn': turbo = turboState({ stage: 'starting' }); break;
        case 'switchOff': turbo = turboState({ stage: 'off' }); break;
        case 'remove': turbo = turboOffer(0, false); break;
        default: throw new Error(`Unknown button of Turbo: ${String(args.action)}`);
      }
      break;
    }
    // As Updates::press in update.rs, with what the app does next.
    case 'update_action': {
      const { update } = state; const { byHand } = update;
      const newer = 'version' in update ? { version: update.version, bytes: update.bytes, byHand } : null;
      switch (args.action) {
        case 'check': state.update = { stage: 'checking', byHand }; break;
        case 'install': if (newer && !byHand) state.update = update.stage === 'notInstalled' ? { ...newer, stage: 'ready' } : { ...newer, stage: 'downloading', saved: 0, retrying: false }; break;
        case 'cancel': if (newer) state.update = { ...newer, stage: 'offer' }; break;
        case 'restart': case 'news': break;
        default: throw new Error(`Unknown button of the update: ${String(args.action)}`);
      }
      break;
    }
    case 'open_nvidia_license':
    case 'open_journal_folder': break;
    case 'dismiss_error': state.error = null; break;
    case 'search_rooms': {
      const query = String(args.query).toLocaleLowerCase('ru').trim();
      const words = query.split(/\s+/).filter(Boolean);
      const snapshot = structuredClone(rooms.filter(room => words.every(word => `${room.info.title} ${room.info.summary} ${room.entries.map(e => e.text).join(' ')}`.toLocaleLowerCase('ru').includes(word)))
        .map(room => { const entry = room.entries.find(e => words.some(word => e.text.toLocaleLowerCase('ru').includes(word))); return { room: room.info, snippet: entry?.text ?? room.info.summary.slice(0, 220), entryId: entry?.id ?? null }; }));
      const wait = searchDelays.get(query) ?? 5; await new Promise(resolve => setTimeout(resolve, wait));
      return snapshot;
    }
    case 'recover_room': {
      const room = create(); room.info.title = 'Восстановленная тестовая комната';
      room.entries.push({ id: 'recovered-1', source: 'user', text: 'История из резервной копии.', at: new Date().toISOString() });
      Object.assign(state, { roomRecoveries: [], recoveryNotice: 'Комната восстановлена. Повреждённый файл сохранён: test-room.corrupt. Несохранённый текст сохранён: test-room.unsaved.' });
      break;
    }
    case 'export_room': return `# ${current().info.title}\n\n${current().info.summary}\n\n${current().entries.map(e => e.text).join('\n\n')}`;
    case 'read_screenshot':
      if (args.image === 'missing.png') throw new Error('Снимок экрана не найден: missing.png');
      return FIXTURE_SCREENSHOT;
    case 'request_answer':
    case 'summarize_room': {
      state.busy = true; state.summaryBusy = command === 'summarize_room';
      state.contextStatus = state.summaryBusy ? 'Подвожу итог комнаты…' : 'Собираю реплики для ответа…';
      const turn = ++generation; const room = current();
      const model = state.providers[state.settings.provider].selectedModel ?? 'fixture-model';
      if (!state.summaryBusy) room.answer = { ...structuredClone(emptyState.answer), streaming: true, model };
      setTimeout(() => {
        if (turn !== generation) return;
        if (command === 'summarize_room') { room.info.summary = '## Итог\n\nРешили **сохранять историю**.\n\n- Проверить перезапуск\n- Открыть старую комнату\n\n```rust\nfn main() { println!("История сохранена"); }\n```\n\n| Проверка | Статус |\n| --- | --- |\n| Комнаты | Готово |'; room.info.summaryStale = false; }
        else { room.answer = { text: 'Комнаты разделяют **контекст разговоров**.\n\n```rust\nlet room = "example";\n```', model, streaming: false, firstTokenMs: 100, totalMs: 400 }; room.entries.push({ id: `${Date.now()}`, source: 'assistant', text: room.answer.text, at: new Date().toISOString() }); }
        state.busy = false; state.summaryBusy = false; state.contextStatus = ''; void publish();
      }, answerDelay);
      break;
    }
    case 'cancel_answer': generation++; state.busy = false; state.summaryBusy = false; if (state.activeRoomId) current().answer.streaming = false; break;
    default: throw new Error(`Unimplemented test command: ${command}`);
  }
  await publish(); return null;
}, { shouldMockEvents: true });
Object.defineProperty(window, '__SOBESEDNIK_TEST__', { value: {
  inspect: () => structuredClone({ state, rooms, trashed, calls, deviceRefreshes }),
  reset: async () => { reset(); await publish(); },
  failNext: (command: string, text = FAILED, times = 1) => { failCommand = command; failText = text; failTimes = times; },
  putChats: (chats: ChatInfo[]) => { computerChats = chats; },
  // What the app reports about a chat of the open room: it is read, it is gone, how much of it goes to the model.
  chatState: async (id: string, partial: Partial<LinkedChat>) => {
    const chat = current().chats.find(chat => chat.id === id);
    if (!chat) throw new Error(`Чат не привязан: ${id}`);
    Object.assign(chat, partial); await publish();
  },
  hotkeyMenu: async () => { Object.assign(state, { menuRequestId: ++menuRequestSequence }); await publish(); },
  // The window with the answer has asked for the models.
  modelsRequest: async () => { state.modelsRequestId = ++menuRequestSequence; await publish(); },
  // Ctrl or Alt in another program has opened that window.
  answerOut: async (out: boolean) => { state.settings.answerOut = out; await publish(); },
  // `leftOut`: what of the room its model did not see.
  putAnswer: async (text: string, leftOut?: string) => { current().answer = { ...structuredClone(emptyState.answer), text, model: 'fixture-model', leftOut }; await publish(); },
  hotkeyNewRoom: async () => {
    if (state.listening || state.busy) state.error = 'Останови расшифровку и дождись окончания запроса';
    else { create(); Object.assign(state, { focusEntryId: null }); }
    await publish();
  },
  /** A connection by a key, as if it had been made before. */
  putConnection: async (service: string, change: Partial<ApiConnection> = {}) => {
    const known = API_SERVICES.find(known => known.id === service)!;
    const code = putConnection({ id: ++lastApi, service, name: known.name, format: service === 'ollama' ? 'ollama' : 'openaiChat', address: known.address, extra: '', model: apiModels(service)[0]?.id ?? 'model', translationModel: null, window: null, keyed: known.key, ...change });
    await publish(); return code;
  },
  /** What the next command of the form is refused with, and at which field. */
  refuseApi: (command: 'look_up_api' | 'connect_api', field: ApiField | null, text: string) => { apiRefusal = { command, error: { field, text } }; },
  setProviderUnavailable: async () => {
    state.providers[state.settings.provider] = structuredClone(emptyState.providers.chatgpt);
    await publish();
  },
  /** What the app says of recognition. null: it works, and it is the turn of Turbo that was asked for. */
  recognition: async (card: RecognitionCard | null) => {
    state.recognition = card; state.audioReady = card === null;
    if (!card && turbo?.stage === 'queued') turbo = turboDownload(turbo.saved);
    await publish();
  },
  /** What the app says of Turbo. null: nothing. */
  turbo: async (view: Record<string, unknown> | null) => { turbo = view && turboState(view); await publish(); },
  /** What the app knows of a newer version. */
  update: async (view: UpdateView) => { state.update = view; await publish(); },
  platform: async (platform: AppState['platform']) => { state.platform = platform; await publish(); },
  clearAudioSources: async () => {
    state.settings.micEnabled = false; state.settings.systemEnabled = false;
    await publish();
  },
  // What Ctrl+Alt+S adds to the open room.
  screenshot: async (image = 'fixture-screenshot.png') => {
    current().entries.push({ id: `shot-${current().entries.length}`, source: 'screenshot', text: 'Снимок экрана', at: new Date().toISOString(), image });
    await publish();
  },
  // A transcribed phrase from either source, optionally at a given time and in a given language.
  // In a room that translates it waits for its translation. `above`: how many of the last entries began after it.
  speech: async (source: 'microphone' | 'system', text: string, at?: string, language?: 'ru' | 'en', above = 0) => {
    const room = current();
    room.entries.splice(room.entries.length - above, 0, { id: `speech-${room.entries.length}`, source, text, at: at ?? new Date().toISOString(),
      ...(language ? { language } : {}), ...(language && room.translate ? { awaitingTranslation: true } : {}) });
    await publish();
  },
  // How translation goes in the open room, as the app reports it.
  translationState: async (partial: Partial<TranslationState>) => { Object.assign(state.translation, partial); await publish(); },
  // What the app says about background compression: it runs, or why it stopped. null: nothing to say.
  compactionState: async (text: string | null) => { state.compaction = text; await publish(); },
  // The translation of a phrase arrives.
  translateEntry: async (entryId: string, text: string) => {
    const entry = current().entries.find(entry => entry.id === entryId);
    if (!entry) throw new Error(`Фраза не найдена: ${entryId}`);
    entry.translation = text; delete entry.awaitingTranslation;
    await publish();
  },
  // What the app reports while listening: the device of each source, or what it waits for.
  audioRoutes: async (microphone: string | null, system: string | null, skippedMicrophone: string | null = null) => {
    Object.assign(state, { microphoneStatus: microphone, systemOutputStatus: system });
    state.devices.skippedMicrophone = skippedMicrophone;
    await publish();
  },
  delaySearch: (query: string, milliseconds: number) => { searchDelays.set(query.toLocaleLowerCase('ru'), milliseconds); },
  delayCommand: (command: string, provider: ProviderId | '', milliseconds: number) => { commandDelays.set(`${command}:${provider}`, milliseconds); },
  delayAnswer: (milliseconds: number) => { answerDelay = milliseconds; },
  delayAuth: (provider: ProviderId, milliseconds: number) => { authDelays.set(provider, milliseconds); },
  reportClaudeExtraUsage: (value: ExtraUsage) => { claudeExtraUsage = value; },
  // A state no card gives by itself: a silent service, a program that is not found.
  forcePhase: async (provider: ProviderId, phase: Phase, status = '') => { forced.set(provider, { phase, status }); await publish(); },
  // The very first launch: only transcription, and no service has been signed in to.
  firstRun: async () => { state.providers = structuredClone(emptyState.providers); Object.assign(state.settings, { provider: emptyState.settings.provider, onlyTranscription: true }); await publish(); },
  chooseNobody: async () => { state.settings.onlyTranscription = true; await publish(); },
  disconnectProviders: async () => { state.providers = structuredClone(emptyState.providers); forced.clear(); await publish(); },
  /** `first`: the service puts its new model before the others. */
  addModel: async (provider: ProviderId, id: string, name: string, first = false) => { state.providers[provider].models[first ? 'unshift' : 'push']({ id, name }); await publish(); },
  // The service no longer has the model: as in the app, no other one is put in its place.
  removeModel: async (provider: ProviderId, id: string) => {
    const card = state.providers[provider];
    card.models = card.models.filter(model => model.id !== id);
    if (card.selectedModel === id) card.selectedModel = null;
    await publish();
  },
  readyProviders: async () => {
    const names = { chatgpt: 'GPT — пример', antigravity: 'Gemini — пример', claude: 'Claude — пример' };
    for (const id of ['chatgpt', 'antigravity', 'claude'] as Subscription[]) {
      state.providers[id] = { ...structuredClone(emptyState.providers[id]), connected: true, budgetConfirmed: id !== 'antigravity', registered: id === 'chatgpt', selectedModel: `${id}-example`, models: [{ id: `${id}-example`, name: names[id] }, { id: `${id}-example-fast`, name: `${names[id]} · быстро` }] };
    }
    await publish();
  },
  setSummary: async (text: string) => { current().info.summary = text; await publish(); },
  previewWithoutTimings: async () => { current().answer.firstTokenMs = null; current().answer.totalMs = null; await publish(); },
  audioTick: async (microphone: number | null, system: number | null, text?: string) => {
    state.levels = { microphone, system };
    if (text) current().entries.push({ id: `speech-${current().entries.length}`, source: 'system', text, at: new Date().toISOString() });
    await publish();
  },
  seedRecovery: async () => {
    reset();
    Object.assign(state, { roomRecoveries: [{ id: 'damaged-room', primaryError: 'Повреждён тестовый файл комнаты.', backup: { id: 'damaged-room', title: 'Комната из резервной копии', pinned: false, createdAt: new Date().toISOString(), updatedAt: new Date().toISOString(), entryCount: 1, summary: '', summaryStale: false }, backupError: null, available: true }] });
    await publish();
  },
  seedLong: async (count = 450) => {
    reset(); const room = create(); room.info.title = 'Длинная тестовая комната';
    room.entries = Array.from({ length: count }, (_, index) => ({ id: `${index + 1}`, source: index % 4 === 0 ? 'assistant' : 'user', text: `Запись ${index + 1}. Контрольный факт: ${index === 4 ? 'АЛЬФА-731' : 'история сохраняется целиком'}.`, at: new Date(1800000000000 + index * 1000).toISOString() }));
    await publish();
  }
} });
// The window with the answer has a page of its own: answer.html.
const answerWindow = new URLSearchParams(location.search).get('window') === 'answer';
// Nothing else is on it, so the strip that names the test stand goes away.
if (answerWindow) { document.documentElement.className = 'answer-page'; document.getElementById('root')!.previousElementSibling?.remove(); }
ReactDOM.createRoot(document.getElementById('root')!).render(<React.StrictMode>{answerWindow ? <AnswerWindow /> : <App />}</React.StrictMode>);
