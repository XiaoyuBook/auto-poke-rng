const fs = require('node:fs');
const path = require('node:path');
const cp = require('node:child_process');
const { createHash } = require('node:crypto');
const root = path.resolve(__dirname, '..');
const appEntries = ['electron', 'shared/frlg-controller-options.cjs', 'dist', 'resources/script-catalog.json', 'resources/automation',
  'src/generated/bdsp-data.json', 'src/static-delay-defaults.json'];
const nodePackages = ['ws', 'fflate'];
const runtimeEntries = ['poke-runtime.exe', 'opencv_world4120.dll', 'onnxruntime.dll',
  'onnxruntime_providers_shared.dll', 'frlg', 'frlg-audio', 'ocr-models', 'licenses'];

function files(directory) {
  const result = [];
  function visit(relative) {
    for (const entry of fs.readdirSync(path.join(directory, relative), { withFileTypes: true })) {
      const name = relative ? relative + '/' + entry.name : entry.name;
      if (entry.isSymbolicLink()) throw Error('Release input contains a link: ' + name);
      if (entry.isDirectory()) visit(name);
      else if (entry.isFile()) result.push(name);
      else throw Error('Unsupported release input: ' + name);
    }
  }
  visit(''); return result.sort();
}
function run(program, args, options = {}) {
  return cp.execFileSync(program, args, { cwd: root, encoding: 'utf8', windowsHide: true,
    maxBuffer: 32 * 1024 * 1024, ...options }).trim();
}
function visualStudio() {
  const vswhere = path.join(process.env['ProgramFiles(x86)'], 'Microsoft Visual Studio/Installer/vswhere.exe');
  const installation = run(vswhere, ['-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath']);
  if (!installation) throw Error('Visual Studio C++ x64 tools and redist are required.');
  const version = fs.readFileSync(path.join(installation, 'VC/Auxiliary/Build/Microsoft.VCRedistVersion.default.txt'), 'utf8').trim();
  const compiler = fs.readFileSync(path.join(installation, 'VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt'), 'utf8').trim();
  const redist = path.join(installation, 'VC/Redist/MSVC', version, 'x64/Microsoft.VC143.CRT');
  const dumpbin = path.join(installation, 'VC/Tools/MSVC', compiler, 'bin/Hostx64/x64/dumpbin.exe');
  if (!fs.existsSync(redist) || !fs.existsSync(dumpbin)) throw Error('VS redistributable CRT or dumpbin is missing.');
  return { version, compiler, redist, dumpbin };
}
function releaseDirectory(argument) {
  return argument ? path.resolve(argument) : JSON.parse(fs.readFileSync(path.join(root, 'release/latest.json'), 'utf8')).directory;
}
function json(file, value) { fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n'); }
function sha256(file) { return createHash('sha256').update(fs.readFileSync(file)).digest('hex'); }
function checkProductionFiles(directory) {
  for (const name of files(directory)) {
    if (/(?:^|\/)(?:\.deps|__pycache__|runtime\/python|tests|tools)(?:\/|$)|\.(?:py|pyc|pyd|pyo|pdb|lib|obj)$|(?:^|\/)(?:python[^/]*\.(?:exe|dll)|.*-replay\.exe|script-frame-source\.exe)$/i.test(name)) {
      throw Error('Development/Python file in production release: ' + name);
    }
  }
}
function checkAppRequires(app) {
  const { parse } = require('acorn'), { isBuiltin, createRequire } = require('node:module');
  const dependencies = new Set();
  for (const name of files(path.join(app, 'electron')).filter(name => name.endsWith('.cjs'))) {
    const file = path.join(app, 'electron', name), resolve = createRequire(file).resolve;
    const tree = parse(fs.readFileSync(file, 'utf8'), { ecmaVersion: 'latest', sourceType: 'script' });
    function visit(node) {
      if (node.type === 'CallExpression' && node.callee.type === 'Identifier' && node.callee.name === 'require') {
        if (node.arguments.length !== 1 || node.arguments[0].type !== 'Literal' || typeof node.arguments[0].value !== 'string') throw Error('Unreviewed dynamic require in ' + name);
        const target = node.arguments[0].value;
        if (target !== 'electron' && !isBuiltin(target)) {
          const resolved = resolve(target);
          if (!resolved.startsWith(app + path.sep)) throw Error('Dependency escaped staged application: ' + target);
          dependencies.add(path.relative(app, resolved).replaceAll('\\', '/'));
        }
      }
      for (const value of Object.values(node)) {
        if (Array.isArray(value)) for (const child of value) { if (child?.type) visit(child); }
        else if (value?.type) visit(value);
      }
    }
    visit(tree);
  }
  return [...dependencies].sort();
}
module.exports = { root, appEntries, nodePackages, runtimeEntries, files, run, visualStudio,
  releaseDirectory, json, sha256, checkProductionFiles, checkAppRequires };
