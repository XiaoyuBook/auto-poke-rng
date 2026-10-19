// Select an already built/tested directory without replacing a running exe.
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { runtimeEntries, root, sha256, json } = require('./release-common.cjs');
const { calibrationPolicyVersion } = require('../shared/frlg-controller-options.cjs');
function deployRuntime(directory, buildId) {
  const bin = fs.realpathSync(path.join(root, 'runtime/bin'));
  const target = fs.realpathSync(path.resolve(directory));
  const relative = path.relative(bin, target);
  if (relative.startsWith('..') || path.isAbsolute(relative) || !relative) throw Error('Deploy only a versioned build inside runtime/bin.');
  for (const name of runtimeEntries) if (!fs.existsSync(path.join(target, name))) throw Error('Incomplete runtime build: ' + name);
  const executable = path.join(target, 'poke-runtime.exe'), digest = sha256(executable);
  const revision = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8', windowsHide: true }).trim();
  const identity = { schema: 1, buildId: buildId || revision.slice(0, 12), revision, runtimeSha256: digest,
    frlgControllerDefault: 2, frlgPolicyVersion: calibrationPolicyVersion, frlgTvAdvPerFrame: 313 };
  json(path.join(target, 'build-identity.json'), identity);
  const selection = path.join(root, 'runtime/active-runtime.json'), temporary = selection + '.tmp';
  json(temporary, { schema: 1, executable: path.relative(path.join(root, 'runtime'), executable).replaceAll('\\', '/'), sha256: digest, buildId: identity.buildId });
  fs.renameSync(temporary, selection);
  return { ...identity, executable, selection, restartRequiredForExistingApp: true };
}
if (require.main === module) {
  if (!process.argv[2]) throw Error('Usage: node tools/deploy-runtime.cjs runtime/bin/<build>/Release [build-id]');
  console.log(JSON.stringify(deployRuntime(process.argv[2], process.argv[3]), null, 2));
}
module.exports = { deployRuntime };
