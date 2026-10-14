// Development-only differential oracle. Never package or import from Electron.
const fs = require('node:fs');
const path = require('node:path');

function pythonPath() {
  const bundled = path.join(__dirname, '..', '.deps', 'script-python', process.platform === 'win32' ? 'Scripts/python.exe' : 'bin/python');
  return process.env.AUTO_POKE_REFERENCE_PYTHON || process.env.AUTO_POKE_PYTHON || (fs.existsSync(bundled) ? bundled : 'python');
}

module.exports = { pythonPath };
