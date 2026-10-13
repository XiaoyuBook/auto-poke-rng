// Compare the unchanged editor harness against the frozen production runner.
const {execFileSync} = require('node:child_process');
const Module = require('node:module');
const path = require('node:path');
const filename = require.resolve('../electron/script-runner.cjs');
const reference = new Module(filename, module);
reference.filename = filename;
reference.paths = Module._nodeModulePaths(path.dirname(filename));
reference._compile(execFileSync('git', ['show', '3f2916c806a031de94b1380cac6dbbd9747fb6c1:electron/script-runner.cjs'],
  {cwd:path.resolve(__dirname, '..'), encoding:'utf8'}), filename);
require.cache[filename] = reference;
require('./script-editor.cjs');
