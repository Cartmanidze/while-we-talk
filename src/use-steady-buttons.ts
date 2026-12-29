import { useLayoutEffect, useRef, type FocusEvent, type KeyboardEvent } from 'react';

/** For so long after a change, in milliseconds, the buttons do nothing: the second press of a double click on
    "Установить" would otherwise fall on "Отменить", which takes its place. */
const SETTLE = 400;

/** For a panel whose buttons take the place of one another while it works. `stage`: tells one state from the next. `panel` is
    for the element with the buttons, `leading` for the button that gets the focus of the one that is gone. */
export function useSteadyButtons(stage: string | undefined) {
  const panel = useRef<HTMLDivElement>(null);
  const leading = useRef<HTMLButtonElement>(null);
  const focused = useRef(false);
  const changed = useRef(0);
  useLayoutEffect(() => {
    changed.current = performance.now();
    // A button that is gone takes the focus with it, and the keyboard would start again from the top of the window.
    if (focused.current && !panel.current?.contains(document.activeElement)) (leading.current ?? panel.current)?.focus();
  }, [stage]);
  return {
    leading,
    settled: () => performance.now() - changed.current >= SETTLE,
    panel: {
      ref: panel,
      onFocus: () => { focused.current = true; },
      // When the whole window loses the focus, the button keeps its place, and a download is just the time to look elsewhere.
      onBlur: (event: FocusEvent) => { if (!event.currentTarget.contains(document.activeElement)) focused.current = false; },
      // A key held down goes on pressing the button, also after the button has got its next work.
      onKeyDown: (event: KeyboardEvent) => { if (event.repeat && event.key === 'Enter') event.preventDefault(); },
    },
  };
}
