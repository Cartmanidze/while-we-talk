import test from 'node:test';
import assert from 'node:assert/strict';
import { cleanPrep, decodePrepDraft, emptyPrep, encodePrepDraft, fieldsOverLimit, letterCount, prepIsEmpty, samePrep } from './room-prep.ts';

test('letters are counted like in Rust, so an emoji is one letter', () => {
  assert.equal(letterCount('я🙂a'), 3);
  assert.deepEqual(fieldsOverLimit({ goal: '🙂'.repeat(500), context: 'я'.repeat(8000), answerStyle: 'a'.repeat(2000) }), []);
  assert.deepEqual(fieldsOverLimit({ goal: 'я'.repeat(501), context: 'я'.repeat(8001), answerStyle: 'a'.repeat(2001) }), ['goal', 'context', 'answerStyle']);
});
test('a preparation of spaces is empty and equal fields are the same preparation', () => {
  assert.equal(prepIsEmpty({ goal: ' ', context: '\n', answerStyle: '\t' }), true);
  assert.equal(prepIsEmpty({ ...emptyPrep, context: 'Резюме' }), false);
  assert.equal(samePrep({ goal: 'a', context: 'b', answerStyle: 'c' }, { goal: 'a', context: 'b', answerStyle: 'c' }), true);
  assert.equal(samePrep({ goal: 'a', context: 'b', answerStyle: 'c' }, { goal: 'a', context: 'b', answerStyle: 'd' }), false);
});
test('invisible characters from a pasted document become spaces before saving', () => {
  assert.deepEqual(cleanPrep({ goal: 'a\u000cb', context: 'x\r\ny\rz', answerStyle: 'таб\tи\u0007' }), { goal: 'a b', context: 'x\ny\nz', answerStyle: 'таб\tи ' });
});
test('half of a broken emoji from a pasted document becomes a space, a whole emoji stays', () => {
  // The window sends a lone half as \ud800 in JSON, and Rust refuses such text: saving would fail.
  assert.deepEqual(
    cleanPrep({ goal: 'Опыт\uD800Rust', context: 'конец\uDC00', answerStyle: 'смайлик 🙂 целый' }),
    { goal: 'Опыт Rust', context: 'конец ', answerStyle: 'смайлик 🙂 целый' },
  );
});
test('a draft survives only as a whole preparation', () => {
  const prep = { goal: 'Цель', context: 'Резюме', answerStyle: 'Коротко' };
  assert.deepEqual(decodePrepDraft(encodePrepDraft(prep)), prep);
  for (const text of ['', 'not json', '[]', '{"goal":1,"context":"","answerStyle":""}', '{"goal":"a"}']) assert.equal(decodePrepDraft(text), null, text);
});
