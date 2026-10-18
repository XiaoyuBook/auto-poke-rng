const assert = require('node:assert/strict');
const { test } = require('node:test');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { ensureGuiBuild, withGuiServer } = require('../tools/start-gui.cjs');

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'auto-poke-gui-cache-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.mkdirSync(path.join(root, 'src'));
  fs.writeFileSync(path.join(root, 'src/main.tsx'), 'first version');
  let builds = 0;
  const build = async () => {
    builds++;
    fs.mkdirSync(path.join(root, 'dist/assets'), { recursive: true });
    fs.writeFileSync(path.join(root, 'dist/index.html'), '<script src="assets/app.js"></script>');
    fs.writeFileSync(path.join(root, 'dist/assets/app.js'), fs.readFileSync(path.join(root, 'src/main.tsx')));
  };
  return { root, build, get builds() { return builds; }, start: options => ensureGuiBuild(root, build, { log() {}, ...options }) };
}

test('normal repeated starts reuse the build; content changes rebuild even with an old timestamp', async t => {
  const app = fixture(t);
  assert.equal(await app.start(), true);
  assert.equal(await app.start(), false);
  assert.equal(app.builds, 1);
  const source = path.join(app.root, 'src/main.tsx');
  fs.writeFileSync(source, 'updated version');
  fs.utimesSync(source, new Date(0), new Date(0));
  assert.equal(await app.start(), true);
  assert.equal(fs.readFileSync(path.join(app.root, 'dist/assets/app.js'), 'utf8'), 'updated version');
  assert.equal(await app.start(), false);
});

test('added or deleted inputs, damaged output, and an explicit rebuild invalidate the cache', async t => {
  const app = fixture(t);
  await app.start();
  const added = path.join(app.root, 'src/theme.css');
  fs.writeFileSync(added, 'body {}');
  assert.equal(await app.start(), true);
  fs.unlinkSync(added);
  assert.equal(await app.start(), true);
  fs.writeFileSync(path.join(app.root, 'dist/assets/app.js'), 'other build');
  assert.equal(await app.start(), true);
  fs.unlinkSync(path.join(app.root, 'dist/assets/app.js'));
  assert.equal(await app.start(), true);
  assert.equal(await app.start({ rebuild: true }), true);
  assert.equal(await app.start(), false);
});

test('a failed build is reported and cannot certify incomplete output for the next start', async t => {
  const app = fixture(t);
  await app.start();
  fs.writeFileSync(path.join(app.root, 'src/main.tsx'), 'next version');
  await assert.rejects(ensureGuiBuild(app.root, async () => {
    fs.writeFileSync(path.join(app.root, 'dist/assets/app.js'), 'incomplete');
    throw Error('build failed');
  }, { log() {} }), /build failed/);
  assert.equal(await app.start(), true);
  assert.equal(fs.readFileSync(path.join(app.root, 'dist/assets/app.js'), 'utf8'), 'next version');
});

test('shared controller logic, build configuration, and upstream generator inputs invalidate the cache', async t => {
  const app = fixture(t);
  const files = ['shared/frlg-controller-options.cjs', 'vite.config.ts', 'package-lock.json',
    'tools/generate-bdsp-data.mjs', 'third_party/PokeFinder/data.txt'];
  for (const file of files) {
    fs.mkdirSync(path.dirname(path.join(app.root, file)), { recursive: true });
    fs.writeFileSync(path.join(app.root, file), 'version 1');
  }
  fs.writeFileSync(path.join(app.root, 'third_party/PokeFinder/manifest.json'), JSON.stringify({ hashes: { 'data.txt': 'test' } }));
  await app.start();
  for (const file of files) {
    fs.writeFileSync(path.join(app.root, file), 'version 2');
    assert.equal(await app.start(), true, file);
    assert.equal(await app.start(), false, file);
  }
});

for (const failed of [false, true]) test(`the GUI server releases its port after Electron ${failed ? 'fails' : 'exits'}`, async t => {
  const app = fixture(t);
  await app.start();
  let server, address;
  const result = withGuiServer(app.root, async active => {
    server = active;
    address = 'http://127.0.0.1:' + server.httpServer.address().port;
    assert.match(await (await fetch(address)).text(), /assets\/app.js/);
    if (failed) throw Error('Electron failed to launch');
  }, { port: 0 });
  if (failed) await assert.rejects(result, /Electron failed to launch/);
  else await result;
  assert.equal(server.httpServer.listening, false);
  await assert.rejects(fetch(address), /fetch failed/);
});
