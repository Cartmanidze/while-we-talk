import { useEffect, useRef, useState } from 'react';
import type { CardAction } from './card-view';
import { Icon } from './icons';
import { ErrorBanner } from './error-banner';
import { ModelRows } from './model-rows';
import type { AppState, Settings } from './types';

export function SettingsDialog({ state, onPress, onLicense, open, onPrograms, locked, lockedReason, saving, error, limits, onDismissError, onClose, onSave }: {
  state: AppState; onPress: (action: CardAction) => void; onLicense: () => void;
  /** `onPrograms`: opens where the paths of the programs are. */
  open: boolean; onPrograms: boolean; locked: boolean; lockedReason: string; saving: boolean;
  error: string | null; limits: (() => void) | null; onDismissError: () => void; onClose: () => void; onSave: (settings: Settings) => Promise<boolean>;
}) {
  const { settings } = state;
  const linux = state.platform === 'linux';
  const dialog = useRef<HTMLDialogElement>(null);
  const programs = useRef<HTMLDetailsElement>(null);
  const [draft, setDraft] = useState(settings);
  useEffect(() => {
    if (open) {
      setDraft(settings);
      if (!dialog.current?.open) dialog.current?.showModal();
      if (programs.current) { programs.current.open = onPrograms; if (onPrograms) programs.current.scrollIntoView({ block: 'nearest' }); }
    }
    else dialog.current?.close();
    // Draft is copied only when opening, so a background transcript event cannot overwrite edits.
  }, [open]);
  async function save() { if (await onSave(draft)) onClose(); }
  return <dialog ref={dialog} className="settings-dialog" onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }} aria-labelledby="settings-title">
    <div className="dialog-heading"><h2 id="settings-title">Программы и распознавание</h2><button className="icon-button" type="button" aria-label="Закрыть настройки" onClick={onClose}><Icon name="close" /></button></div>
    <p className="dialog-intro">Модель распознавания - это файл, по которому приложение узнаёт слова. Звук остаётся на этом компьютере.</p>
    <ErrorBanner error={error} limits={limits} onDismiss={onDismissError} />
    {/* Made anew each time the dialog opens: a question left without an answer is not there the next time. */}
    {open && <ModelRows state={state} onPress={onPress} onLicense={onLicense} />}
    <label className="input-label" htmlFor="whisper-hint">Имена и термины</label>
    <textarea id="whisper-hint" className="path-input hint-input" rows={3} maxLength={400} value={draft.whisperHint ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, whisperHint: event.target.value })} />
    <p className="field-note">Слова, которые модель путает: имена, названия, термины. Например: SSR, метатеги, спринт. Список действует во всех комнатах; слова одного разговора удобнее записать в подготовке комнаты.</p>
    <details ref={programs} className="advanced-settings"><summary>Где лежат программы для ответов</summary>
      <p className="field-note">Если программа переехала, укажи её новое расположение.</p>
      <label className="input-label" htmlFor="antigravity-path">Программа Antigravity</label>
      <input id="antigravity-path" className="path-input" value={draft.antigravityPath} disabled={locked || saving} onChange={event => setDraft({ ...draft, antigravityPath: event.target.value })} placeholder={linux ? 'Путь к agy' : 'Путь к agy.exe'} spellCheck={false} />
      <p className="field-note">While We Talk использует аккаунт, с которым выполнен вход в Antigravity.</p>
      {settings.claudePath !== undefined && <><label className="input-label" htmlFor="claude-path">Программа Claude Code</label><input id="claude-path" className="path-input" value={draft.claudePath ?? ''} disabled={locked || saving} onChange={event => setDraft({ ...draft, claudePath: event.target.value })} placeholder={linux ? 'Путь к claude' : 'Путь к claude.exe'} spellCheck={false} /><p className="field-note">Для входа понадобится личная подписка Claude.</p></>}
    </details>
    {locked && <p className="dialog-warning">{lockedReason}</p>}
    <div className="dialog-actions"><button className="button button-secondary" type="button" onClick={onClose}>Закрыть</button><button className="button button-primary" type="button" disabled={locked || saving} onClick={() => void save()}>{saving ? 'Сохраняю…' : 'Сохранить'}</button></div>
  </dialog>;
}
