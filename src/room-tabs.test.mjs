import test from 'node:test';
import assert from 'node:assert/strict';
import { nextRoomTab } from './room-tabs.ts';

test('horizontal arrows move and wrap across the three room tabs', () => {
  assert.equal(nextRoomTab('conversation', 'ArrowRight'), 'summary');
  assert.equal(nextRoomTab('summary', 'ArrowRight'), 'prep');
  assert.equal(nextRoomTab('prep', 'ArrowRight'), 'conversation');
  assert.equal(nextRoomTab('conversation', 'ArrowLeft'), 'prep');
  assert.equal(nextRoomTab('prep', 'ArrowLeft'), 'summary');
  assert.equal(nextRoomTab('summary', 'ArrowLeft'), 'conversation');
});
test('Home and End select endpoints while unrelated keys retain browser behavior', () => {
  assert.equal(nextRoomTab('summary', 'Home'), 'conversation');
  assert.equal(nextRoomTab('prep', 'Home'), 'conversation');
  assert.equal(nextRoomTab('conversation', 'End'), 'prep');
  assert.equal(nextRoomTab('summary', 'End'), 'prep');
  assert.equal(nextRoomTab('conversation', 'Enter'), null);
  assert.equal(nextRoomTab('prep', 'Tab'), null);
});
