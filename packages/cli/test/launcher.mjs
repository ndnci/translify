// The npm launcher (bin/translify.js): downloads the binary of its version once, checks it
// against SHA256SUMS, keeps it, and runs it. A local server stands in for the GitHub release.
import assert from 'node:assert/strict';
import { execFile, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const run = promisify(execFile);
const launcher = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  '..',
  'bin',
  'translify.js',
);
const VERSION = '9.9.9';
const TARGETS = {
  'linux-x64': 'x86_64-unknown-linux-musl',
  'linux-arm64': 'aarch64-unknown-linux-musl',
  'darwin-x64': 'x86_64-apple-darwin',
  'darwin-arm64': 'aarch64-apple-darwin',
};
const target = TARGETS[`${process.platform}-${process.arch}`];
const skip = target ? false : 'the test builds a tar.gz release: Linux and macOS only';

let work;
let server;
let base;
let requests = 0;
let sums = '';

before(() => {
  if (skip) return;
  work = fs.mkdtempSync(path.join(os.tmpdir(), 'translify-launcher-'));
  // A release: the archive laid out as packaging/archive.sh does, and its SHA256SUMS.
  const release = path.join(work, 'release');
  const name = `translify-${VERSION}-${target}`;
  fs.mkdirSync(path.join(release, name, 'bin'), { recursive: true });
  fs.writeFileSync(
    path.join(release, name, 'bin', 'translify'),
    '#!/bin/sh\necho "ran $* from $TRANSLIFY_NPM_PACKAGE"\n',
    { mode: 0o755 },
  );
  execFileSync('tar', ['-czf', `${name}.tar.gz`, name], { cwd: release });
  const archive = fs.readFileSync(path.join(release, `${name}.tar.gz`));
  sums = `${createHash('sha256').update(archive).digest('hex')}  ${name}.tar.gz\n`;

  server = http.createServer((request, response) => {
    requests += 1;
    if (request.url === `/v${VERSION}/${name}.tar.gz`) return response.end(archive);
    if (request.url === `/v${VERSION}/SHA256SUMS`) return response.end(sums);
    response.writeHead(404).end();
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      base = `http://127.0.0.1:${server.address().port}`;
      resolve();
    });
  });
});

after(() => {
  server?.close();
  if (work) fs.rmSync(work, { recursive: true, force: true });
});

/** A fresh copy of the npm package, as npm would install it. */
function install(name) {
  const dir = path.join(work, name);
  fs.mkdirSync(path.join(dir, 'bin'), { recursive: true });
  fs.copyFileSync(launcher, path.join(dir, 'bin', 'translify.js'));
  fs.writeFileSync(
    path.join(dir, 'package.json'),
    JSON.stringify({ name: '@ndnci/translify', version: VERSION, type: 'module' }),
  );
  return dir;
}

function launch(dir, ...args) {
  const env = {
    ...process.env,
    TRANSLIFY_DOWNLOAD_URL: base,
    XDG_CACHE_HOME: path.join(work, 'cache'),
    HOME: work,
  };
  delete env.TRANSLIFY_BINARY;
  return run(process.execPath, [path.join(dir, 'bin', 'translify.js'), ...args], { env });
}

test(
  'downloads the binary on the first run only, then keeps it in the package',
  { skip },
  async () => {
    const dir = install('first-run');
    requests = 0;
    const first = await launch(dir, 'audit', '--json');
    assert.equal(first.stdout.trim(), `ran audit --json from ${dir}`);
    assert.match(first.stderr, /downloading translify 9\.9\.9/);
    assert.ok(fs.existsSync(path.join(dir, 'vendor', 'translify')));
    assert.equal(requests, 2);

    const second = await launch(dir, '--version');
    assert.equal(second.stdout.trim(), `ran --version from ${dir}`);
    assert.equal(second.stderr, '');
    assert.equal(requests, 2);
  },
);

test('refuses an archive that does not match SHA256SUMS', { skip }, async () => {
  const dir = install('tampered');
  const good = sums;
  sums = `${'0'.repeat(64)}  ${good.split(/\s+/)[1]}\n`;
  try {
    await assert.rejects(launch(dir, '--version'), (error) => {
      assert.equal(error.code, 1);
      assert.match(error.stderr, /does not match its SHA256SUMS entry/);
      assert.match(error.stderr, /install\.sh \| sh/);
      return true;
    });
    assert.ok(!fs.existsSync(path.join(dir, 'vendor')));
  } finally {
    sums = good;
  }
});

test(
  'falls back to the user cache when the package is read-only',
  { skip: skip || process.getuid?.() === 0 },
  async () => {
    const dir = install('read-only');
    fs.chmodSync(dir, 0o555);
    try {
      const result = await launch(dir, '--version');
      assert.equal(result.stdout.trim(), `ran --version from ${dir}`);
      assert.ok(
        fs.existsSync(path.join(work, 'cache', 'ndnci', 'translify', VERSION, 'translify')),
      );
    } finally {
      fs.chmodSync(dir, 0o755);
    }
  },
);

test('says how to install without npm when the release cannot be reached', { skip }, async () => {
  const dir = install('offline');
  const env = {
    ...process.env,
    TRANSLIFY_DOWNLOAD_URL: `${base}/missing`,
    XDG_CACHE_HOME: path.join(work, 'none'),
    HOME: work,
  };
  await assert.rejects(
    run(process.execPath, [path.join(dir, 'bin', 'translify.js'), '--version'], { env }),
    (error) => {
      assert.equal(error.code, 1);
      assert.match(error.stderr, /cannot download translify 9\.9\.9: .* answered 404/);
      return true;
    },
  );
});
