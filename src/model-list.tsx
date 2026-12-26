import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { Icon } from './icons';
import { ServiceState } from './service-state';
import { buttonLabel, inSentence, isSelected, keepShown, modelList, moreModels, NOBODY, reachable, startRow, troubleLine, type Row, type Shown } from './model-choice';
import type { AppState, ProviderId, RunCommand } from './types';

interface ModelSwitchProps {
  state: AppState; connected: boolean; open: boolean; pending: Set<string>; run: RunCommand;
  onOpen: () => void; onClose: () => void; onSetup: (service: ProviderId | null) => void;
}

/** The button to the right of the tabs and the list under it. App keeps `open`: any window closes the list. */
export function ModelSwitch(props: ModelSwitchProps) {
  const { state, connected, open, onOpen, onClose } = props;
  const button = useRef<HTMLButtonElement>(null);
  const { text, hint, retrying } = buttonLabel(state);
  return <div className="model-switch">
    <button ref={button} className="text-button" type="button" disabled={!connected} aria-haspopup="listbox" aria-expanded={open}
      aria-label={`Кто отвечает: ${text}${hint ? `. ${hint}` : ''}`} title={hint ?? text}
      // The second press of a double click must not close what the first one opened.
      onClick={event => { if (event.detail <= 1) { if (open) onClose(); else onOpen(); } }}>
      {retrying && <Icon name="refresh" size={13} />}<span>{text}</span><Icon name="chevron" size={13} />
    </button>
    {open && <QuickList {...props} button={button} />}
  </div>;
}

/** Free space between the button and the list, and between the list and the edge of the window. */
const GAP = 6;
const EDGE = 12;
/** How long a row has to stand in its place before a press of the mouse counts: the time to see that the rows have moved. */
const SEEN = 500;
const LIST_ID = 'model-rows';
const NOTICE_ID = 'model-list-notice';
/** An id may hold no spaces, and the names some services give their models do. */
const rowId = (key: string) => `model-row-${encodeURIComponent(key)}`;

function QuickList({ state, pending, run, onClose, onSetup, button }: ModelSwitchProps & { button: RefObject<HTMLButtonElement | null> }) {
  const popup = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const shown = useRef<Shown>({});
  /** Where each row stands and since when. A list of models that comes, or the end of an answer, moves the rows under the pointer. */
  const places = useRef(new Map<string, { top: number; since: number }>());
  const [query, setQuery] = useState('');
  /** The row the person moved to. null: they have not moved yet. */
  const [active, setActive] = useState<string | null>(null);
  shown.current = keepShown(state, shown.current);
  const list = modelList(state, { shown: shown.current, query, saving: pending.has('choose_service') });
  const rows = reachable(list);
  const current = rows.find(row => row.key === active) ?? startRow(state, rows);

  // The list hangs under its button. The button moves when the header above it grows, so the place is found after every change.
  useLayoutEffect(() => {
    function settle() {
      const { bottom, right } = button.current!.getBoundingClientRect();
      const top = bottom + GAP;
      popup.current!.style.top = `${top}px`;
      popup.current!.style.right = `${document.documentElement.clientWidth - right}px`;
      popup.current!.style.maxHeight = `${Math.min(window.innerHeight * 0.7, window.innerHeight - top - EDGE)}px`;
      const before = places.current;
      // The rows the list opens with are seen from the start.
      const since = before.size ? performance.now() : -Infinity;
      places.current = new Map(Array.from(popup.current!.querySelectorAll<HTMLElement>('[role="option"]'), row => {
        const place = before.get(row.id);
        return [row.id, place?.top === top + row.offsetTop ? place : { top: top + row.offsetTop, since }];
      }));
    }
    settle();
    window.addEventListener('resize', settle);
    return () => window.removeEventListener('resize', settle);
  });
  // The focus is in the search, and without it in the list itself. The search may come later, with a longer catalog.
  useLayoutEffect(() => { (field.current ?? box.current)?.focus({ preventScroll: true }); }, [list.search]);
  useLayoutEffect(() => {
    const [opener, opened] = [button.current, popup.current];
    const start = opened?.querySelector('[aria-selected="true"]') ?? opened?.querySelector('.model-row.active');
    if (start && box.current) reveal(box.current, start, true);
    // However the list closes, the focus goes back to its button. After a press beside it the pressed place takes the focus itself.
    return () => { if (opened?.contains(document.activeElement)) opener?.focus({ preventScroll: true }); };
  }, [button]);
  useEffect(() => {
    function press({ target }: PointerEvent) {
      if (target instanceof Node && !popup.current?.contains(target) && !button.current?.contains(target)) onClose();
    }
    document.addEventListener('pointerdown', press, true);
    return () => document.removeEventListener('pointerdown', press, true);
  }, [button, onClose]);

  function press(row: Row, byMouse: boolean) {
    if (row.disabled) return;
    // The press was meant for the row that stood here a moment ago. The highlight shows which one a press would take now.
    if (byMouse && performance.now() - places.current.get(rowId(row.key))!.since < SEEN) { setActive(row.key); return; }
    if (row.kind !== 'usage') swallowSecondPress();
    take(row);
  }
  function take(row: Row) {
    if (row.kind === 'usage') { void run('open_provider_usage', { provider: 'chatgpt' }); return; }
    onClose();
    if (row.kind === 'setup') onSetup(null);
    else if (row.kind === 'service') onSetup(row.id);
    else void run('choose_service', row.kind === 'model' ? { provider: row.id, modelId: row.modelId } : { provider: null, modelId: null });
  }
  function handleKey(event: KeyboardEvent) {
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    const index = rows.indexOf(current);
    const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: rows.length - 1 }[event.key];
    if (next !== undefined) {
      event.preventDefault();
      const { key } = rows[Math.max(0, Math.min(next, rows.length - 1))]!;
      setActive(key);
      const row = document.getElementById(rowId(key));
      if (row && box.current) reveal(box.current, row);
    } else if (event.key === 'Enter' || (event.key === ' ' && !list.search)) {
      event.preventDefault();
      // The key that opened the list may still be held down.
      if (!event.repeat) take(current);
    } else if (event.key === 'Escape') { event.preventDefault(); onClose(); }
    // The focus goes back to the button first, and the browser moves it on from there.
    else if (event.key === 'Tab') { button.current?.focus({ preventScroll: true }); onClose(); }
  }

  const option = (row: Row, children: ReactNode, name?: string) => <div key={row.key} id={rowId(row.key)} role="option" aria-label={name}
    aria-selected={isSelected(row)} aria-disabled={row.disabled || undefined} className={`model-row ${row.kind}${row === current ? ' active' : ''}`}
    onPointerMove={() => { if (!row.disabled && row !== current) setActive(row.key); }}
    // The keyboard and a screen reader name the row itself, wherever it stands.
    onClick={event => press(row, event.detail > 0)}>
    {isSelected(row) && <Icon name="check" size={14} />}{children}
  </div>;
  const content = (row: Row) => {
    if (row.kind === 'service') return option(row, <><span>{list.groups.find(group => group.id === row.id)!.name}</span><ServiceState id={row.id} provider={state.providers[row.id]} /></>, troubleLine(state, row.id));
    if (row.kind === 'usage') return option(row, <><span>Расходуется подписка ChatGPT</span> <span className="model-usage-link">Лимиты</span></>);
    if (row.kind === 'more') return option(row, <span>{moreModels(row.count)}</span>);
    if (row.kind !== 'model') return option(row, <span>{row.kind === 'nobody' ? NOBODY : 'Подключить или настроить…'}</span>);
    const name = row.gone ? `${row.name} — нет в каталоге` : row.name;
    return option(row, <span className="model-name" title={name}>{name}</span>);
  };
  return <div ref={popup} className="model-list" onKeyDown={handleKey}
    // A press on a row leaves the focus where the keys are heard.
    onMouseDown={event => { if (event.target !== field.current) event.preventDefault(); }}>
    {list.notice && <p id={NOTICE_ID} className="model-list-note">{list.notice}</p>}
    {list.search && <div className="model-search"><Icon name="search" size={15} /><input ref={field} type="text" role="combobox" aria-label="Найти модель" placeholder="Найти модель"
      aria-expanded="true" aria-controls={LIST_ID} aria-autocomplete="list" aria-activedescendant={rowId(current.key)} autoComplete="off" spellCheck={false}
      // The rows that typing brings together are expected, so a press on them counts at once.
      value={query} onChange={event => { places.current.clear(); setQuery(event.target.value); }} /></div>}
    {list.empty && <p className="model-list-note" role="status">Ничего не найдено</p>}
    <div ref={box} id={LIST_ID} className="model-rows" role="listbox" aria-label="Кто отвечает" aria-describedby={list.notice ? NOTICE_ID : undefined}
      tabIndex={list.search ? -1 : 0} aria-activedescendant={list.search ? undefined : rowId(current.key)}>
      {list.nobody && <div className="model-group" role="none">{content(list.nobody)}</div>}
      {list.groups.map(group => group.rows[0]!.kind === 'service'
        ? <div key={group.id} className="model-group" role="none">{group.rows.map(content)}</div>
        : <div key={group.id} className="model-group" role="group" aria-label={`${group.name}, ${inSentence(group.label)}`}>
          <div className="model-group-heading" aria-hidden="true"><span>{group.name}</span><ServiceState id={group.id} provider={state.providers[group.id]} /></div>
          {group.rows.map(content)}
        </div>)}
      <div className="model-group" role="none">{content(list.setup)}</div>
    </div>
  </div>;
}

/** Scrolls only the list: `scrollIntoView` would move what lies around it too. */
function reveal(box: HTMLElement, row: Element, centre = false) {
  const [area, line] = [box.getBoundingClientRect(), row.getBoundingClientRect()];
  if (centre) box.scrollTop += (line.top + line.bottom - area.top - area.bottom) / 2;
  else if (line.top < area.top) box.scrollTop += line.top - area.top;
  else if (line.bottom > area.bottom) box.scrollTop += line.bottom - area.bottom;
}

/** The list closes at the first press of a double click, and the second one falls on what lay under it: it must press nothing there.
 *  How slow a double click may be is set in the system, so the watch ends with the next ordinary press and not with a time. */
function swallowSecondPress() {
  const swallow = (event: MouseEvent) => {
    if (event.detail > 1) { event.preventDefault(); event.stopPropagation(); } else window.removeEventListener('click', swallow, true);
  };
  window.addEventListener('click', swallow, true);
}
