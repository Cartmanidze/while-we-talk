import { useEffect, useRef } from 'react';
import { openFirst } from './closed-list';
import { Icon } from './icons';
import { inSentence } from './model-choice';
import { connectionPhase, serviceIds, serviceName } from './provider-connection';
import { translationRoute, translatorGone } from './translator';
import type { AppState, RunCommand } from './types';

/** Who translates the phrases: the one that answers, or a service chosen apart from it. An answer on its way leaves it open. */
export function TranslatorChoice({ asked, state: { settings, providers }, connected, pending, run }: {
  /** The window was opened for this list. */ asked: boolean; state: AppState; connected: boolean; pending: Set<string>; run: RunCommand;
}) {
  const list = useRef<HTMLSelectElement>(null);
  // In a small window the list lies below the edge: the focus brings it into sight.
  useEffect(() => { if (asked) list.current?.focus(); }, [asked]);
  return <div className="translator-choice">
    <h3><label htmlFor="translator">Кто переводит</label></h3>
    <div className="select-wrap"><select ref={list} id="translator" value={settings.translationProvider ?? ''} disabled={!connected} onKeyDown={openFirst}
      // `run` drops a second choice while one is being saved. A disabled list would lose the focus, and the arrows with it.
      aria-disabled={pending.has('choose_translator') || undefined} onChange={event => void run('choose_translator', { provider: event.target.value || null })}>
      {translatorGone(settings) && <option value="nobody" disabled>Выбери, кто переводит</option>}
      <option value="">Тот же, кто отвечает</option>
      {serviceIds(settings).map(id => {
        const { canChoose, label } = connectionPhase(id, providers[id]);
        const name = serviceName(settings, id);
        return <option key={id} value={id} disabled={!canChoose}>{canChoose ? name : `${name} - ${inSentence(label)}`}</option>;
      })}
    </select><Icon name="chevron" size={15} /></div>
    <p role="status">{translationRoute(settings)}</p>
  </div>;
}
