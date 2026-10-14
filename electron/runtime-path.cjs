const path = require('node:path');

// A packaged application resolves only its own shipped runtime. An explicit
// override remains useful for development/integration, never as a fallback.
function runtimeExecutable(executable) {
  if (executable) return executable;
  if (process.env.AUTO_POKE_RUNTIME) return process.env.AUTO_POKE_RUNTIME;
  const { app } = require('electron');
  return app?.isPackaged
    ? path.join(process.resourcesPath, 'runtime', 'poke-runtime.exe')
    : path.join(__dirname, '..', 'runtime', 'bin', 'Release', 'poke-runtime.exe');
}
module.exports = { runtimeExecutable };
