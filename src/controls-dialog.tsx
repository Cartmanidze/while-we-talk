import { useEffect, useLayoutEffect, useRef } from 'react';
import { Icon } from './icons';
import { ErrorBanner } from './error-banner';
import { SourcePanel } from './source-panel';
import { buttonLabel } from './model-choice';
import { transcriber } from './recognition';
import { VersionLine } from './update-notice';
import { WindowAppearancePanel } from './window-appearance-panel';
import type { AppState, RunCommand, Settings } from './types';

export function ControlsDialog({ open, state, connected, pending, run, changingSettings, error, limits, onDismissError, onChange, onClose, onComponents, onModels, onHotkeys }: {
  open: boolean; state: AppState; connected: boolean; pending: Set<string>; run: RunCommand; changingSettings: boolean;
  error: string | null; limits: (() => void) | null; onDismissError: () => void; onChange: (settings: Settings) => void; onClose: () => void; onComponents: () => void; onModels: () => void; onHotkeys: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const answering = buttonLabel(state);
  const transcribing = transcriber(state);
  useLayoutEffect(() => { if (open) { if (!dialog.current?.open) dialog.current?.showModal(); } else dialog.current?.close(); }, [open, state.menuRequestId]);
  // The device lists are read again whenever the settings open: a headset may have been connected since.
  useEffect(() => { if (open && connected) void run('refresh_devices'); }, [open, connected, run]);
  return <dialog className="settings-dialog controls-dialog" ref={dialog} onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }} aria-labelledby="controls-title">
    <div className="dialog-heading"><h2 id="controls-title">Настройки</h2><button className="icon-button" type="button" aria-label="Закрыть настройки" onClick={onClose}><Icon name="close" /></button></div>
    <VersionLine state={state} onPress={action => void run('update_action', { action })} />
    <ErrorBanner error={error} limits={limits} onDismiss={onDismissError} />
    <div className="controls-dialog-grid"><SourcePanel state={state} locked={!connected || state.listening || state.busy || state.summaryBusy || changingSettings || pending.has('start_listening') || pending.has('stop_listening')} change={onChange} />
      <div className="choice-sections">
        <section className="sidebar-section choice-section" aria-labelledby="answering-title">
          <div className="section-label" id="answering-title"><span>Кто отвечает</span></div>
          <p>{answering.text}</p>{answering.hint && <p>{answering.hint}</p>}
          <button className="button button-secondary" type="button" onClick={onModels}>Модели <Icon name="arrow" size={15} /></button>
        </section>
        {/* In Linux there is one model, and a command brings it. */}
        {state.platform !== 'linux' && <section className="sidebar-section choice-section" aria-labelledby="transcribing-title">
          <div className="section-label" id="transcribing-title"><span>Расшифровка</span></div>
          <p>{transcribing.text}</p>{transcribing.hint && <p>{transcribing.hint}</p>}
          <button className="button button-secondary" type="button" onClick={onComponents}>Выбрать модель <Icon name="arrow" size={15} /></button>
        </section>}
      </div></div>
    {state.platform === 'linux'
      ? <p className="field-note">В Linux окно видно при демонстрации всего экрана. Для звонка выбери нужное окно в программе демонстрации.</p>
      : <WindowAppearancePanel settings={state.settings} applied={state.windowAppearanceApplied} connected={connected} run={run} />}
    <div className="hotkeys-help">
      <label className="window-privacy-toggle"><input type="checkbox" checked={state.settings.loneKeys} disabled={!connected} onChange={event => void run('set_lone_keys', { enabled: event.target.checked })} /><span>Отвечать по одной клавише: Ctrl - быстрый ответ, Alt - подробный</span></label>
      <p className="field-note">{state.platform === 'linux' ? 'Клавиши работают в окнах приложения.' : 'Во время расшифровки клавиши работают в любой программе. Нажатия не записываются.'}</p>
      <button className="text-button" type="button" onClick={onHotkeys}><Icon name="keyboard" size={16} />Горячие клавиши</button>
      {state.hotkeyError && <p className="hotkey-warning" role="alert">{state.hotkeyError}</p>}
    </div>
    <div className="controls-dialog-footer"><p>Речь расшифровывается на компьютере. Модель получает текст, когда ты просишь ответ или итог, а с ответом — и новые снимки экрана.</p><button className="text-button" type="button" onClick={onComponents}>Программы и распознавание <Icon name="arrow" size={14} /></button><button className="text-button" type="button" onClick={() => void run('open_journal_folder')}>Открыть папку журнала</button></div>
  </dialog>;
}
