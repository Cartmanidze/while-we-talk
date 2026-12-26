import type { KeyboardEvent } from 'react';

/** What moves the choice of a closed list, beside the letters. */
const MOVES = ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End'];
/** In a closed list such a key is a choice at once, and the next answer and the phrases of the talk would go to every service and model
 * on the way to the wanted one. So it only opens the list, and Enter chooses there. */
export function openFirst(event: KeyboardEvent<HTMLSelectElement>) {
  if (event.altKey || event.ctrlKey || event.metaKey || (event.key.length > 1 && !MOVES.includes(event.key))) return;
  try { event.currentTarget.showPicker(); event.preventDefault(); } catch { /* A window that cannot open a list from here leaves the key to it. */ }
}
