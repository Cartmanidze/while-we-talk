import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { windowShortcut, GLOBAL_HOTKEYS, WINDOW_HOTKEYS } from './hotkeys.ts';
const key = (name, more = {}) => ({ key: name, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, repeat: false, isComposing: false, ...more });
test('Ctrl+Enter asks a fast answer and Ctrl+Shift+Enter a detailed one', () => {
  assert.equal(windowShortcut(key('Enter', { ctrlKey: true })), 'answer');
  assert.equal(windowShortcut(key('Enter', { ctrlKey: true, shiftKey: true })), 'detailedAnswer');
  for (const other of [key('Enter'), key('Enter', { ctrlKey: true, altKey: true }), key('Enter', { ctrlKey: true, metaKey: true }),
                       key('Enter', { ctrlKey: true, repeat: true }), key('Enter', { ctrlKey: true, isComposing: true })])
    assert.equal(windowShortcut(other), null);
});
test('the list has every global combination of hotkeys.rs and no other', () => {
  const source = readFileSync(new URL('../src-tauri/src/hotkeys.rs', import.meta.url), 'utf8');
  const registered = [...source.matchAll(/HotkeyAction::\w+, "(Ctrl\+Alt\+[A-Z])"/g)].map(match => match[1]).sort();
  assert.equal(registered.length, 4);
  assert.deepEqual(GLOBAL_HOTKEYS.map(hotkey => hotkey.keys).sort(), registered);
});
test('the window list names both answers, the list itself, Esc and the tab keys', () => {
  assert.deepEqual(WINDOW_HOTKEYS.map(hotkey => hotkey.keys), ['Ctrl+Enter', 'Ctrl+Shift+Enter', 'Ctrl+Enter в поле заметки', 'F1', 'Esc', '← → Home End']);
});
test('F1 opens the list', () => {
  assert.equal(windowShortcut(key('F1')), 'hotkeys');
  assert.equal(windowShortcut(key('F1', { ctrlKey: true })), null);
});
