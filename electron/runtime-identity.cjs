const fs = require('node:fs/promises');
const path = require('node:path');
const { runtimeExecutable } = require('./runtime-path.cjs');
const { sha256 } = require('./frlg-project-guard.cjs');
async function readRuntimeIdentity(client) {
  const runtimePath = path.resolve(client?.native?.executable || runtimeExecutable());
  if (runtimePath.toLowerCase() !== path.resolve(runtimeExecutable()).toLowerCase()) throw Error('火叶计划器与脚本执行器使用不同运行时，请在当前任务结束后重启应用。');
  const runtimeSha256 = sha256(await fs.readFile(runtimePath));
  let buildId = runtimeSha256.slice(0, 12);
  try {
    const metadata = JSON.parse(await fs.readFile(path.join(path.dirname(runtimePath), 'build-identity.json'), 'utf8'));
    if (metadata.runtimeSha256 === runtimeSha256 && typeof metadata.buildId === 'string') buildId = metadata.buildId;
  } catch (error) { if (error.code !== 'ENOENT') throw error; }
  return { runtimePath, runtimeSha256, buildId };
}
module.exports = { readRuntimeIdentity };
