import test from 'node:test';
import assert from 'node:assert/strict';
import * as ui from './ui-state.ts';
function state() {
  return { activeRoomId: 'room-a', historyTotal: 1, summaryBusy: false, audioReady: true, listening: false, busy: false,
    settings: { provider: 'chatgpt', micEnabled: true, systemEnabled: false },
    devices: { microphones: [{ id: 'mic' }], system: [] },
    transcript: [{ source: 'user', text: 'Вопрос' }],
    answer: { text: '' },
    providers: { chatgpt: { phase: 'working', connected: true }, antigravity: { phase: 'checking', connected: false } },
  };
}
test('an answer and a summary wait for the person where the service does', () => {
  const s = state();
  for (const phase of ['limits', 'extraUsage', 'model', 'auth', 'signedOut', 'missing', 'unsuitable']) {
    s.providers.chatgpt.phase = phase;
    assert.equal(ui.canRequestAnswer(s), false, phase);
    assert.equal(ui.canSummarizeRoom(s), false, phase);
  }
});
test('an answer may be asked of a service that is still checked or silent: the app tries it at once', () => {
  const s = state();
  for (const phase of ['working', 'checking', 'unavailable']) {
    s.providers.chatgpt.phase = phase;
    assert.equal(ui.canRequestAnswer(s), true, phase);
    assert.equal(ui.canSummarizeRoom(s), true, phase);
  }
});
test('listening may start while an answer streams but not during a summary or a change', () => {
  const s = (more) => ({ ...state(), ...more });
  assert.equal(ui.canStartListening(s({ busy: true, answer: { text: '', streaming: true } })), true);
  assert.equal(ui.canStartListening(s({ busy: true, summaryBusy: true, answer: { text: '', streaming: false } })), false);
  assert.equal(ui.canStartListening(s({ busy: true, answer: { text: '', streaming: false } })), false);
});
test('with only transcription nothing is asked of a model, however well it works, and listening goes on', () => {
  const s = state();
  s.settings.onlyTranscription = true;
  for (const ask of ['providerAvailable', 'canRequestAnswer', 'canSummarizeRoom']) assert.equal(ui[ask](s), false, ask);
  assert.equal(ui.canStartListening(s), true);
});
test('listening stays local and does not require a connected model', () => {
  const s = state();
  s.providers.chatgpt = { phase: 'signedOut', connected: false };
  assert.equal(ui.canStartListening(s), true);
  s.devices.microphones = [];
  assert.equal(ui.canStartListening(s), false);
});
test('only the state of the chosen service counts', () => {
  const s = state();
  s.settings.provider = 'antigravity';
  s.providers.chatgpt.phase = 'signedOut';
  assert.equal(ui.canRequestAnswer(s), true);
  s.busy = true;
  assert.equal(ui.canRequestAnswer(s), false);
});
test('opening the app without a room cannot start capture or request a model', () => {
  const s = state();
  s.activeRoomId = null;
  assert.equal(ui.canStartListening(s), false);
  assert.equal(ui.canRequestAnswer(s), false);
});
test('on Windows listening can start while a device is away; elsewhere a device is required', () => {
  const s = state();
  s.platform = 'windows';
  s.settings.micEnabled = false;
  s.settings.systemEnabled = true;
  s.settings.systemDeviceId = null;
  s.devices.system = [];
  assert.equal(ui.canStartListening(s), true);
  // A chosen device that is not connected is waited for, so the start is allowed too.
  s.settings.systemDeviceId = 'headphones-left-at-home';
  assert.equal(ui.canStartListening(s), true);
  s.settings.systemEnabled = false;
  s.settings.micEnabled = true;
  s.devices.microphones = [];
  assert.equal(ui.canStartListening(s), true);
  s.settings.micEnabled = false;
  assert.equal(ui.canStartListening(s), false);
  s.platform = 'linux';
  s.settings.systemEnabled = true;
  assert.equal(ui.canStartListening(s), false);
  s.devices.system = [{ id: 'monitor' }];
  assert.equal(ui.canStartListening(s), true);
});
function windows() {
  const s = state();
  s.platform = 'windows';
  s.settings.micEnabled = true;
  s.settings.systemEnabled = true;
  s.settings.micDeviceId = null;
  s.settings.systemDeviceId = null;
  s.devices = { microphones: [{ id: 'laptop', name: 'Микрофон ноутбука' }, { id: 'headset', name: 'Гарнитура' }], system: [{ id: 'speakers', name: 'Динамики' }, { id: 'headphones', name: 'Наушники' }],
    defaultMicrophoneId: 'laptop', defaultSystemId: 'headphones', skippedMicrophone: null };
  return s;
}
test('the automatic choice names the device it uses right now', () => {
  const s = windows();
  assert.equal(ui.automaticLabel(s, 'system'), 'Автоматически · Наушники');
  assert.equal(ui.automaticLabel(s, 'microphone'), 'Автоматически · Микрофон ноутбука');
  s.devices.defaultSystemId = null;
  assert.equal(ui.automaticLabel(s, 'system'), 'Автоматически');
  s.platform = 'linux';
  assert.equal(ui.automaticLabel(s, 'microphone'), 'Устройство по умолчанию');
  s.devices.microphones = [];
  assert.equal(ui.automaticLabel(s, 'microphone'), 'Нет доступных устройств');
});
test('while listening each source shows the device it listens to or waits for', () => {
  const s = windows();
  s.listening = true;
  s.microphoneStatus = 'Микрофон ноутбука';
  s.systemOutputStatus = 'Жду устройство «Наушники»';
  assert.equal(ui.sourceNote(s, 'microphone'), 'Сейчас: Микрофон ноутбука');
  assert.equal(ui.sourceNote(s, 'system'), 'Жду устройство «Наушники»');
  s.settings.systemEnabled = false;
  assert.equal(ui.sourceNote(s, 'system'), null);
});
test('before listening the note explains what the choice will do', () => {
  const s = windows();
  assert.match(ui.sourceNote(s, 'system'), /переключается вместе/);
  assert.match(ui.sourceNote(s, 'microphone'), /переключается вместе/);
  s.devices.skippedMicrophone = 'Гарнитура';
  assert.match(ui.sourceNote(s, 'microphone'), /«Гарнитура».*выбери его в списке/);
  // A chosen device that is not connected is named as the reason for the silence.
  s.settings.systemDeviceId = 'headphones-left-at-home';
  assert.match(ui.sourceNote(s, 'system'), /не подключено/);
  s.settings.systemDeviceId = 'speakers';
  assert.equal(ui.sourceNote(s, 'system'), null);
  s.platform = 'linux';
  s.settings.micDeviceId = null;
  s.devices.skippedMicrophone = null;
  assert.equal(ui.sourceNote(s, 'microphone'), null);
});
test('room changes are blocked during capture or either kind of generation', () => {
  const s = state();
  assert.equal(ui.canManageRooms(s), true);
  s.summaryBusy = true;
  assert.equal(ui.canManageRooms(s), false);
  s.summaryBusy = false;
  s.listening = true;
  assert.equal(ui.canManageRooms(s), false);
});
test('summary needs a room, saved history, a provider and stopped capture', () => {
  const s = state();
  assert.equal(ui.canSummarizeRoom(s), true);
  s.listening = true;
  assert.equal(ui.canSummarizeRoom(s), false);
  s.listening = false;
  s.historyTotal = 0;
  assert.equal(ui.canSummarizeRoom(s), false);
});
test('the line under the button shows what troubles listening instead of «Слушаю»', () => {
  const s = (more) => ({ ...state(), listeningNotice: null, ...more });
  assert.deepEqual(ui.soundStatus(s({ listening: true })), { text: 'Слушаю', trouble: false });
  assert.deepEqual(ui.soundStatus(s({ listening: true, listeningNotice: { text: 'Перезапускаю Whisper…', trouble: true } })), { text: 'Перезапускаю Whisper…', trouble: true });
  assert.deepEqual(ui.soundStatus(s({ listening: true, listeningNotice: { text: 'Дорасшифровываю: ждут 3 фразы', trouble: false } })), { text: 'Дорасшифровываю: ждут 3 фразы', trouble: false });
  // While recognition does not work, the line says in short what the card at the top of the window says.
  assert.deepEqual(ui.soundStatus(s({ audioReady: false, recognition: { stage: 'offer', unopened: null, saved: 0, total: 486212372 } })), { text: 'Расшифровка не установлена', trouble: false });
  assert.equal(ui.soundStatus(s({ audioReady: false, recognition: { stage: 'startFailed', reason: 'Причина.', remedy: null } })).text, 'Не удалось включить распознавание');
  assert.equal(ui.soundStatus(s({ audioReady: false, recognition: null })).text, 'Подготовка звука…');
  assert.equal(ui.soundStatus(s({ listeningNotice: { text: 'Перезапускаю Whisper…', trouble: true } })).text, 'Можно начинать');
  assert.equal(ui.soundStatus(s({ settings: { ...state().settings, micEnabled: false } })).text, 'Выбери источник звука');
});
