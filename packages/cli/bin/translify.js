#!/usr/bin/env node
// Runs the translify binary built for this platform. npm installs it with the optional
// dependency that matches the system (@ndnci/translify-linux-x64, -darwin-arm64, ...); the
// others are skipped.
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const platform = `${process.platform}-${process.arch}`;
const executable = process.platform === 'win32' ? 'translify.exe' : 'translify';

let binary;
try {
  binary = require.resolve(`@ndnci/translify-${platform}/bin/${executable}`);
} catch {
  process.stderr.write(
    `error: no translify binary for ${platform}: npm skipped the optional dependency ` +
      `@ndnci/translify-${platform}, or Translify is not built for this system.\n` +
      'Reinstall without --omit=optional, or install Translify with\n' +
      '  curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh\n',
  );
  process.exit(1);
}

const child = spawn(binary, process.argv.slice(2), { stdio: 'inherit' });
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
  process.stderr.write(`error: cannot run ${binary}: ${error.message}\n`);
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
