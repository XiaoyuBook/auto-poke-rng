// Explicit staging keeps the frozen Python oracle and developer SDKs out of the app.
const fs = require('node:fs'), path = require('node:path');
const { once } = require('node:events');
const { finished } = require('node:stream/promises');
const { Zip, ZipDeflate } = require('fflate');
const { root, appEntries, nodePackages, runtimeEntries, files, run, visualStudio, json, sha256,
  checkProductionFiles, checkAppRequires } = require('./release-common.cjs');
const { audit } = require('./audit-release.cjs');
const { runtimeExecutable } = require('../electron/runtime-path.cjs');

async function zipDirectory(directory, destination) {
  const output = fs.createWriteStream(destination, { flags: 'wx' });
  const complete = finished(output);
  const zip = new Zip((error, data, final) => {
    if (error) output.destroy(error);
    else { output.write(data); if (final) output.end(); }
  });
  for (const name of files(directory)) {
    const entry = new ZipDeflate(path.basename(directory) + '/' + name, { level: 6, mtime: new Date('2026-01-01T00:00:00Z') });
    zip.add(entry);
    for await (const chunk of fs.createReadStream(path.join(directory, name))) {
      entry.push(chunk);
      if (output.writableNeedDrain) await once(output, 'drain');
    }
    entry.push(new Uint8Array(), true);
  }
  zip.end(); await complete;
}
function copy(from, to) {
  fs.mkdirSync(path.dirname(to), { recursive: true });
  fs.cpSync(from, to, { recursive: true, errorOnExist: true, force: false });
}
function addLicenses(destination, pkg) {
  const native = {
    'runtime/LICENSE.GPL-3.0.txt': 'runtime-GPL-3.0.txt',
    'runtime/THIRD_PARTY.md': 'runtime-THIRD_PARTY.md',
    'third_party/PokeFinder/LICENSE': 'PokeFinder-LICENSE.txt',
    'third_party/bdsp-automation-reference/LICENSE.txt': 'auto-bdsp-rng-LICENSE.txt',
    '.deps/opencv/build/LICENSE': 'OpenCV-LICENSE.txt',
    '.deps/opencv/build/etc/licenses': 'opencv-dependencies',
    'resources/licenses/nlohmann-json-LICENSE.txt': 'nlohmann-json-LICENSE.txt',
    'resources/licenses/cpp-httplib-LICENSE.txt': 'cpp-httplib-LICENSE.txt',
  };
  for (const [from, to] of Object.entries(native)) copy(path.join(root, from), path.join(destination, to));
  const seen = new Set(), packages = [];
  function visit(name) {
    if (seen.has(name)) return;
    seen.add(name);
    const folder = path.join(root, 'node_modules', name), info = JSON.parse(fs.readFileSync(path.join(folder, 'package.json')));
    const notices = fs.readdirSync(folder).filter(file => /^(license|licence|copying|notice)(?:\.|$)/i.test(file) && fs.statSync(path.join(folder, file)).isFile());
    if (!notices.length) throw Error('Missing third-party license for bundled Node/React dependency ' + name);
    for (const file of notices) copy(path.join(folder, file), path.join(destination, 'javascript', name.replaceAll('/', '_') + '-' + info.version + '-' + file));
    packages.push({ name, version: info.version, license: info.license, repository: info.repository, notices });
    for (const dependency of Object.keys(info.dependencies || {})) visit(dependency);
  }
  for (const name of Object.keys(pkg.dependencies).filter(name => !['electron', '@vitejs/plugin-react'].includes(name))) visit(name);
  json(path.join(destination, 'javascript-components.json'), packages);
}
async function main() {
  if (process.platform !== 'win32' || process.arch !== 'x64') throw Error('Build this release on Windows x64.');
  const pkg = require('../package.json'), electronVersion = require('electron/package.json').version;
  const { packager } = await import('@electron/packager');
  const vs = visualStudio(), revision = run('git', ['rev-parse', 'HEAD']);
  const dirty = Boolean(run('git', ['status', '--porcelain', '--untracked-files=no']));
  const releases = path.join(root, 'release'); fs.mkdirSync(releases, { recursive: true });
  const build = fs.mkdtempSync(path.join(releases, pkg.version + '-win-x64-'));
  const stage = fs.mkdtempSync(path.join(build, 'staging-')), app = path.join(stage, 'app'), runtime = path.join(stage, 'runtime'), licenses = path.join(stage, 'licenses');
  fs.mkdirSync(app);
  for (const name of appEntries) copy(path.join(root, name), path.join(app, name));
  const dependencies = {};
  for (const name of nodePackages) {
    const info = require(path.join(root, 'node_modules', name, 'package.json'));
    if (Object.keys(info.dependencies || {}).length) throw Error('Review new transitive production dependency: ' + name);
    dependencies[name] = info.version;
    copy(path.join(root, 'node_modules', name), path.join(app, 'node_modules', name));
  }
  json(path.join(app, 'package.json'), { name: pkg.name, version: pkg.version, description: pkg.description, main: pkg.main, private: true, dependencies });
  const selectedRuntime = path.dirname(runtimeExecutable());
  for (const name of runtimeEntries) copy(path.join(selectedRuntime, name), path.join(runtime, name));
  if (fs.existsSync(path.join(selectedRuntime, 'build-identity.json'))) copy(path.join(selectedRuntime, 'build-identity.json'), path.join(runtime, 'build-identity.json'));
  addLicenses(licenses, pkg);
  const crt = fs.readdirSync(vs.redist).filter(name => name.endsWith('.dll'));
  for (const name of crt) copy(path.join(vs.redist, name), path.join(runtime, name));
  const metadata = { schema: 1, version: pkg.version, revision, dirty, electronVersion,
    platform: 'win32', arch: 'x64', packager: '20.3.0', asar: false,
    vcRedist: { version: vs.version, files: crt, source: 'Visual Studio VC/Redist/MSVC/<version>/x64/Microsoft.VC143.CRT',
      terms: 'https://learn.microsoft.com/visualstudio/releases/2022/redistribution',
      deployment: 'https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files' },
    source: dirty ? 'Review build; tracked worktree changes present. Rebuild after committing for matching source archive.' : 'Corresponding repository source ZIP beside the application ZIP; includes build scripts, frozen references and manifests. Python references are not runtime inputs.' };
  json(path.join(licenses, 'build.json'), metadata);
  checkProductionFiles(stage); checkAppRequires(app);
  // Physical files are intentional: C++ reads builtin ECS scripts by their filesystem paths.
  const outputs = await packager({ dir: app, name: 'Auto Poke RNG', executableName: 'Auto Poke RNG',
    platform: 'win32', arch: 'x64', electronVersion, appVersion: pkg.version, out: build,
    win32metadata: { CompanyName: 'Auto Poke RNG', ProductName: 'Auto Poke RNG', FileDescription: pkg.description },
    asar: false, prune: false, overwrite: false, extraResource: [runtime, licenses] });
  if (outputs.length !== 1) throw Error('Expected exactly one Windows x64 application.');
  const directory = outputs[0];
  for (const name of crt) copy(path.join(vs.redist, name), path.join(directory, name));
  const report = audit(directory); json(path.join(build, 'dependency-audit.json'), report);
  const archive = path.join(build, 'auto-poke-rng-' + pkg.version + '-win-x64.zip');
  await zipDirectory(directory, archive);
  const result = { directory, archive, revision, dirty, archiveBytes: fs.statSync(archive).size,
    archiveSha256: sha256(archive), totalBytes: report.totalBytes, groups: report.groups };
  if (!dirty) {
    const source = path.join(build, 'auto-poke-rng-' + pkg.version + '-source.zip');
    run('git', ['archive', '--format=zip', '--prefix=auto-poke-rng-source/', '--output=' + source, revision]);
    result.source = { path: source, bytes: fs.statSync(source).size, sha256: sha256(source) };
  }
  json(path.join(build, 'release.json'), result); json(path.join(releases, 'latest.json'), result);
  // Only remove the staging directory created by this invocation, never an existing release.
  const resolved = fs.realpathSync(stage);
  if (path.dirname(resolved) !== fs.realpathSync(build) || !path.basename(resolved).startsWith('staging-')) throw Error('Unexpected staging path');
  fs.rmSync(resolved, { recursive: true });
  console.log(JSON.stringify(result, null, 2));
}
if (require.main === module) main().catch(error => { console.error(error); process.exitCode = 1; });
module.exports = { zipDirectory };
