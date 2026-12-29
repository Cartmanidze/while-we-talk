// Writes update.json: by it the installed apps learn of a release. The file lies on GitHub beside the installer, and it is
// signed with the secret key of this project. The app believes nothing else, see src-tauri/src/release.rs.
//
//   node scripts/update-file.mjs new-key [file]      makes the secret key, once, and prints the public one
//   node scripts/update-file.mjs sign <installer>    writes update.json beside the installer
//
// The secret key is ~/.while-we-talk/update-key.pem, never a file of the project. For a check with a key of its own:
// WWT_UPDATE_KEY_FILE is another secret key, WWT_UPDATE_KEY the public one the app was built with.
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign as signBytes, verify } from 'node:crypto';
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

/** The usual wrapping of an Ed25519 public key (SPKI, DER): the 32 bytes of the key come after it. */
const WRAPPING = Buffer.from('302a300506032b6570032100', 'hex');

/** Makes the secret key and gives the public one. A key that is there already stays: the installed apps know only that one. */
export function newKey(file) {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, privateKey.export({ type: 'pkcs8', format: 'pem' }), { flag: 'wx', mode: 0o600 });
  return publicKey.export({ type: 'spki', format: 'der' }).subarray(WRAPPING.length).toString('base64');
}

/** The text of update.json. The version is signed together with the sum, so an old release never passes for a new one. */
export function sign(setup, version, keyFile) {
  const bytes = readFileSync(setup);
  const sha256 = createHash('sha256').update(bytes).digest('hex');
  const release = JSON.stringify({ version, setup: { name: basename(setup), bytes: bytes.length, sha256 } });
  const signature = signBytes(null, Buffer.from(release), createPrivateKey(readFileSync(keyFile))).toString('base64');
  return `${JSON.stringify({ release, signature }, null, 2)}\n`;
}

/** What the app does with the file: the release it tells about, if the signature is of this key. */
export function check(text, publicKey) {
  const { release, signature } = JSON.parse(text);
  const key = createPublicKey({ key: Buffer.concat([WRAPPING, Buffer.from(publicKey, 'base64')]), format: 'der', type: 'spki' });
  if (!verify(null, Buffer.from(release), key, Buffer.from(signature, 'base64'))) throw new Error('The signature was made with another key.');
  return JSON.parse(release);
}

const project = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
/** The public key the released apps have. */
const known = () => project('src-tauri/src/release.rs').match(/^const KEY: &str = "([^"]+)";/m)[1];

function main([command, file]) {
  const keyFile = process.env.WWT_UPDATE_KEY_FILE || join(homedir(), '.while-we-talk', 'update-key.pem');
  if (command === 'new-key') return console.log(newKey(file || keyFile));
  if (command !== 'sign' || !file) throw new Error('Usage: update-file.mjs new-key [file] | sign <installer>');

  const { version } = JSON.parse(project('src-tauri/tauri.conf.json'));
  if (basename(file) !== `WhileWeTalk-${version}-x64-setup.exe`) throw new Error(`The project has the version ${version}, and this is ${basename(file)}.`);
  const publicKey = process.env.WWT_UPDATE_KEY || known();
  const text = sign(file, version, keyFile);
  try { check(text, publicKey); }
  catch { throw new Error('This secret key does not match the public one in src-tauri/src/release.rs: the installed apps would refuse the release.'); }
  const target = join(dirname(file), 'update.json');
  writeFileSync(target, text);
  console.log(`Signed: ${target}`);
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try { main(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
