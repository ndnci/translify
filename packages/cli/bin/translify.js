#!/usr/bin/env node
// Runs the translify binary of this release. The first run downloads it from the GitHub release
// of the same version, checks it against the release's SHA256SUMS and keeps it in this package
// (vendor/), or in the user cache when the package is read-only; later runs start it at once,
// and npm removes it with the package.
//
//   TRANSLIFY_BINARY=<path>        runs that binary instead, without downloading anything;
//   TRANSLIFY_DOWNLOAD_URL=<url>   downloads from a mirror of the release downloads.
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const NAME = 'translify';
const RELEASES = 'https://github.com/ndnci/translify/releases/download';
const INSTALL =
  'curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh';
const TARGETS = {
  'linux-x64': 'x86_64-unknown-linux-musl',
  'linux-arm64': 'aarch64-unknown-linux-musl',
  'darwin-x64': 'x86_64-apple-darwin',
  'darwin-arm64': 'aarch64-apple-darwin',
  'win32-x64': 'x86_64-pc-windows-msvc',
};
// A cached binary of another version that no run used for this long is removed.
const UNUSED_DAYS = 30;

const packageDir = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const { version } = JSON.parse(fs.readFileSync(path.join(packageDir, 'package.json'), 'utf8'));
const executable = process.platform === 'win32' ? `${NAME}.exe` : NAME;
const cacheRoot = path.join(cacheHome(), 'ndnci', NAME);

function fail(message) {
  process.stderr.write(`error: ${message}\n`);
  process.exit(1);
}

function cacheHome() {
  if (process.platform === 'win32')
    return process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  if (process.platform === 'darwin') return path.join(os.homedir(), 'Library', 'Caches');
  return process.env.XDG_CACHE_HOME || path.join(os.homedir(), '.cache');
}

/** The binary: given by TRANSLIFY_BINARY, already downloaded, or downloaded now. */
async function binary() {
  const given = process.env.TRANSLIFY_BINARY;
  if (given) return given;
  const places = [path.join(packageDir, 'vendor'), path.join(cacheRoot, version)];
  for (const place of places) {
    const file = path.join(place, executable);
    if (fs.existsSync(file)) {
      if (place !== places[0]) touch(place);
      return file;
    }
  }

  const target = TARGETS[`${process.platform}-${process.arch}`];
  if (!target) {
    fail(`translify ${version} is not built for ${process.platform} ${process.arch}`);
  }
  const archive = `${NAME}-${version}-${target}${process.platform === 'win32' ? '.zip' : '.tar.gz'}`;
  const base = `${(process.env.TRANSLIFY_DOWNLOAD_URL || RELEASES).replace(/\/+$/, '')}/v${version}`;
  process.stderr.write(
    `translify: downloading ${NAME} ${version} for ${process.platform} ${process.arch} (first run only)\n`,
  );
  let program;
  try {
    const [bytes, sums] = await Promise.all([get(`${base}/${archive}`), get(`${base}/SHA256SUMS`)]);
    const expected = sums
      .toString('utf8')
      .split('\n')
      .map((line) => line.trim().split(/\s+\*?/))
      .find(([, file]) => file === archive)?.[0];
    if (!expected) throw new Error(`SHA256SUMS of ${version} does not list ${archive}`);
    const actual = createHash('sha256').update(bytes).digest('hex');
    if (actual !== expected.toLowerCase()) {
      throw new Error(
        `${archive} does not match its SHA256SUMS entry (got ${actual}, expected ${expected})`,
      );
    }
    const inside = `${NAME}-${version}-${target}/bin/${executable}`;
    program = archive.endsWith('.zip')
      ? fromZip(bytes, inside)
      : fromTar(zlib.gunzipSync(bytes), inside);
    if (!program) throw new Error(`${archive} has no ${inside}`);
  } catch (error) {
    fail(
      `cannot download translify ${version}: ${error.message}\nInstall it without npm instead:\n  ${INSTALL}`,
    );
  }

  for (const place of places) {
    const file = path.join(place, executable);
    try {
      fs.mkdirSync(place, { recursive: true });
      // Written aside, then renamed: a run in parallel never sees half a binary.
      const partial = `${file}.${process.pid}.partial`;
      fs.writeFileSync(partial, program, { mode: 0o755 });
      try {
        fs.renameSync(partial, file);
      } catch (error) {
        fs.rmSync(partial, { force: true });
        if (!fs.existsSync(file)) throw error;
      }
      if (place !== places[0]) prune();
      return file;
    } catch {
      // Read-only (a global installation owned by root, Yarn Plug'n'Play): the next place.
    }
  }
  fail(`cannot write the translify binary in ${places.join(' or ')}`);
}

async function get(url) {
  let response;
  try {
    response = await fetch(url);
  } catch (error) {
    throw new Error(`cannot reach ${url}: ${error.cause?.message ?? error.message}`);
  }
  if (!response.ok) throw new Error(`${url} answered ${response.status} ${response.statusText}`);
  return Buffer.from(await response.arrayBuffer());
}

/** The file named `wanted` in a tar archive (ustar, GNU or pax). */
function fromTar(tar, wanted) {
  for (let offset = 0; offset + 512 <= tar.length; ) {
    const header = tar.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) return undefined;
    const field = (start, length) => {
      const text = header.subarray(start, start + length).toString('utf8');
      const end = text.indexOf('\0');
      return end === -1 ? text : text.slice(0, end);
    };
    const name = field(0, 100);
    const prefix = field(345, 155);
    const size = parseInt(field(124, 12).trim() || '0', 8);
    const body = offset + 512;
    const full = (prefix ? `${prefix}/${name}` : name).replace(/^\.\//, '');
    if (full === wanted) return tar.subarray(body, body + size);
    offset = body + Math.ceil(size / 512) * 512;
  }
  return undefined;
}

/** The file named `wanted` in a zip archive (stored or deflated). */
function fromZip(zip, wanted) {
  let end = zip.length - 22;
  while (end >= 0 && zip.readUInt32LE(end) !== 0x06054b50) end -= 1;
  if (end < 0) throw new Error('not a zip archive');
  const count = zip.readUInt16LE(end + 10);
  let entry = zip.readUInt32LE(end + 16);
  for (let index = 0; index < count; index += 1) {
    const method = zip.readUInt16LE(entry + 10);
    const size = zip.readUInt32LE(entry + 20);
    const nameLength = zip.readUInt16LE(entry + 28);
    const local = zip.readUInt32LE(entry + 42);
    const name = zip
      .subarray(entry + 46, entry + 46 + nameLength)
      .toString('utf8')
      .replace(/\\/g, '/');
    if (name === wanted) {
      const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28);
      const data = zip.subarray(start, start + size);
      if (method === 0) return data;
      if (method === 8) return zlib.inflateRawSync(data);
      throw new Error(`${name} uses an unknown compression (${method})`);
    }
    entry += 46 + nameLength + zip.readUInt16LE(entry + 30) + zip.readUInt16LE(entry + 32);
  }
  return undefined;
}

/** Marks a cached version as used, so that prune() keeps it. */
function touch(place) {
  try {
    const now = new Date();
    fs.utimesSync(place, now, now);
  } catch {
    // Only a hint for prune().
  }
}

/** Removes the cached versions no run used for UNUSED_DAYS: no binary is left behind. */
function prune() {
  const limit = Date.now() - UNUSED_DAYS * 24 * 60 * 60 * 1000;
  try {
    for (const entry of fs.readdirSync(cacheRoot, { withFileTypes: true })) {
      const place = path.join(cacheRoot, entry.name);
      if (entry.isDirectory() && entry.name !== version && fs.statSync(place).mtimeMs < limit) {
        fs.rmSync(place, { recursive: true, force: true });
      }
    }
  } catch {
    // Cleaning is best effort.
  }
}

const program = await binary();
// TRANSLIFY_NPM_PACKAGE tells `translify upgrade` that npm installed it, wherever the binary is.
const child = spawn(program, process.argv.slice(2), {
  stdio: 'inherit',
  env: { ...process.env, TRANSLIFY_NPM_PACKAGE: packageDir },
});
// A signal sent to this process (a process manager stopping it, Ctrl+C) goes to the binary,
// which decides how to stop.
const signals = ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT'];
const forward = (signal) => child.kill(signal);
for (const signal of signals) {
  try {
    process.on(signal, forward);
  } catch {
    // A signal this system does not have (Windows).
  }
}

child.on('error', (error) => {
  process.stderr.write(`error: cannot run ${program}: ${error.message}\n`);
  process.exit(1);
});
child.on('exit', (code, signal) => {
  if (signal) {
    // Ends the same way the binary did, so that the caller sees the signal.
    for (const name of signals) process.off(name, forward);
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code ?? 1);
});
