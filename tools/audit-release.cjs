const fs = require('node:fs'), path = require('node:path'), assert = require('node:assert/strict');
const { files, visualStudio, run, releaseDirectory, json, sha256, checkProductionFiles, checkAppRequires, runtimeEntries } = require('./release-common.cjs');

function audit(directory) {
  checkProductionFiles(directory);
  const app = path.join(directory, 'resources/app'), runtime = path.join(directory, 'resources/runtime');
  assert.ok(fs.existsSync(path.join(directory, 'Auto Poke RNG.exe')));
  for (const name of runtimeEntries) assert.ok(fs.existsSync(path.join(runtime, name)), name);
  const dependencies = checkAppRequires(app), { dumpbin } = visualStudio(), inventory = files(directory);
  const binaries = [];
  for (const name of inventory.filter(name => /\.(exe|dll|node)$/i.test(name))) {
    const file = path.join(directory, name), headers = run(dumpbin, ['/nologo', '/headers', file]);
    assert.match(headers, /8664 machine \(x64\)/, name + ' must be x64');
    const imports = [...new Set(run(dumpbin, ['/nologo', '/dependents', file]).split(/\r?\n/)
      .map(line => line.trim()).filter(line => /^[\w.-]+\.dll$/i.test(line)))];
    assert.doesNotMatch(imports.join('\n'), /python|msvcp\d+d\.dll|vcruntime\d+d\.dll/i, name);
    const resolved = imports.map(dll => {
      if (/^(api-ms-win-|ext-ms-win-)/i.test(dll)) return { dll, location: 'Windows API set' };
      const local = [path.join(path.dirname(file), dll), path.join(directory, dll)].find(candidate => fs.existsSync(candidate));
      if (local) return { dll, location: path.relative(directory, local).replaceAll('\\', '/') };
      // The app must provide VC runtimes even if the developer's Windows has them.
      assert.doesNotMatch(dll, /^(msvcp\d|vcruntime\d|concrt\d)/i, name + ' missing app-local VC runtime');
      assert.ok(fs.existsSync(path.join(process.env.SystemRoot, 'System32', dll)), name + ' unresolved DLL ' + dll);
      return { dll, location: 'Windows/System32/' + dll };
    });
    binaries.push({ file: name, architecture: 'x64', imports: resolved });
  }
  const manifest = inventory.map(name => ({ file: name, bytes: fs.statSync(path.join(directory, name)).size, sha256: sha256(path.join(directory, name)) }));
  const groups = {};
  for (const row of manifest) {
    const group = row.file.startsWith('resources/runtime/ocr-models/') ? 'OCR models' : row.file.startsWith('resources/runtime/') ? 'C++ runtime/data/licenses' :
      row.file.startsWith('resources/app/') ? 'Application/React/Node' : row.file.startsWith('resources/licenses/') ? 'Third-party notices' : 'Electron';
    groups[group] = (groups[group] || 0) + row.bytes;
  }
  return { schema: 1, directory, scope: 'File inventory, x64 normal/delay imports, staged require closure. Hardware and actual loaded modules require test:release.',
    totalBytes: manifest.reduce((sum, row) => sum + row.bytes, 0), groups, binaries, dependencies, files: manifest };
}
if (require.main === module) {
  const directory = releaseDirectory(process.argv[2]), report = audit(directory);
  json(path.join(path.dirname(directory), 'dependency-audit.json'), report);
  console.log(JSON.stringify({ directory, files: report.files.length, binaries: report.binaries.length, totalBytes: report.totalBytes, groups: report.groups }, null, 2));
}
module.exports = { audit };
