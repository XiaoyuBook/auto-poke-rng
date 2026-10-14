// Test observer injected through Playwright into the running packaged main.
// Empty isolated profiles have no automatic device reconnect. No service replacement.
const fs = require('node:fs'), path = require('node:path'), cp = require('node:child_process');
const { app } = require('electron');
if (app.getPath('userData') !== process.env.RELEASE_TEST_PROFILE) throw Error('Refuse to test a non-isolated user profile');
const trace = globalThis.releaseTrace = { launches: [], messages: [], stderr: [], calls: [] };
const original = cp.ChildProcess.prototype.spawn;
cp.ChildProcess.prototype.spawn = function(options) {
  const result = original.call(this, options), child = this;
  const row = { program: options.file, args: options.args.slice(1), pid: child.pid, cwd: options.cwd || process.cwd(), exited: false };
  trace.launches.push(row);
  child.once('exit', (code, signal) => { row.exited = true; row.code = code; row.signal = signal; });
  let buffer = '';
  child.stdout?.on('data', chunk => {
    buffer += chunk.toString('utf8'); let end;
    while ((end = buffer.indexOf('\n')) >= 0) {
      const text = buffer.slice(0, end); buffer = buffer.slice(end + 1);
      try { trace.messages.push({ pid: child.pid, message: JSON.parse(text) }); }
      catch { trace.messages.push({ pid: child.pid, nonProtocol: text }); }
    }
  });
  child.stderr?.on('data', chunk => trace.stderr.push({ pid: child.pid, text: chunk.toString('utf8') }));
  return result;
};
// Observe rare alternate process launch paths as well as the normal spawn route.
for (const name of ['exec', 'execSync', 'execFile', 'execFileSync', 'spawnSync', 'fork']) {
  const fn = cp[name];
  cp[name] = function(...args) { trace.launches.push({ api: name, program: args[0], args: args[1] }); return fn.apply(this, args); };
}
// Keep references to real clients only for state/lease assertions. Calls and
// responses still travel through their original JSONL implementation.
const { RuntimeClient } = require(path.join(process.resourcesPath, 'app/electron/runtime-client.cjs'));
const clients = globalThis.releaseClients = [], call = RuntimeClient.prototype.call;
RuntimeClient.prototype.call = function(...args) {
  if (!clients.includes(this)) clients.push(this);
  trace.calls.push({ role: this.role, method: args[0], params: args[1] });
  return call.apply(this, args);
};
app.on('will-quit', () => {
  trace.loadedModules = Object.keys(require.cache);
  fs.writeFileSync(process.env.RELEASE_TEST_TRACE, JSON.stringify(trace, null, 2));
});
