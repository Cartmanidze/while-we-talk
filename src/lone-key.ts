/** A short press of Ctrl or Alt on its own, in the windows of the app. In other programs `Tap` in
    src-tauri/src/lone_keys.rs follows the same rules (a test compares the limit). */
export type LoneKey = 'ctrl' | 'alt';

/** Longer than this the key was held, not pressed. */
export const LIMIT_MS = 500;

const KEYS = new Map<string, LoneKey>([['ControlLeft', 'ctrl'], ['ControlRight', 'ctrl'], ['AltLeft', 'alt'], ['AltRight', 'alt']]);

export class LoneKeyTap {
  /** Which of the four are down. A key that repeats while it is held is not pressed anew. */
  private pressed = new Set<string>();
  /** The key whose press may still be a short one. */
  private candidate: { code: string; at: number } | null = null;

  /** `alone`: no Shift, no Windows key and not the other one of Ctrl and Alt. */
  down(code: string, at: number, alone: boolean) {
    if (this.pressed.has(code)) return;
    this.candidate = alone && KEYS.has(code) && !this.pressed.size ? { code, at } : null;
    if (KEYS.has(code)) this.pressed.add(code);
  }
  /** The key whose short press has just ended, or null. */
  up(code: string, at: number): LoneKey | null {
    this.pressed.delete(code);
    const candidate = this.candidate;
    this.candidate = null;
    return candidate?.code === code && at - candidate.at <= LIMIT_MS ? KEYS.get(code)! : null;
  }
  /** Something else happened: a click or the wheel. */
  other() { this.candidate = null; }
  /** The window has lost the keyboard: what is released now, another one hears. */
  reset() { this.pressed.clear(); this.candidate = null; }
}
