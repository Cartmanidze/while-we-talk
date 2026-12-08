import { Icon } from './icons';
import { automaticLabel, sourceNote } from './ui-state';
import type { AppState, AudioDevice, Settings } from './types';

function LevelMeter({ label, level }: { label: string; level: number }) {
  // A linear bar makes ordinary speech at −30 dB occupy only 3% of the track.
  const db = Math.min(0, Math.round(20 * Math.log10(Math.max(0.001, level))));
  return <div className="level-track" role="meter" aria-label={`Уровень: ${label.toLowerCase()}`} aria-valuemin={-60} aria-valuemax={0} aria-valuenow={db} aria-valuetext={db === -60 ? 'Ниже порога шкалы' : `${db} дБ относительно цифрового максимума`}>
    <span style={{ width: `${(db + 60) / 60 * 100}%` }} />
  </div>;
}

export function LiveSources({ state }: { state: AppState }) {
  const sources = [
    { id: 'microphone', label: 'Микрофон', icon: 'mic', enabled: state.settings.micEnabled, level: state.levels.microphone },
    { id: 'system', label: 'Звук компьютера', icon: 'speaker', enabled: state.settings.systemEnabled, level: state.levels.system },
  ] as const;
  // A source without a level has no device yet; the tooltip names the device it listens to or waits for.
  return <div className="live-sources">{sources.map(({ id, label, icon, enabled, level }) =>
    <div className="live-source" key={id} title={sourceNote(state, id) ?? undefined}><Icon name={icon} size={16} /><span>{label}</span>
      {enabled && level !== null ? <LevelMeter label={label} level={level} /> : <small>{enabled ? 'Жду устройство' : 'Выключен'}</small>}
    </div>
  )}</div>;
}

function SourceControl({ label, icon, enabled, deviceId, devices, level, locked, automatic, canWait, note, onEnabled, onDevice }: {
  label: string; icon: 'mic' | 'speaker'; enabled: boolean; deviceId: string | null;
  devices: AudioDevice[]; level: number | null; locked: boolean; automatic: string; canWait: boolean; note: string | null;
  onEnabled: (value: boolean) => void; onDevice: (value: string | null) => void;
}) {
  return <div className={`source-control ${enabled ? 'is-enabled' : ''}`}>
    <div className="source-heading">
      <span className="source-symbol"><Icon name={icon} size={17} /></span><span>{label}</span>
      <label className="switch"><input type="checkbox" checked={enabled} disabled={locked} onChange={event => onEnabled(event.target.checked)} aria-label={`Использовать ${label.toLowerCase()}`} /><span /></label>
    </div>
    <div className="select-wrap"><select value={deviceId ?? ''} disabled={locked || !enabled || (!canWait && devices.length === 0)} aria-label={`Устройство: ${label.toLowerCase()}`} onChange={event => onDevice(event.target.value || null)}>
      <option value="">{automatic}</option>
      {deviceId && !devices.some(device => device.id === deviceId) && <option value={deviceId} disabled>Выбранное устройство не подключено</option>}
      {devices.map(device => <option key={device.id} value={device.id}>{device.name}</option>)}
    </select><Icon name="chevron" size={14} /></div>
    {enabled && level !== null && <LevelMeter label={label} level={level} />}
    {note && <p className="field-note" role="status">{note}</p>}
  </div>;
}

export function SourcePanel({ state, locked, change }: { state: AppState; locked: boolean; change: (settings: Settings) => void }) {
  const settings = state.settings;
  // On Windows a source waits for its device, so the choice stays available with an empty list.
  const canWait = state.platform === 'windows';
  return <section className="sidebar-section" aria-labelledby="sources-title">
    <div className="section-label" id="sources-title"><span>Источники звука</span><span className="quiet-label">На компьютере</span></div>
    <SourceControl label="Микрофон" icon="mic" automatic={automaticLabel(state, 'microphone')} canWait={canWait} note={sourceNote(state, 'microphone')} enabled={settings.micEnabled} deviceId={settings.micDeviceId} devices={state.devices.microphones} level={state.levels.microphone} locked={locked} onEnabled={micEnabled => change({ ...settings, micEnabled })} onDevice={micDeviceId => change({ ...settings, micDeviceId })} />
    <SourceControl label="Звук компьютера" icon="speaker" automatic={automaticLabel(state, 'system')} canWait={canWait} note={sourceNote(state, 'system')} enabled={settings.systemEnabled} deviceId={settings.systemDeviceId} devices={state.devices.system} level={state.levels.system} locked={locked} onEnabled={systemEnabled => change({ ...settings, systemEnabled })} onDevice={systemDeviceId => change({ ...settings, systemDeviceId })} />
    {state.listening && <p className="field-note">Чтобы выбрать другое устройство вручную, останови расшифровку.</p>}
  </section>;
}
