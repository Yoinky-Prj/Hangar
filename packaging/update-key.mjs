// The key that signs Hangar's updates. Runs under node or bun; nothing to install.
//
//   node packaging/update-key.mjs new [private-key-file]
//       Makes a key pair. The public half is added to crates/hangar-core/update-key.pub
//       (built into the app); the private half goes to a file and is never printed.
//   node packaging/update-key.mjs sign <version> <installer>
//       Prints the signature for latest.json. The private key is read from the environment
//       variable HANGAR_UPDATE_KEY. Stops if that key isn't one the app accepts.
//   node packaging/update-key.mjs check <version> <installer> <signature>
//       Exit code 0 if an installed copy would accept it.
//
// What is signed is the version and the installer together ("hangar-update\n<version>\n",
// then the installer's bytes), so a signature can't be moved to another version: an old
// installer can't be offered again as a newer release. updates.rs builds the same bytes.
//
// --pub <file> names another public key file (tests).

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
let pubFile = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'crates', 'hangar-core', 'update-key.pub');
const at = args.indexOf('--pub');
if (at >= 0) pubFile = path.resolve(args.splice(at, 2)[1] ?? fail('--pub needs a file.'));

function fail(text) {
  console.error(text);
  process.exit(1);
}

/** The keys the app accepts: one per line, base64 of the 32 bytes; # starts a comment. */
function accepted() {
  if (!fs.existsSync(pubFile)) return [];
  return fs.readFileSync(pubFile, 'utf8').split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith('#'));
}

function message(version, installer) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) fail(`The version must look like 1.2.3 (got '${version}').`);
  return Buffer.concat([Buffer.from(`hangar-update\n${version}\n`), fs.readFileSync(installer)]);
}

/** A key's public half as the .pub file holds it. */
const publicLine = (key) =>
  Buffer.from((key.type === 'private' ? crypto.createPublicKey(key) : key).export({ format: 'jwk' }).x, 'base64url').toString('base64');

const fromLine = (line) =>
  crypto.createPublicKey({ key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(line, 'base64').toString('base64url') }, format: 'jwk' });

function privateKey() {
  const text = (process.env.HANGAR_UPDATE_KEY ?? '').trim();
  if (!text) fail('HANGAR_UPDATE_KEY is not set: it holds the private key that `update-key.mjs new` made.');
  try {
    return crypto.createPrivateKey({ key: Buffer.from(text, 'base64'), format: 'der', type: 'pkcs8' });
  } catch {
    fail("HANGAR_UPDATE_KEY isn't a key that `update-key.mjs new` made.");
  }
}

const [command, ...rest] = args;

if (command === 'new') {
  const file = path.resolve(rest[0] ?? path.join(os.homedir(), 'hangar-update-key.txt'));
  if (fs.existsSync(file)) fail(`${file} already exists. Move it away, or name another file.`);
  const pair = crypto.generateKeyPairSync('ed25519');
  const line = publicLine(pair.publicKey);
  const before = accepted();
  // wx: never over an existing file. The private half is not shown anywhere else.
  fs.writeFileSync(file, pair.privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64') + '\n', { flag: 'wx' });
  const head = fs.existsSync(pubFile)
    ? fs.readFileSync(pubFile, 'utf8').replace(/\s*$/, '\n')
    : '# The public half of the key that signs Hangar\'s updates (packaging/update-key.mjs).\n' +
      '# Built into the app: it installs an update only if one of these keys signed it.\n';
  fs.writeFileSync(pubFile, head + line + '\n');
  console.log(`Public key:  ${line}`);
  console.log(`  added to ${pubFile}${before.length ? ` (the app now accepts ${before.length + 1} keys)` : ''}`);
  console.log(`Private key: written to ${file}`);
  console.log('  Its one line is what HANGAR_UPDATE_KEY must hold when a release is packaged.');
  console.log('  Keep a copy somewhere safe, then delete the file: whoever has it can sign updates,');
  console.log('  and without it no installed copy accepts another update.');
} else if (command === 'sign') {
  if (rest.length !== 2) fail('Usage: update-key.mjs sign <version> <installer>');
  const key = privateKey();
  if (!accepted().includes(publicLine(key))) {
    fail(`HANGAR_UPDATE_KEY isn't the private half of a key in ${pubFile}: installed copies would refuse this update.`);
  }
  console.log(crypto.sign(null, message(rest[0], rest[1]), key).toString('base64'));
} else if (command === 'check') {
  if (rest.length !== 3) fail('Usage: update-key.mjs check <version> <installer> <signature>');
  const signed = message(rest[0], rest[1]);
  const signature = Buffer.from(rest[2], 'base64');
  if (!accepted().some((line) => crypto.verify(null, signed, fromLine(line), signature))) {
    fail(`No key in ${pubFile} made this signature for version ${rest[0]} of ${rest[1]}.`);
  }
  console.log('The signature is good.');
} else {
  fail('Usage: update-key.mjs new [private-key-file] | sign <version> <installer> | check <version> <installer> <signature>');
}
