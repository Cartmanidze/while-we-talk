import { useLayoutEffect, useRef } from 'react';
import { Icon } from './icons';
import { GLOBAL_HOTKEYS, GLOBAL_TITLE, HOTKEYS_NOTE, LONE_HOTKEYS, loneTitle, WINDOW_HOTKEYS, WINDOW_TITLE, type Hotkey } from './hotkeys';
import type { AppState } from './types';

function Group({ title, hotkeys }: { title: string; hotkeys: readonly Hotkey[] }) {
  return <section className="hotkeys-group"><h3>{title}</h3>
    <dl>{hotkeys.map(hotkey => <div key={hotkey.keys}><dt><kbd>{hotkey.keys}</kbd></dt><dd>{hotkey.action}</dd></div>)}</dl>
  </section>;
}

export function HotkeysDialog({ open, loneKeys, platform, hotkeyError, onClose }: { open: boolean; loneKeys: boolean; platform: AppState['platform']; hotkeyError: string | null; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => { if (open) { if (!dialog.current?.open) dialog.current?.showModal(); } else dialog.current?.close(); }, [open]);
  return <dialog className="settings-dialog hotkeys-dialog" ref={dialog} onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }} aria-labelledby="hotkeys-title">
    <div className="dialog-heading"><h2 id="hotkeys-title">Горячие клавиши</h2><button className="icon-button" type="button" aria-label="Закрыть горячие клавиши" onClick={onClose}><Icon name="close" /></button></div>
    {loneKeys && <Group title={loneTitle(platform)} hotkeys={LONE_HOTKEYS} />}
    <Group title={GLOBAL_TITLE} hotkeys={GLOBAL_HOTKEYS} />
    <Group title={WINDOW_TITLE} hotkeys={WINDOW_HOTKEYS} />
    <p className="hotkeys-note">{HOTKEYS_NOTE}</p>
    {hotkeyError && <p className="hotkey-warning" role="alert">{hotkeyError}</p>}
  </dialog>;
}
