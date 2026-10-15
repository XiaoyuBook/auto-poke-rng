const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const { createHash } = require('node:crypto');
const { zipSync } = require('fflate');
const { createScriptRepository, registerScriptRepository, unpackArchive, validateCatalog } = require('../electron/script-repository.cjs');
const { createScriptGate, initializeUserScripts, createScriptStorage } = require('../electron/script-storage.cjs');
const { createScriptStore } = require('../electron/script-files.cjs');
const { ScriptRunner } = require('../electron/script-runner.cjs');
const { EventEmitter } = require('node:events');
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
function pack(version = '1.0.0', contents = { '测试.txt': 'A 1\n', 'ImgLabel/宝可表.IL': '{"ImgBase64":"ABC","searchMethod":5}' }, extra = {}) {
  const files = Object.fromEntries(Object.entries(contents).map(([name,body]) => [name, Buffer.from(body)]));
  const manifest = { schemaVersion: 1, id: 'demo', installFolder: 'BDSP', name: '测试脚本包', authors: ['author'], description: '测试包', game: 'BDSP', version, minimumAppVersion: '0.1.0',
    files: Object.entries(files).map(([name,bytes]) => ({ path: name, sha256: hash(bytes), bytes: bytes.length })), ...extra };
  const bytes = Buffer.from(zipSync({ 'manifest.json': Buffer.from(JSON.stringify(manifest)), ...Object.fromEntries(Object.entries(files).map(([name,bytes]) => ['files/' + name, bytes])) }));
  return { manifest, bytes, catalog: { schemaVersion: 1, packages: [{ ...manifest, archive: `packages/demo/${version}.zip`, sha256: hash(bytes), bytes: bytes.length }] } };
}
async function fixture(t, options = {}) {
  const directory = await fs.mkdtemp(path.join(os.tmpdir(), 'poke-repository-'));
  const rootDirectory = path.join(directory, 'scripts'), logs = [], requests = [], gate = createScriptGate();
  let remote = pack(), offline = false, busy = false;
  const serviceOptions = { rootDirectory, userData: directory, appVersion: '0.1.0', bundledCatalog: null, gate, log: message => logs.push(message), isBusy: () => busy,
    fetch: async url => { requests.push(url); if (offline) throw Error('offline'); return new Response(url.endsWith('catalog.json') ? JSON.stringify(remote.catalog) : remote.bytes); }, ...options };
  const service = createScriptRepository(serviceOptions);
  t.after(() => fs.rm(directory, { recursive: true, force: true }));
  const install = async bytes => service.apply({ token: (await service.planArchive(bytes)).token, policy: 'keep' });
  return { directory, rootDirectory, service, serviceOptions, gate, logs, requests, install, setRemote: value => { remote = value; }, offline: () => { offline = true; }, busy: value => { busy = value; },
    read: name => fs.readFile(path.join(rootDirectory, 'BDSP', name), 'utf8'), write: async (name,body) => { const file = path.join(rootDirectory, 'BDSP', name); await fs.mkdir(path.dirname(file), { recursive: true }); await fs.writeFile(file, body); } };
}
test('official catalog downloads a verified complete txt package and execution accepts it', async t => {
  const f = await fixture(t);
  assert.equal((await f.service.state()).cached, false);
  await f.service.refresh();
  const plan = await f.service.prepare('demo');
  assert.equal(plan.changes.length, 2); assert.deepEqual(plan.conflicts, []);
  const result = await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(result.state.installed[0].version, '1.0.0');
  assert.equal(result.backupPath, null);
  const listing = await createScriptStore(f.rootDirectory).list();
  assert.equal(listing.files[0].path, 'BDSP/测试.txt');
  const runner = new ScriptRunner({ controller: new EventEmitter(), rootDirectory: f.rootDirectory, emit: () => {} });
  assert.equal((await runner.validate({ path: listing.files[0].path, text: listing.files[0].body })).valid, true);
  assert.equal((await runner.resolveScript('BDSP/测试.rng')).absolute, path.join(f.rootDirectory, 'BDSP/测试.txt'));
  assert.ok(f.requests.every(url => url.startsWith('https://raw.githubusercontent.com/XiaoyuBook/auto-poke-rng-scripts/main/')));
  assert.ok(f.logs.some(message => message.includes('已安装')));
});
test('offline startup retains the cached catalog and existing scripts', async t => {
  const f = await fixture(t); await f.service.refresh(); await f.install(pack().bytes); f.offline();
  const restarted = createScriptRepository(f.serviceOptions);
  assert.equal((await restarted.state()).packages.length, 1);
  await assert.rejects(restarted.refresh(), /无法连接官方脚本仓库/);
  assert.equal((await restarted.state()).installed.length, 1);
  assert.equal(await f.read('测试.txt'), 'A 1\n');
});
test('installed per-file categories reach script pickers and survive a local rename', async t => {
  const f = await fixture(t), contents = { 'one.txt': 'A 1\n', 'two.txt': 'B 1\n' };
  const original = pack('1.0.0', contents);
  const categorized = pack('1.0.0', contents, { installFolder: '珍钻复刻/自定义分类', files: original.manifest.files.map((file, index) => ({ ...file, category: index === 0 ? '测种脚本' : '过帧脚本' })) });
  await f.install(categorized.bytes);
  const store = createScriptStore(f.rootDirectory), listing = await store.list();
  assert.deepEqual(listing.files.map(file => [file.name, file.category]), [['one', '测种脚本'], ['two', '过帧脚本']]);
  const single = pack('1.0.0', { 'seed.txt': 'A 1\n' });
  await f.install(pack('1.0.0', { 'seed.txt': 'A 1\n' }, { id: 'seed-only', installFolder: '珍钻复刻/单类脚本', files: single.manifest.files.map(file => ({ ...file, category: '测种脚本' })) }).bytes);
  const seed = await store.read('珍钻复刻/单类脚本/seed.txt');
  const renamed = await store.save({ ...seed, name: 'renamed', expectedRevision: seed.revision });
  assert.equal((await store.list()).files.find(file => file.path === renamed.path).category, '测种脚本');
});
test('local script and label edits are preserved while unmodified files update', async t => {
  const f = await fixture(t); await f.install(pack().bytes);
  await f.write('测试.txt', 'B 2\n'); await f.write('ImgLabel/宝可表.IL', 'my-label'); await f.write('用户文件.txt', 'user');
  const next = pack('1.1.0', { '测试.txt': 'X 1\n', 'ImgLabel/宝可表.IL': '{"ImgBase64":"NEW","searchMethod":5}', '新增.txt': 'Y 1\n' });
  const plan = await f.service.planArchive(next.bytes);
  assert.deepEqual(plan.conflicts.sort(), ['ImgLabel/宝可表.IL', '测试.txt'].sort());
  const result = await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(result.kept, 2); assert.equal(result.state.installed[0].modified, true);
  assert.equal(await f.read('测试.txt'), 'B 2\n'); assert.equal(await f.read('ImgLabel/宝可表.IL'), 'my-label');
  assert.equal(await f.read('新增.txt'), 'Y 1\n'); assert.equal(await f.read('用户文件.txt'), 'user');
  assert.equal(await fs.readFile(path.join(result.backupPath, '测试.txt'), 'utf8'), 'B 2\n');
});
test('explicit replacement backs up edits; removed upstream files do not erase unrelated files', async t => {
  const f = await fixture(t); await f.install(pack().bytes); await f.write('测试.txt', 'local'); await f.write('custom.txt', 'custom');
  const plan = await f.service.planArchive(pack('1.1.0', { '测试.txt': 'B 1\n' }).bytes);
  assert.ok(plan.changes.some(change => change.path.endsWith('.IL') && change.action === 'remove'));
  const result = await f.service.apply({ token: plan.token, policy: 'replace' });
  assert.equal(await f.read('测试.txt'), 'B 1\n'); assert.equal(await f.read('custom.txt'), 'custom');
  await assert.rejects(f.read('ImgLabel/宝可表.IL'), { code: 'ENOENT' });
  assert.equal(await fs.readFile(path.join(result.backupPath, '测试.txt'), 'utf8'), 'local');
});
test('locally deleted files are not resurrected under keep policy', async t => {
  const f = await fixture(t); await f.install(pack().bytes);
  await fs.unlink(path.join(f.rootDirectory, 'BDSP/测试.txt'));
  const plan = await f.service.planArchive(pack('1.1.0').bytes);
  assert.ok(plan.conflicts.includes('测试.txt'));
  await f.service.apply({ token: plan.token, policy: 'keep' });
  await assert.rejects(f.read('测试.txt'), { code: 'ENOENT' });
});
test('unmanaged existing files require a conflict choice and survive default installation', async t => {
  const f = await fixture(t); await f.write('测试.txt', 'personal');
  const plan = await f.service.planArchive(pack().bytes);
  assert.deepEqual(plan.conflicts, ['测试.txt']);
  await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(await f.read('测试.txt'), 'personal');
});
test('changed files, active execution, and invalidated previews cannot be applied', async t => {
  const f = await fixture(t); const initial = await f.service.planArchive(pack().bytes);
  f.busy(true); await assert.rejects(f.service.apply({ token: initial.token, policy: 'keep' }), /停止脚本/); f.busy(false);
  await f.write('new.txt', 'new');
  await assert.rejects(f.service.apply({ token: initial.token, policy: 'replace' }), /本地文件已变化/);
  const newer = await f.service.planArchive(pack().bytes);
  await assert.rejects(f.service.apply({ token: initial.token, policy: 'keep' }), /过期/);
  await f.service.apply({ token: newer.token, policy: 'keep' });
  await assert.rejects(f.service.planArchive(pack('0.9.0').bytes), /降级/);
});
test('failed final rename restores original scripts and releases the write gate', async t => {
  let fail = false;
  const f = await fixture(t, { rename: async (from,to) => { if (fail && from.includes(path.sep + 'staging' + path.sep)) throw Error('disk failure'); await fs.rename(from,to); } });
  await f.install(pack().bytes); fail = true;
  const plan = await f.service.planArchive(pack('1.1.0', { '测试.txt': 'B 1\n' }).bytes);
  await assert.rejects(f.service.apply({ token: plan.token, policy: 'replace' }), /disk failure/);
  assert.equal(await f.read('测试.txt'), 'A 1\n'); assert.equal(f.gate.busy, false);
  assert.equal((await f.service.state()).installed[0].version, '1.0.0');
});

test('installation transactions stay on the script disk instead of the profile disk', async t => {
  const f = await fixture(t, { rename: async (from, to) => {
    assert.ok(from.startsWith(f.rootDirectory + path.sep) && to.startsWith(f.rootDirectory + path.sep), 'cross-volume rename would fail with EXDEV');
    await fs.rename(from, to);
  } });
  await f.install(pack().bytes);
  await f.install(pack('1.1.0').bytes);
  assert.equal((await createScriptStore(f.rootDirectory).list()).files.length, 1, 'transaction backups must not appear in the script library');
});

test('independent nested packages install, update and remain discoverable without overlapping ownership', async t => {
  const f = await fixture(t);
  const one = pack('0.0.2', { '测试.txt': 'A 1\n' }, { installFolder: '珍钻复刻/测种' });
  const two = pack('0.0.2', { '测试.txt': 'B 1\n' }, { id: 'other', installFolder: '珍钻复刻/美梦神' });
  await f.install(one.bytes); await f.install(two.bytes);
  assert.equal((await f.service.state()).installed.length, 2);
  await f.install(pack('0.0.3', { '测试.txt': 'X 1\n' }, { installFolder: '珍钻复刻/测种' }).bytes);
  assert.equal(await fs.readFile(path.join(f.rootDirectory, '珍钻复刻/美梦神/测试.txt'), 'utf8'), 'B 1\n');
  await assert.rejects(f.service.planArchive(pack('0.0.2', undefined, { installFolder: '珍钻复刻' }).bytes), /重叠|其他脚本包/);
  await assert.rejects(f.service.planArchive(pack('0.0.2', undefined, { installFolder: '珍钻复刻/测种/子目录' }).bytes), /重叠|其他脚本包/);
  const ancestor = { ...one.catalog.packages[0], installFolder: '珍钻复刻' };
  assert.throws(() => validateCatalog({ schemaVersion: 1, packages: [ancestor, two.catalog.packages[0]] }), /重复|重叠/);
});

test('split packages migrate only declared old files, preserve personal labels and resolve old txt/rng paths', async t => {
  const f = await fixture(t);
  await f.write('测试.txt', 'B 2\n'); await f.write('ImgLabel/宝可表.IL', 'personal label'); await f.write('ImgLabel/无关.IL', 'unrelated');
  const item = pack('0.0.2', undefined, { installFolder: '珍钻复刻/红圣菇', legacyPaths: { '测试.txt': 'BDSP/测试.txt', 'ImgLabel/宝可表.IL': 'BDSP/ImgLabel/宝可表.IL' } });
  const plan = await f.service.planArchive(item.bytes);
  assert.deepEqual(plan.conflicts.sort(), ['ImgLabel/宝可表.IL', '测试.txt'].sort());
  assert.equal(plan.migrations.length, 2);
  await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(await fs.readFile(path.join(f.rootDirectory, '珍钻复刻/红圣菇/ImgLabel/宝可表.IL'), 'utf8'), 'personal label');
  assert.equal(await f.read('ImgLabel/无关.IL'), 'unrelated');
  assert.equal(await f.read('测试.txt'), 'B 2\n');
  const runner = new ScriptRunner({ rootDirectory: f.rootDirectory });
  for (const old of ['BDSP/测试.txt', 'BDSP/测试.rng']) assert.equal((await runner.resolveScript(old)).absolute, path.join(f.rootDirectory, '珍钻复刻/红圣菇/测试.txt'));
  const listing = await createScriptStore(f.rootDirectory).list();
  assert.deepEqual(listing.files.map(file => file.path), ['珍钻复刻/红圣菇/测试.txt']);
  assert.equal(listing.aliases['BDSP/测试.txt'], '珍钻复刻/红圣菇/测试.txt');
});

test('splitting a managed package respects deliberately deleted old files', async t => {
  const f = await fixture(t); await f.install(pack().bytes);
  await fs.unlink(path.join(f.rootDirectory, 'BDSP/ImgLabel/宝可表.IL'));
  const item = pack('0.0.2', undefined, { id: 'split', installFolder: '珍钻复刻/测种', legacyPaths: { '测试.txt': 'BDSP/测试.txt', 'ImgLabel/宝可表.IL': 'BDSP/ImgLabel/宝可表.IL' } });
  const plan = await f.service.planArchive(item.bytes);
  assert.deepEqual(plan.conflicts, ['ImgLabel/宝可表.IL']);
  await f.service.apply({ token: plan.token, policy: 'keep' });
  await assert.rejects(fs.stat(path.join(f.rootDirectory, '珍钻复刻/测种/ImgLabel/宝可表.IL')), { code: 'ENOENT' });
});

test('legacy changes after preview invalidate migration and replacing keeps the source backup', async t => {
  const f = await fixture(t); await f.write('测试.txt', 'personal');
  const item = pack('0.0.2', { '测试.txt': 'A 1\n' }, { installFolder: '珍钻复刻/测种', legacyPaths: { '测试.txt': 'BDSP/测试.txt' } });
  let plan = await f.service.planArchive(item.bytes); await f.write('测试.txt', 'new personal');
  await assert.rejects(f.service.apply({ token: plan.token, policy: 'keep' }), /旧目录.*变化/);
  plan = await f.service.planArchive(item.bytes); await f.service.apply({ token: plan.token, policy: 'replace' });
  assert.equal(await fs.readFile(path.join(f.rootDirectory, '珍钻复刻/测种/测试.txt'), 'utf8'), 'A 1\n');
  assert.equal(await f.read('测试.txt'), 'new personal');
});

test('changing the script root invalidates old install previews and new installs use the new disk', async t => {
  const f = await fixture(t), storage = await createScriptStorage({ userData: f.directory, gate: f.gate });
  const service = createScriptRepository({ ...f.serviceOptions, rootDirectory: storage.getRoot });
  const preview = await service.planArchive(pack().bytes);
  const target = path.join(f.directory, 'custom'); await fs.mkdir(target);
  await storage.migrate((await storage.prepare(target)).token);
  await assert.rejects(service.apply({ token: preview.token, policy: 'keep' }), /过期/);
  const next = await service.planArchive(pack().bytes); await service.apply({ token: next.token, policy: 'keep' });
  assert.equal((await service.state()).rootPath, target);
  await assert.rejects(f.read('测试.txt'), { code: 'ENOENT' });
});

test('nested parent junctions and package ownership changes after preview are rejected', async t => {
  const f = await fixture(t), outside = path.join(f.directory, 'outside');
  await fs.mkdir(outside); await fs.mkdir(f.rootDirectory);
  await fs.symlink(outside, path.join(f.rootDirectory, '珍钻复刻'), 'junction');
  const child = pack('0.0.2', undefined, { installFolder: '珍钻复刻/测种' });
  await assert.rejects(f.service.planArchive(child.bytes), /链接/);
  await fs.rmdir(path.join(f.rootDirectory, '珍钻复刻'));
  const preview = await f.service.planArchive(child.bytes);
  const other = createScriptRepository(f.serviceOptions);
  const parent = await other.planArchive(pack('0.0.2', undefined, { id: 'parent', installFolder: '珍钻复刻' }).bytes);
  await other.apply({ token: parent.token, policy: 'keep' });
  await assert.rejects(f.service.apply({ token: preview.token, policy: 'keep' }), /重叠/);
});

test('interrupted nested installs restore from the same-disk journal', async t => {
  const f = await fixture(t); await f.install(pack('0.0.2', undefined, { installFolder: '珍钻复刻/测种' }).bytes);
  const directory = path.join(f.rootDirectory, '.rng-repository'), target = path.join(f.rootDirectory, '珍钻复刻/测种');
  await fs.mkdir(path.join(directory, 'staging/pending'));
  await fs.rename(target, path.join(directory, 'backups/pending'));
  await fs.writeFile(path.join(directory, 'install-pending.json'), JSON.stringify({ folder: '珍钻复刻/测种', backup: 'pending', stage: 'pending', transaction: 'pending' }));
  assert.equal((await createScriptRepository(f.serviceOptions).state()).installed.length, 1);
  assert.equal(await fs.readFile(path.join(target, '测试.txt'), 'utf8'), 'A 1\n');
});
test('archive and version validation fail before creating installed files', async t => {
  const f = await fixture(t), input = pack();
  await assert.rejects(f.service.planArchive(pack('1.0.0', undefined, { minimumAppVersion: '99.0.0' }).bytes), /需要/);
  assert.throws(() => unpackArchive(zipSync({ '../escape.txt': Buffer.from('bad') })), /路径/);
  assert.throws(() => unpackArchive(zipSync({ 'manifest.json': Buffer.from(JSON.stringify(input.manifest)), 'files/测试.txt': Buffer.from('wrong') })), /校验失败/);
  assert.throws(() => unpackArchive(pack('1.0.0', { 'script.exe': 'bad', '测试.txt': 'A 1' }).bytes), /资源路径/);
  const broken = pack(); broken.bytes[0] ^= 1; f.setRemote(broken);
  await f.service.refresh(); await assert.rejects(f.service.prepare('demo'), /下载校验失败/);
  assert.deepEqual((await f.service.state()).installed, []);
});
test('package directory symlinks are rejected without changing their target', async t => {
  const f = await fixture(t), outside = path.join(f.directory, 'outside');
  await fs.mkdir(outside); await fs.mkdir(f.rootDirectory); await fs.writeFile(path.join(outside, '测试.txt'), 'untouched');
  await fs.symlink(outside, path.join(f.rootDirectory, 'BDSP'), 'junction');
  await assert.rejects(f.service.planArchive(pack().bytes), /不允许链接/);
  assert.equal(await fs.readFile(path.join(outside, '测试.txt'), 'utf8'), 'untouched');
});
test('fresh user profiles stay empty until a script package installation is confirmed', async t => {
  const f = await fixture(t, { bundledCatalog: require('../resources/script-catalog.json') });
  assert.equal(await initializeUserScripts(f.directory), f.rootDirectory);
  assert.deepEqual(await fs.readdir(f.rootDirectory), []);
  const state = await f.service.state();
  assert.equal(state.packages.length, require('../resources/script-catalog.json').packages.length);
  assert.deepEqual(state.installed, []);
  await f.service.refresh();
  const preview = await f.service.prepare('demo');
  assert.deepEqual((await createScriptStore(f.rootDirectory).list()).files, []);
  await f.service.apply({ token: preview.token, policy: 'keep' });
  assert.equal((await createScriptStore(f.rootDirectory).list()).files.length, 1);
});

test('an absent legacy folder initializes empty and a later folder never seeds that profile', async t => {
  const f = await fixture(t), legacy = path.join(f.directory, 'old-application', 'scripts');
  await initializeUserScripts(f.directory, legacy);
  assert.deepEqual(await fs.readdir(f.rootDirectory), []);
  await fs.mkdir(legacy, { recursive: true }); await fs.writeFile(path.join(legacy, 'late.txt'), 'A 1');
  await initializeUserScripts(f.directory, legacy);
  assert.deepEqual(await fs.readdir(f.rootDirectory), []);
});

test('first-run migration copies local changes once and never rewrites the old library', async t => {
  const f = await fixture(t), legacy = path.join(f.directory, 'legacy');
  await fs.mkdir(path.join(legacy, 'BDSP'), { recursive: true }); await fs.writeFile(path.join(legacy, 'BDSP/local.txt'), 'personal');
  await fs.mkdir(path.join(legacy, 'BDSP/ImgLabel')); await fs.writeFile(path.join(legacy, 'BDSP/ImgLabel/local.IL'), 'personal label');
  assert.equal(await initializeUserScripts(f.directory, legacy), f.rootDirectory);
  assert.equal(await f.read('local.txt'), 'personal');
  assert.equal(await f.read('ImgLabel/local.IL'), 'personal label');
  await fs.writeFile(path.join(legacy, 'BDSP/local.txt'), 'new distribution');
  await initializeUserScripts(f.directory, legacy);
  assert.equal(await f.read('local.txt'), 'personal');
  await f.write('local.txt', 'edited');
  assert.equal(await fs.readFile(path.join(legacy, 'BDSP/local.txt'), 'utf8'), 'new distribution');
  await fs.unlink(path.join(f.rootDirectory, 'BDSP/local.txt'));
  await fs.unlink(path.join(f.rootDirectory, 'BDSP/ImgLabel/local.IL'));
  await initializeUserScripts(f.directory, legacy);
  await assert.rejects(f.read('local.txt'), { code: 'ENOENT' });
  await assert.rejects(f.read('ImgLabel/local.IL'), { code: 'ENOENT' });
});
test('shared write gate queues saves and remains locked until all writes finish', async () => {
  const gate = createScriptGate(), trace = []; let release;
  const first = gate.run(async () => { trace.push('start'); await new Promise(resolve => { release = resolve; }); trace.push('end'); });
  const second = gate.run(async () => trace.push('save'));
  await new Promise(setImmediate); assert.equal(gate.busy, true); assert.deepEqual(trace, ['start']);
  release(); await first; await second; assert.deepEqual(trace, ['start','end','save']); assert.equal(gate.busy, false);
});
test('restart restores a backup if interrupted between the two directory renames', async t => {
  const f = await fixture(t); await f.install(pack().bytes);
  const stateDirectory = path.join(f.directory, 'script-repository');
  const backup = path.join(stateDirectory, 'backups/interrupted-backup');
  const stage = path.join(stateDirectory, 'staging/interrupted-stage');
  await fs.mkdir(path.dirname(backup), { recursive: true });
  await fs.mkdir(stage, { recursive: true }); await fs.writeFile(path.join(stage, '测试.txt'), 'partial');
  await fs.rename(path.join(f.rootDirectory, 'BDSP'), backup);
  await fs.writeFile(path.join(stateDirectory, 'install-pending.json'), JSON.stringify({ folder: 'BDSP', stage: 'interrupted-stage', backup: 'interrupted-backup', transaction: 'interrupted' }));
  const restarted = createScriptRepository(f.serviceOptions);
  assert.equal((await restarted.state()).installed[0].version, '1.0.0');
  assert.equal(await f.read('测试.txt'), 'A 1\n');
  await assert.rejects(fs.stat(stage), { code: 'ENOENT' });
});
test('migration failures leave no partially initialized user script library', async t => {
  const f = await fixture(t), legacy = path.join(f.directory, 'legacy'), outside = path.join(f.directory, 'outside');
  await fs.mkdir(legacy); await fs.mkdir(outside); await fs.writeFile(path.join(legacy, 'local.txt'), 'personal');
  await fs.symlink(outside, path.join(legacy, 'linked'), 'junction');
  await assert.rejects(initializeUserScripts(f.directory, legacy), /包含链接/);
  await assert.rejects(fs.stat(f.rootDirectory), { code: 'ENOENT' });
  assert.equal(await fs.readFile(path.join(legacy, 'local.txt'), 'utf8'), 'personal');
});
test('case-only filename collisions cannot silently overwrite local files on Windows', async t => {
  const f = await fixture(t); await f.write('TEST.txt', 'my script');
  await assert.rejects(f.service.planArchive(pack('1.0.0', { 'test.txt': 'upstream' }).bytes), /大小写冲突/);
  assert.equal(await f.read('TEST.txt'), 'my script');
});
test('repository IPC rejects other windows and subframes before downloads or dialogs', async t => {
  const f = await fixture(t), handlers = {}, sender = { mainFrame: {} }; let dialogs = 0;
  registerScriptRepository({ ...f.serviceOptions, ipcMain: { handle: (name,fn) => { handlers[name] = fn; } }, getMainWindow: () => ({ webContents: sender }), dialog: { showOpenDialog: async () => { dialogs++; return { canceled: true }; } } });
  for (const handler of Object.values(handlers)) {
    await assert.rejects(handler({ sender: {}, senderFrame: {} }), /Unknown/);
    await assert.rejects(handler({ sender, senderFrame: {} }), /Unknown/);
  }
  assert.deepEqual(f.requests, []); assert.equal(dialogs, 0);
  assert.equal(await handlers['script-repository:import']({ sender, senderFrame: sender.mainFrame }), null);
});

test('malformed package identifiers and imprecise versions are rejected', () => {
  for (const extra of [{ id: undefined }, { id: null }, { version: '9007199254740993.0.0' }]) {
    assert.throws(() => unpackArchive(pack('1.0.0', undefined, extra).bytes), /描述无效/);
  }
});

test('updates preserve personal files whose names shadow object properties', async t => {
  const f = await fixture(t); await f.write('__proto__', 'personal metadata');
  await f.install(pack().bytes);
  assert.equal(await f.read('__proto__'), 'personal metadata');
});

test('case aliases in ancestor directories are rejected before installation', async t => {
  assert.throws(() => unpackArchive(pack('1.0.0', { 'Foo/a.txt': 'A 1', 'foo/b.txt': 'B 1' }).bytes), /大小写/);
  const f = await fixture(t); await f.write('User/local.txt', 'personal');
  await assert.rejects(f.service.planArchive(pack('1.0.0', { 'user/new.txt': 'A 1' }).bytes), /大小写/);
  assert.equal(await f.read('User/local.txt'), 'personal');
});

test('blocked raw downloads fall back to the official GitHub API for index and archive', async t => {
  const input = pack(), requests = [];
  const f = await fixture(t, { fetch: async (url, options) => {
    requests.push(url);
    if (url.startsWith('https://raw.githubusercontent.com/')) throw new TypeError('fetch failed');
    assert.ok(url.startsWith('https://api.github.com/repos/XiaoyuBook/auto-poke-rng-scripts/contents/'));
    assert.equal(options.headers.Accept, 'application/vnd.github.raw+json');
    return new Response(url.includes('catalog.json') ? JSON.stringify(input.catalog) : input.bytes);
  } });
  await f.service.refresh();
  const plan = await f.service.prepare('demo');
  await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(await f.read('测试.txt'), 'A 1\n');
  assert.equal(requests.length, 4);
});

test('network failures have an actionable Chinese error and preserve cached packages', async t => {
  const f = await fixture(t); await f.service.refresh(); f.offline();
  await assert.rejects(f.service.refresh(), /无法连接官方脚本仓库.*系统代理.*重试/);
  assert.equal((await f.service.state()).packages[0].id, 'demo');
});

test('bundled catalog makes first offline browsing possible without claiming a current index', async t => {
  const bundledCatalog = require('../resources/script-catalog.json');
  const f = await fixture(t, { bundledCatalog }); f.offline();
  const initial = await f.service.state();
  assert.equal(initial.cached, false); assert.equal(initial.catalogSource, 'bundled');
  assert.match(initial.categoryReadmes['撞帧脚本'], /撞帧脚本/);
  assert.equal(initial.packages[0].name, require('../resources/script-catalog.json').packages[0].name);
  assert.equal(initial.packages.flatMap(item => item.files).filter(file => file.path.endsWith('.txt')).length, 22);
  await assert.rejects(f.service.refresh(), /无法连接/);
  assert.deepEqual((await f.service.state()).packages, initial.packages);
});

test('old remote catalogs retain bundled category guides during transition', async t => {
  const bundledCatalog = require('../resources/script-catalog.json');
  const f = await fixture(t, { bundledCatalog });
  await f.service.refresh();
  const state = await f.service.state();
  assert.equal(state.packages.length, 1);
  assert.deepEqual(state.categoryReadmes, bundledCatalog.categoryReadmes);
});

test('Gitee channel persists, isolates its catalog, and never changes installed files', async t => {
  const f = await fixture(t); await f.service.refresh(); await f.install(pack().bytes);
  await f.write('测试.txt', 'personal');
  const plan = await f.service.prepare('demo');
  assert.equal((await f.service.setChannel('gitee')).cached, false);
  await assert.rejects(f.service.apply({ token: plan.token, policy: 'replace' }), /过期/);
  f.setRemote(pack('1.1.0')); await f.service.refresh();
  assert.ok(f.requests.at(-1).startsWith('https://gitee.com/shekongsk/auto-poke-rng-scripts/raw/main/'));
  const restarted = createScriptRepository(f.serviceOptions);
  assert.equal((await restarted.state()).channel, 'gitee');
  assert.equal((await restarted.state()).packages[0].version, '1.1.0');
  assert.equal((await restarted.setChannel('github')).packages[0].version, '1.0.0');
  assert.equal(await f.read('测试.txt'), 'personal');
  await assert.rejects(restarted.setChannel('untrusted'), /渠道无效/);
});

test('Gitee public downloads follow the official raw CDN redirect and verify the archive', async t => {
  const input = pack(), requests = [];
  const f = await fixture(t, { fetch: async (url, options) => {
    requests.push({ url, options });
    const destination = new URL(url);
    if (destination.hostname === 'gitee.com') {
      destination.hostname = 'raw.giteeusercontent.com';
      destination.search = '?metadata=public-download&signature=test';
      return new Response(null, { status: 302, headers: { location: destination.href } });
    }
    assert.equal(destination.hostname, 'raw.giteeusercontent.com');
    return new Response(destination.pathname.endsWith('catalog.json') ? JSON.stringify(input.catalog) : input.bytes);
  } });
  await f.service.setChannel('gitee');
  await f.service.refresh();
  const plan = await f.service.prepare('demo');
  await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(await f.read('测试.txt'), 'A 1\n');
  assert.equal(requests.length, 4);
  assert.ok(requests.every(request => request.options.redirect === 'manual'));
  assert.equal(requests[0].options.signal, requests[1].options.signal);
  assert.equal(requests[2].options.signal, requests[3].options.signal);
});

test('Gitee redirects cannot leave the exact HTTPS repository resource or loop', async t => {
  const raw = 'https://raw.giteeusercontent.com/shekongsk/auto-poke-rng-scripts/raw/main/catalog.json';
  for (const location of [undefined, raw.replace('https:', 'http:'), raw.replace('.com/', '.com.evil.example/'), raw.replace('/shekongsk/', '/another-owner/'), raw.replace('catalog.json', 'other.json'), raw.replace('https://', 'https://user:pass@'), raw + '#fragment', raw.replace('.com/', '.com:8443/')]) {
    const requests = [];
    const f = await fixture(t, { fetch: async url => {
      requests.push(url);
      return new Response(null, { status: 302, headers: location ? { location } : {} });
    } });
    await f.service.setChannel('gitee');
    await assert.rejects(f.service.refresh(), /无法连接官方脚本仓库/);
    assert.equal(requests.length, 1);
    assert.deepEqual((await f.service.state()).packages, []);
  }
  let requests = 0;
  const f = await fixture(t, { fetch: async () => {
    requests++;
    return new Response(null, { status: 302, headers: { location: raw } });
  } });
  await f.service.setChannel('gitee');
  await assert.rejects(f.service.refresh(), /无法连接官方脚本仓库/);
  assert.equal(requests, 2);
});

test('details verify the archive without staging, installing, or invalidating an install preview', async t => {
  const f = await fixture(t); await f.service.refresh();
  const plan = await f.service.prepare('demo'), count = f.requests.length;
  const details = await f.service.details('demo');
  assert.equal(details.files.length, 2); assert.equal(f.requests.length, count);
  await assert.rejects(f.read('测试.txt'), { code: 'ENOENT' });
  await f.service.apply({ token: plan.token, policy: 'keep' });
  assert.equal(await f.read('测试.txt'), 'A 1\n');
});
