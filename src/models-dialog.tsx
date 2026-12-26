import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ErrorBanner } from './error-banner';
import { Icon } from './icons';
import { choiceNotice, chosenService } from './model-choice';
import { serviceIds } from './provider-connection';
import { AnswerChoice, ServiceRow } from './service-row';
import { TranslatorChoice } from './translator-choice';
import type { ApiCode, AppState, ProviderId, RunCommand } from './types';

interface ModelsProps {
  /** What the window was opened on: a service, or the list of who translates. null: the service that answers. */ focus: ProviderId | 'translator' | null; state: AppState; connected: boolean;
  pending: Set<string>; run: RunCommand; onPrograms: () => void; /** The form of a connection by a key. */ onConnection: (id: ApiCode | 'new') => void;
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

function Services({ focus, onPrograms, onConnection, ...row }: ModelsProps) {
  const service = focus === 'translator' ? null : focus;
  const [expanded, setExpanded] = useState(() => service ?? chosenService(row.state.settings));
  const notice = choiceNotice(row.state);
  const ids = serviceIds(row.state.settings);
  // A connection that has just been made opens as soon as its row is there.
  const arrived = service !== null && ids.includes(service);
  useEffect(() => { if (arrived) setExpanded(service); }, [arrived, service]);
  useEffect(() => { if (arrived && expanded === service) document.getElementById(`service-details-${service}`)?.scrollIntoView({ block: 'nearest' }); }, [arrived, expanded, service]);
  return <>
    <h3 id="models-answering" className="models-answering">Кто отвечает</h3>
    {notice && <p className="models-notice" role="status">{notice}</p>}
    <div className="service-rows" role="radiogroup" aria-labelledby="models-answering">
      <div className={`service-row${chosenService(row.state.settings) === null ? ' selected' : ''}`}><AnswerChoice id={null} {...row}>Вход не нужен</AnswerChoice></div>
      {ids.map(id => <ServiceRow key={id} id={id} {...row} expanded={expanded === id} onExpand={open => setExpanded(open ? id : null)} onPrograms={onPrograms} onConnection={onConnection} />)}
    </div>
    <button className="button button-secondary connect-api" type="button" disabled={!row.connected || row.state.busy || row.state.summaryBusy} onClick={() => onConnection('new')}><Icon name="plus" size={16} />Подключить по API</button>
    <TranslatorChoice asked={focus === 'translator'} {...row} />
  </>;
}
