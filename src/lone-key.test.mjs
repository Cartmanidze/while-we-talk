import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { LIMIT_MS, LoneKeyTap } from './lone-key.ts';

// The same cases as in src-tauri/src/lone_keys.rs: a key must mean the same in every program.
const press = (tap, code, at = 0, held = 100, alone = true) => { tap.down(code, at, alone); return tap.up(code, at + held); };

test('a short press of either Ctrl or Alt counts', () => {
  for (const [code, key] of [['ControlLeft', 'ctrl'], ['ControlRight', 'ctrl'], ['AltLeft', 'alt'], ['AltRight', 'alt']])
    assert.equal(press(new LoneKeyTap(), code), key, code);
});
test('half a second is the limit, the same as in other programs', () => {
  assert.equal(press(new LoneKeyTap(), 'ControlLeft', 1000, LIMIT_MS), 'ctrl');
  assert.equal(press(new LoneKeyTap(), 'ControlLeft', 1000, LIMIT_MS + 1), null);
  const source = readFileSync(new URL('../src-tauri/src/lone_keys.rs', import.meta.url), 'utf8');
  assert.equal(Number(/LIMIT_MS: u32 = (\d+);/.exec(source)[1]), LIMIT_MS);
});
test('a held key that repeats does not begin a new press', () => {
  const tap = new LoneKeyTap();
  for (let at = 0; at <= 700; at += 50) tap.down('AltLeft', at, true);
  assert.equal(tap.up('AltLeft', 710), null);
});
test('a combination is not a press on its own', () => {
  const tap = new LoneKeyTap();
  tap.down('ControlLeft', 0, true); tap.down('KeyC', 50, false);
  assert.equal(tap.up('KeyC', 80), null);
  assert.equal(tap.up('ControlLeft', 100), null);
  // The next press is a new one.
  assert.equal(press(tap, 'ControlLeft', 200), 'ctrl');
});
test('a key that was part of a combination does not count until it is released', () => {
  const tap = new LoneKeyTap();
  tap.down('AltLeft', 0, true); tap.down('Tab', 50, false); tap.up('Tab', 80); tap.down('AltLeft', 90, true);
  assert.equal(tap.up('AltLeft', 100), null);
});
test('Ctrl with Shift, with the other Ctrl and the right Alt of a layout with AltGr mean nothing', () => {
  for (const [first, second] of [['ControlLeft', 'ShiftLeft'], ['ControlLeft', 'ControlRight'], ['ControlLeft', 'AltRight'], ['AltLeft', 'ShiftLeft']]) {
    for (const [one, other] of [[first, second], [second, first]]) {
      const tap = new LoneKeyTap();
      tap.down(first, 0, true); tap.down(second, 10, false);
      assert.deepEqual([tap.up(one, 60), tap.up(other, 70)], [null, null], `${first} ${second}`);
    }
  }
});
test('a click or the wheel during the press cancels it', () => {
  const tap = new LoneKeyTap();
  tap.down('ControlLeft', 0, true); tap.other();
  assert.equal(tap.up('ControlLeft', 100), null);
});
test('a press that begins beside something else means nothing', () => {
  assert.equal(press(new LoneKeyTap(), 'ControlLeft', 0, 100, false), null);
});
test('other keys on their own mean nothing', () => {
  for (const code of ['ShiftLeft', 'MetaLeft', 'KeyA', 'Enter', '']) assert.equal(press(new LoneKeyTap(), code), null, code);
});
test('leaving the window forgets the keys: their release comes to another one', () => {
  const tap = new LoneKeyTap();
  tap.down('ControlLeft', 0, true); tap.down('KeyC', 10, false); tap.reset();
  assert.equal(tap.up('ControlLeft', 100), null);
  assert.equal(press(tap, 'ControlLeft', 300), 'ctrl');
});
