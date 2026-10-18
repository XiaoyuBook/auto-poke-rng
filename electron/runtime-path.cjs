const path = require('node:path');
const fs = require('node:fs');
const { createHash } = require('node:crypto');
const verified = new Map();

// A packaged application resolves only its own shipped runtime. An explicit
// override remains useful for development/integration, never as a fallback.
function runtimeExecutable(executable) {
  if (executable) return executable;
  if (process.env.AUTO_POKE_RUNTIME) return process.env.AUTO_POKE_RUNTIME;
  const { app } = require('electron');
  if (app?.isPackaged) return path.join(process.resourcesPath, 'runtime', 'poke-runtime.exe');
  const root = path.join(__dirname, '..', 'runtime');
  const selection = path.join(root, 'active-runtime.json');
  if (!fs.existsSync(selection)) return path.join(root, 'bin', 'Release', 'poke-runtime.exe');
  const manifest = JSON.parse(fs.readFileSync(selection, 'utf8'));
  const executablePath = path.resolve(root, manifest.executable || '');
  const relative = path.relative(path.join(root, 'bin'), executablePath);
  if (manifest.schema !== 1 || relative.startsWith('..') || path.isAbsolute(relative)
      || path.basename(executablePath) !== 'poke-runtime.exe' || !/^[a-f0-9]{64}$/.test(manifest.sha256 || '')) throw Error('本地运行时选择清单无效，请重新构建并部署。');
  const stat = fs.statSync(executablePath);
  const key = `${executablePath}:${stat.size}:${stat.mtimeMs}:${manifest.sha256}`;
  if (!verified.has(key)) {
    if (createHash('sha256').update(fs.readFileSync(executablePath)).digest('hex') !== manifest.sha256) throw Error('本地运行时指纹不匹配，请重新构建并部署。');
    verified.clear(); verified.set(key, true);
  }
  return executablePath;
}
module.exports = { runtimeExecutable };
