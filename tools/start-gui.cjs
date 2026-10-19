const fs = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { spawn } = require('node:child_process');

function fingerprint(root, entries) {
  const hash = createHash('sha256');
  const visit = relative => {
    const absolute = path.join(root, relative);
    hash.update(relative.replaceAll('\\', '/') + '\0');
    if (!fs.existsSync(absolute)) { hash.update('missing\0'); return; }
    if (fs.statSync(absolute).isDirectory()) {
      for (const name of fs.readdirSync(absolute).sort()) visit(path.join(relative, name));
    } else hash.update(fs.readFileSync(absolute));
    hash.update('\0');
  };
  entries.forEach(visit);
  return hash.digest('hex');
}

function buildInputs(root) {
  const entries = ['src', 'shared', 'index.html', 'package.json', 'package-lock.json',
    'vite.config.ts', 'tsconfig.json', 'tsconfig.app.json', 'tsconfig.node.json',
    'tools/generate-bdsp-data.mjs', 'third_party/PokeFinder/manifest.json'];
  const manifest = path.join(root, 'third_party/PokeFinder/manifest.json');
  if (fs.existsSync(manifest)) {
    for (const name of Object.keys(JSON.parse(fs.readFileSync(manifest, 'utf8')).hashes).sort()) {
      entries.push('third_party/PokeFinder/' + name);
    }
  }
  return fingerprint(root, entries);
}

async function ensureGuiBuild(root, build, { rebuild = false, log = console.log } = {}) {
  const cacheFile = path.join(root, 'node_modules/.cache/auto-poke-gui.json');
  const index = path.join(root, 'dist/index.html');
  const inputs = buildInputs(root);
  let cache;
  try { cache = JSON.parse(fs.readFileSync(cacheFile, 'utf8')); } catch { /* First launch or invalid cache. */ }
  if (!rebuild && cache?.version === 1 && cache.inputs === inputs && fs.existsSync(index)
      && cache.output === fingerprint(root, ['dist'])) {
    log('Starting cached GUI...');
    return false;
  }
  // A failed build must never make a partial or stale dist look reusable.
  fs.rmSync(cacheFile, { force: true });
  log('Preparing GUI for this version (first launch or source changed)...');
  await build();
  if (!fs.existsSync(index)) throw Error('GUI build did not produce dist/index.html.');
  fs.mkdirSync(path.dirname(cacheFile), { recursive: true });
  fs.writeFileSync(cacheFile, JSON.stringify({ version: 1, inputs, output: fingerprint(root, ['dist']) }));
  return true;
}

function run(executable, args, options) {
  return new Promise((resolve, reject) => {
    const child = spawn(executable, args, { stdio: 'inherit', windowsHide: true, ...options });
    child.once('error', reject);
    child.once('exit', (code, signal) => code === 0 ? resolve() : reject(Error(`Process stopped (${signal || code}): ${args.join(' ')}`)));
  });
}

function launchElectron(root, args = ['.']) {
  const env = { ...process.env };
  delete env.ELECTRON_RUN_AS_NODE;
  // windowsHide sets Windows' initial ShowWindow state, not just the console.
  // With show:false + ready-to-show it hides Electron's first window.show().
  // Build helpers stay hidden; the interactive desktop application must not.
  return run(require('electron'), args, { cwd: root, env, windowsHide: false });
}

async function withGuiServer(root, launch, { port = 5173 } = {}) {
  const { preview } = await import('vite');
  const server = await preview({ root, preview: { host: '127.0.0.1', port, strictPort: true, open: false } });
  try {
    await launch(server);
  } finally {
    await server.close();
  }
}

async function main() {
  const root = path.resolve(__dirname, '..');
  if (process.argv.slice(2).some(arg => arg !== '--rebuild')) throw Error('Use npm run gui -- --rebuild, or npm run dev for development.');
  await ensureGuiBuild(root, () => {
    if (!process.env.npm_execpath) throw Error('Please launch with start-gui.bat or npm run gui.');
    return run(process.execPath, [process.env.npm_execpath, 'run', 'build'], { cwd: root });
  }, { rebuild: process.argv.includes('--rebuild') });

  // Retain the existing dev origin: localStorage contains users' save profiles,
  // controller mappings and panel preferences. Only the served assets change.
  await withGuiServer(root, () => launchElectron(root));
}

module.exports = { ensureGuiBuild, withGuiServer, launchElectron };
if (require.main === module) main().catch(error => {
  console.error('GUI startup failed:', error.message);
  if (/5173|EADDRINUSE/.test(error.message)) console.error('Close the previous GUI/dev server and try again.');
  process.exitCode = 1;
});
