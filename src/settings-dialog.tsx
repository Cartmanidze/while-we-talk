import { useEffect, useRef, useState } from 'react';
import { Icon } from './icons';
import { ErrorBanner } from './error-banner';
import { TurboPanel } from './turbo-panel';
import type { Settings, TurboAction, TurboView } from './types';

const whisperModels = ['auto', 'large-v3-turbo', 'large-v3', 'medium', 'small'];

export function SettingsDialog({ turbo, onTurbo, onLicense, linux, open, onModel, settings, audioStatus, locked, lockedReason, saving, error, limits, onDismissError, onClose, onSave }: {
  turbo: TurboView | null; onTurbo: (action: TurboAction) => void; onLicense: () => void;
  /** `onModel`: opens with the recognition section unfolded and the model ready for typing. */
  linux?: boolean; open: boolean; onModel: boolean; settings: Settings; audioStatus?: string; locked: boolean; lockedReason: string; saving: boolean;
  error: string | null; limits: (() => void) | null; onDismissError: () => void; onClose: () => void; onSave: (settings: Settings) => Promise<boolean>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const section = useRef<HTMLDetailsElement>(null);
  const model = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState(settings);
  useEffect(() => {
    if (open) {
      setDraft(settings);
      if (!dialog.current?.open) dialog.current?.showModal();
      if (onModel && section.current) { section.current.open = true; model.current?.focus(); }
    }
    else dialog.current?.close();
    // Draft is copied only when opening, so a background transcript event cannot overwrite edits.
  }, [open]);
  async function save() { if (await onSave(draft)) onClose(); }
  const recognition = settings.pythonPath !== undefined || settings.cudaLibPath !== undefined || settings.whisperModel !== undefined;
  return <dialog ref={dialog} className="settings-dialog" onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }} aria-labelledby="settings-title">
    <div className="dialog-heading"><h2 id="settings-title">Программы и распознавание</h2><button className="icon-button" type="button" aria-label="Закрыть настройки" onClick={onClose}><Icon name="close" /></button></div>
    <p className="dialog-intro">Если программа переехала, укажи её новое расположение. Ниже — модель распознавания и слова, которые она должна знать.</p>
    <ErrorBanner error={error} limits={limits} onDismiss={onDismissError} />
    <label className="input-label" htmlFor="antigravity-path">Программа Antigravity</label>
    <input id="antigravity-path" className="path-input" value={draft.antigravityPath} disabled={locked || saving} onChange={event => setDraft({ ...draft, antigravityPath: event.target.value })} placeholder={linux ? 'Путь к agy' : 'Путь к agy.exe'} spellCheck={false} />
    <p className="field-note">While We Talk использует аккаунт, с которым выполнен вход в Antigravity.</p>
    {settings.claudePath !== undefined && <><label className="input-label" htmlFor="claude-path">Программа Claude Code</label><input id="claude-path" className="path-input" value={draft.claudePath ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, claudePath: event.target.value })} placeholder={linux ? 'Путь к claude' : 'Путь к claude.exe'} spellCheck={false} /><p className="field-note">Для входа понадобится личная подписка Claude.</p></>}
    {recognition && <details ref={section} className="advanced-settings"><summary>Распознавание речи</summary>
      {settings.whisperModel !== undefined && <>
        <label className="input-label" htmlFor="whisper-model">Модель распознавания</label>
        <input ref={model} id="whisper-model" className="path-input" list="whisper-models" value={draft.whisperModel ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, whisperModel: event.target.value })} spellCheck={false} />
        <datalist id="whisper-models">{whisperModels.map(name => <option key={name} value={name} />)}</datalist>
        <p className="field-note">«auto» берёт лучшую из скачанных моделей. Можно указать название или папку с моделью.{audioStatus ? ` Сейчас: ${audioStatus}.` : ''}</p>
        <label className="input-label" htmlFor="whisper-hint">Имена и термины</label>
        <textarea id="whisper-hint" className="path-input hint-input" rows={3} maxLength={400} value={draft.whisperHint ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, whisperHint: event.target.value })} />
        <p className="field-note">Слова, которые модель путает: имена, названия, термины. Например: SSR, метатеги, спринт. Список действует во всех комнатах; слова одного разговора удобнее записать в подготовке комнаты.</p>
      </>}
      {settings.pythonPath !== undefined && <><label className="input-label" htmlFor="python-path">Python для Whisper</label><input id="python-path" className="path-input" aria-describedby={linux ? undefined : 'python-note'} value={draft.pythonPath ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, pythonPath: event.target.value })} spellCheck={false} />
        {!linux && <p id="python-note" className="field-note">"auto" - встроенный, ставить ничего не нужно. Свой путь нужен, только если ты сам настроил Python с пакетом faster-whisper.</p>}</>}
      {!linux && settings.cudaLibPath !== undefined && <><label className="input-label" htmlFor="cuda-path">Папка с библиотеками NVIDIA</label><input id="cuda-path" className="path-input" aria-describedby="cuda-note" value={draft.cudaLibPath ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, cudaLibPath: event.target.value })} spellCheck={false} />
        <p id="cuda-note" className="field-note">{turbo ? '"auto" - видеокарту включает Turbo ниже. Свою папку указывай, только если библиотеки у тебя уже есть.' : '"auto" - распознавание на процессоре. Чтобы включить видеокарту NVIDIA, укажи папку, в которой есть nvidia\\cublas\\bin и nvidia\\cudnn\\bin.'}</p>
        {open && turbo && <TurboPanel turbo={turbo} onAction={onTurbo} onLicense={onLicense} />}</>}
    </details>}
    {locked && <p className="dialog-warning">{lockedReason}</p>}
    <div className="dialog-actions"><button className="button button-secondary" type="button" onClick={onClose}>Закрыть</button><button className="button button-primary" type="button" disabled={locked || saving} onClick={() => void save()}>{saving ? 'Сохраняю…' : 'Сохранить'}</button></div>
  </dialog>;
}
