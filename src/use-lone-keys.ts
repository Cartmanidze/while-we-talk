import { useEffect, useRef } from 'react';
import { LoneKeyTap, type LoneKey } from './lone-key';

/** Short presses of Ctrl and Alt on their own while this window has the keyboard. In other programs lone_keys.rs hears them. */
export function useLoneKeys(enabled: boolean, onPress: (key: LoneKey) => void) {
  const press = useRef(onPress);
  useEffect(() => { press.current = onPress; });
  useEffect(() => {
    if (!enabled) return;
    const tap = new LoneKeyTap();
    let mouseHeld = false;
    const down = (event: KeyboardEvent) => {
      // The pressed key itself is not asked about: not every system has set its flag by now.
      const other = event.code.startsWith('Control') ? event.altKey : event.ctrlKey;
      tap.down(event.code, event.timeStamp, !other && !event.shiftKey && !event.metaKey && !mouseHeld);
    };
    const up = (event: KeyboardEvent) => {
      const key = tap.up(event.code, event.timeStamp);
      if (!key) return;
      // After Alt on its own Windows would go into the menu of the window.
      event.preventDefault();
      press.current(key);
    };
    const mouse = (event: MouseEvent) => { mouseHeld = event.buttons !== 0; if (event.type !== 'mousemove') tap.other(); };
    const wheel = () => tap.other();
    const leave = () => { mouseHeld = false; tap.reset(); };
    // Before the page sees them: some parts of it keep events to themselves.
    const listeners = new AbortController();
    const options = { capture: true, passive: false, signal: listeners.signal };
    window.addEventListener('keydown', down, options);
    window.addEventListener('keyup', up, options);
    for (const type of ['mousedown', 'mouseup', 'mousemove'] as const) window.addEventListener(type, mouse, { ...options, passive: true });
    window.addEventListener('wheel', wheel, { ...options, passive: true });
    window.addEventListener('blur', leave, { signal: listeners.signal });
    return () => listeners.abort();
  }, [enabled]);
}
