import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { check, newKey, sign } from './update-file.mjs';

const SCRIPT = fileURLToPath(new URL('./update-file.mjs', import.meta.url));
const { version: VERSION } = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));

/** A folder for one test. Its name has what the name of a person's folder may have. */
function folder(t) {
  const made = mkdtempSync(join(tmpdir(), 'новый выпуск '));
  t.after(() => rmSync(made, { recursive: true, force: true }));
  return made;
}

/** An installer and a key to sign it with. */
function release(t, name = 'WhileWeTalk-0.16.0-x64-setup.exe') {
  const place = folder(t);
  const setup = join(place, name);
  writeFileSync(setup, 'the bytes of an installer');
  const key = join(place, 'ключи', 'key.pem');
  return { place, setup, key, publicKey: newKey(key) };
}

test('a signed release names the version, the file, its size and its sum', t => {
  const { setup, key, publicKey } = release(t);
  assert.equal(Buffer.from(publicKey, 'base64').length, 32);
  assert.deepEqual(check(sign(setup, '0.16.0', key), publicKey), {
    version: '0.16.0',
    setup: { name: 'WhileWeTalk-0.16.0-x64-setup.exe', bytes: 25, sha256: createHash('sha256').update('the bytes of an installer').digest('hex') },
  });
});

test('a changed release and a release signed with another key are refused', t => {
  const { setup, key, publicKey } = release(t);
  const text = sign(setup, '0.16.0', key);
  assert.throws(() => check(text.replace('0.16.0', '0.17.0'), publicKey), /signature/);
  assert.throws(() => check(text, release(t).publicKey), /signature/);
});

test('a key that is already there is never written over', t => {
  const { key } = release(t);
  const before = readFileSync(key, 'utf8');
  assert.throws(() => newKey(key), /EEXIST/);
  assert.equal(readFileSync(key, 'utf8'), before);
});

/** The command as a person gives it. `env`: a key of the test instead of the real one. */
function run(args, env = {}) {
  const { WWT_UPDATE_KEY, WWT_UPDATE_KEY_FILE, ...rest } = process.env;
  const { status, stdout, stderr } = spawnSync(process.execPath, [SCRIPT, ...args], { env: { ...rest, ...env }, encoding: 'utf8' });
  return { status, stdout, stderr };
}

test('the command writes update.json beside the installer', t => {
  const { place, setup, key, publicKey } = release(t, `WhileWeTalk-${VERSION}-x64-setup.exe`);
  const { status, stderr } = run(['sign', setup], { WWT_UPDATE_KEY_FILE: key, WWT_UPDATE_KEY: publicKey });
  assert.equal(status, 0, stderr);
  assert.equal(check(readFileSync(join(place, 'update.json'), 'utf8'), publicKey).version, VERSION);
});

test('the command refuses a key the released apps do not know', t => {
  const { place, setup, key } = release(t, `WhileWeTalk-${VERSION}-x64-setup.exe`);
  const { status, stderr } = run(['sign', setup], { WWT_UPDATE_KEY_FILE: key });
  assert.equal(status, 1);
  assert.match(stderr, /release\.rs/);
  assert.equal(existsSync(join(place, 'update.json')), false);
});

test('the command refuses an installer of another version', t => {
  const { place, setup, key, publicKey } = release(t, 'WhileWeTalk-0.0.1-x64-setup.exe');
  const { status, stderr } = run(['sign', setup], { WWT_UPDATE_KEY_FILE: key, WWT_UPDATE_KEY: publicKey });
  assert.equal(status, 1);
  assert.match(stderr, new RegExp(VERSION.replaceAll('.', '\\.')));
  assert.equal(existsSync(join(place, 'update.json')), false);
});
