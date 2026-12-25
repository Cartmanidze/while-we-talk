import { useLayoutEffect, useRef, type ReactNode } from 'react';
import type { CardAction, CardView } from './card-view';

/** For so long after a change, in milliseconds, the buttons do nothing: the second press of a double click on
    "Установить" would otherwise fall on "Отменить", which takes its place. */
const SETTLE = 400;

/** What recognition or one of its models has to say and what can be done about it: a card at the top of the window or the
    row of a model. Without a view it takes no place. `label`: its name for a screen reader. `stage`: tells one state from
    the next. */
export function RecognitionCard({ label, stage, view, row = false, locked = false, onPress, onLink, children }: {
  label: string; stage: string | undefined; view: CardView | null; row?: boolean;
  /** Of the buttons of Turbo nothing but the way back works now: "Отменить" and "Отмена". */
  locked?: boolean;
  onPress: (action: CardAction) => void; onLink?: () => void; children?: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const leading = useRef<HTMLButtonElement>(null);
  const focused = useRef(false);
  const changed = useRef(0);
  useLayoutEffect(() => {
    changed.current = performance.now();
    // A button that is gone takes the focus with it, and the keyboard would start again from the top of the window.
    if (focused.current && !panel.current?.contains(document.activeElement)) (leading.current ?? panel.current)?.focus();
  }, [stage]);
  const actions = view?.actions ?? [];
  const lead = actions.find(({ main }) => main) ?? actions[0];
  // Not `disabled`: such a button would lose the focus.
  const rests = (action: CardAction) => locked && 'turbo' in action && action.turbo !== 'cancel' && action.turbo !== 'keep';
  const press = (action: CardAction) => { if (!rests(action) && performance.now() - changed.current >= SETTLE) onPress(action); };
  return <div ref={panel} className={view ? `recognition-card${row ? ' recognition-row' : ''}${view.trouble ? ' trouble' : ''}` : undefined}
    role={view ? 'region' : undefined} aria-label={view ? label : undefined} tabIndex={view ? -1 : undefined}
    onFocus={() => { focused.current = true; }}
    // When the whole window loses the focus, the button keeps its place, and a download is just the time to look elsewhere.
    onBlur={event => { if (!event.currentTarget.contains(document.activeElement)) focused.current = false; }}
    // A key held down goes on pressing the button, also after the button has got its next work.
    onKeyDown={event => { if (event.repeat && event.key === 'Enter') event.preventDefault(); }}>
    <div className="recognition-words">
      {/* Here without a card too: a screen reader reads out changes only in a place it already knows. */}
      <div role="status">{view && <>
        <strong>{view.title}{view.mark && <> <span className="service-state working"><span className="service-dot" />{view.mark}</span></>}</strong>
        {view.lines.map(line => <p key={line}>{line}</p>)}
        {view.link && <p>{view.link.before}<button className="text-button" type="button" onClick={onLink}>{view.link.text}</button>{view.link.after}</p>}
      </>}</div>
      {view?.progress && <div className="recognition-progress">
        <div role="progressbar" aria-label={view.progress.label} aria-valuemin={0} aria-valuemax={view.progress.total} aria-valuenow={view.progress.done} aria-valuetext={view.progress.text}><span style={{ width: `${100 * view.progress.done / view.progress.total}%` }} /></div>
        <span>{view.progress.text}</span>
      </div>}
    </div>
    {children}
    {lead && <div className="recognition-actions">
      {actions.map(one => <button key={'turbo' in one ? one.turbo : one.usual} ref={one === lead ? leading : undefined} className={`button ${one.main ? 'button-primary' : 'button-secondary'}`} type="button" aria-disabled={rests(one) || undefined} onClick={() => press(one)}>{one.label}</button>)}
    </div>}
  </div>;
}
