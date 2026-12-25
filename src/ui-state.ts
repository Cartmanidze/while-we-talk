import { chosenService } from './model-choice.ts';
import { connectionPhase } from './provider-connection.ts';
import { recognitionLine } from './recognition.ts';
import type { AppState, AudioSource, ProviderId, ProviderState } from './types';

export function providerReady(id: ProviderId, provider: ProviderState): boolean {
  return connectionPhase(id, provider).canAnswer;
}

/** An answer may be asked. Never with only transcription, however well the last service works. */
export function providerAvailable(state: AppState): boolean {
  const id = chosenService(state.settings);
  return id !== null && providerReady(id, state.providers[id]);
}
export function canManageRooms(state: AppState): boolean {
  return !state.busy && !state.summaryBusy && !state.listening;
}
export function canSummarizeRoom(state: AppState): boolean {
  return Boolean(state.activeRoomId) && state.historyTotal > 0 && canManageRooms(state) && providerAvailable(state);
}
export function canRequestAnswer(state: AppState): boolean {
  return Boolean(state.activeRoomId) && !state.busy && !state.summaryBusy && providerAvailable(state)
    && state.transcript.some(entry => entry.source !== 'assistant' && entry.text.trim());
}
export function hasAudioSource(state: AppState): boolean {
  // On Windows a source waits for its device and follows later changes, so an enabled source is enough.
  if (state.platform === 'windows') return state.settings.micEnabled || state.settings.systemEnabled;
  return (state.settings.micEnabled && state.devices.microphones.length > 0)
    || (state.settings.systemEnabled && state.devices.system.length > 0);
}
function sourceFacts(state: AppState, source: AudioSource) {
  const microphone = source === 'microphone';
  return {
    enabled: microphone ? state.settings.micEnabled : state.settings.systemEnabled,
    chosenId: microphone ? state.settings.micDeviceId : state.settings.systemDeviceId,
    devices: microphone ? state.devices.microphones : state.devices.system,
    automaticId: microphone ? state.devices.defaultMicrophoneId : state.devices.defaultSystemId,
    status: microphone ? state.microphoneStatus : state.systemOutputStatus,
  };
}
/** Text of the list entry that leaves the choice of device to the system. */
export function automaticLabel(state: AppState, source: AudioSource): string {
  const { devices, automaticId } = sourceFacts(state, source);
  if (state.platform !== 'windows') return devices.length ? 'Устройство по умолчанию' : 'Нет доступных устройств';
  const current = devices.find(device => device.id === automaticId)?.name;
  return current ? `Автоматически · ${current}` : 'Автоматически';
}
/** One line under a source: what it listens to now, or what its setting will do. */
export function sourceNote(state: AppState, source: AudioSource): string | null {
  const { enabled, chosenId, devices, status } = sourceFacts(state, source);
  if (!enabled) return null;
  if (state.listening && status) return status.startsWith('Жду') ? status : `Сейчас: ${status}`;
  if (state.platform !== 'windows') return null;
  if (chosenId) return devices.some(device => device.id === chosenId) ? null : 'Это устройство сейчас не подключено. Расшифровка начнёт слушать его, как только оно появится.';
  if (source === 'system') return 'Звук переключается вместе с устройством Windows, даже во время расшифровки.';
  const skipped = state.devices.skippedMicrophone;
  return skipped
    ? `Микрофон «${skipped}» пропущен: с ним звук в наушниках становится хуже. Если нужен он — выбери его в списке.`
    : 'Микрофон переключается вместе с устройством Windows, даже во время расшифровки.';
}
export function canStartListening(state: AppState): boolean {
  return Boolean(state.activeRoomId) && state.audioReady && !state.listening && (!state.busy || (state.answer.streaming && !state.summaryBusy)) && !state.summaryBusy && hasAudioSource(state);
}
/** The line under the listening button. `percent`: of a download, see recognitionLine. `trouble`: shown in the colour of errors. */
export function soundStatus(state: AppState): { text: string; percent?: string; trouble: boolean } {
  // A notice left from the last listening is not shown once it has ended.
  if (state.listening) return state.listeningNotice ? { text: state.listeningNotice.text, trouble: state.listeningNotice.trouble } : { text: 'Слушаю', trouble: false };
  if (!state.audioReady && state.recognition) return { ...recognitionLine(state.recognition), trouble: false };
  const text = !state.audioReady ? 'Подготовка звука…' : !hasAudioSource(state) ? 'Выбери источник звука' : 'Можно начинать';
  return { text, trouble: false };
}
