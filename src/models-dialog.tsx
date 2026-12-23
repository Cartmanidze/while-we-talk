import { useLayoutEffect, useRef, useState } from 'react';
import { ErrorBanner } from './error-banner';
import { Icon } from './icons';
import { choiceNotice, chosenService } from './model-choice';
import { providerIds } from './provider-connection';
import { AnswerChoice, ServiceRow } from './service-row';
import type { AppState, ProviderId, RunCommand } from './types';

interface ModelsProps {
  /** The service the window was opened on. null: the chosen one. */ focus: ProviderId | null; state: AppState; connected: boolean;
  pending: Set<string>; run: RunCommand; onPrograms: () => void;
}

export function ModelsDialog({ open, error, limits, onDismissError, onClose, ...models }: ModelsProps & {
  open: boolean; error: string | null; limits: (() => void) | null; onDismissError: () => void; onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    if (!open) { dialog.current?.close(); return; }
    if (!dialog.current?.open) dialog.current?.showModal();
    // In a small window the open row may lie below the edge.
    dialog.current?.querySelector('.service-details')?.scrollIntoView({ block: 'nearest' });
  }, [open]);
  return <dialog ref={dialog} className="settings-dialog models-dialog" aria-labelledby="models-title" onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }}>
    <div className="dialog-heading"><h2 id="models-title">Модели</h2><button className="icon-button" type="button" aria-label="Закрыть модели" onClick={onClose}><Icon name="close" /></button></div>
    <p className="models-intro">Расшифровка работает и без модели. Модель нужна для ответов, итогов и перевода.</p>
    <ErrorBanner error={error} limits={limits} onDismiss={onDismissError} />
    {/* Made anew each time the window opens, so the open row is chosen anew too. */}
    {open && <Services {...models} />}
  </dialog>;
}

function Services({ focus, onPrograms, ...row }: ModelsProps) {
  const [expanded, setExpanded] = useState(() => focus ?? chosenService(row.state.settings));
  const notice = choiceNotice(row.state);
  return <>
    <h3 id="models-answering" className="models-answering">Кто отвечает</h3>
    {notice && <p className="models-notice" role="status">{notice}</p>}
    <div className="service-rows" role="radiogroup" aria-labelledby="models-answering">
      <div className={`service-row${chosenService(row.state.settings) === null ? ' selected' : ''}`}><AnswerChoice id={null} {...row}>Вход не нужен</AnswerChoice></div>
      {providerIds.map(id => <ServiceRow key={id} id={id} {...row} expanded={expanded === id} onExpand={open => setExpanded(open ? id : null)} onPrograms={onPrograms} />)}
    </div>
  </>;
}
