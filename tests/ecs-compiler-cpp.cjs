const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {NativeJsonl} = require('./native-jsonl.cjs');
const reference = require('./fixtures/ecs-reference.json');

test('ECS syntax trees, binding diagnostics and metadata match the frozen interpreter', async t => {
  const worker = new NativeJsonl('script');
  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'ECS 中文编译-'));
  try {
    await worker.ready;
    for (const [index, row] of reference.cases.entries()) await t.test(row.id, async () => {
      const directory = path.join(temporary, String(index));
      if (row.libraries) {
        fs.mkdirSync(path.join(directory, 'lib'), {recursive:true});
        for (const [name, text] of Object.entries(row.libraries)) {
          const filename = path.join(directory, 'lib', name);
          fs.mkdirSync(path.dirname(filename), {recursive:true});
          if (typeof text === 'string') fs.writeFileSync(filename, text);
          else if (text.hex) fs.writeFileSync(filename, Buffer.from(text.hex, 'hex'));
          else if (text.directory) fs.mkdirSync(filename);
        }
      }
      const normalize = value => JSON.parse(JSON.stringify(value)
        .split(JSON.stringify(directory.replaceAll('\\', '\\\\')).slice(1, -1)).join('<root>')
        .split(JSON.stringify(directory).slice(1, -1)).join('<root>'));
      const method = row.kind === 'expression' ? 'ecs.parse_expression' : row.kind === 'parse' ? 'ecs.parse' : 'ecs.compile';
      const params = {text:row.text, source:row.source, line:row.line, column_offset:row.column_offset, library:row.library,
        ...(row.libraries ? {script_dir:directory} : {})};
      let result, failure;
      try { result = normalize(await worker.call(method, params)); }
      catch (error) { failure = error; }
      // This suite validates compilation for run fixtures. The evaluator suite
      // separately owns their complete output/device/trace/runtime-error checks.
      const compileFailure = row.error && (row.kind !== 'run' || row.error.type === 'ScriptCompileError');
      if (compileFailure) {
        assert.ok(failure, 'expected compiler failure');
        const {code, ...details} = failure.details || {};
        assert.deepEqual(normalize(details), row.error);
      } else {
        assert.ifError(failure);
        if (row.kind === 'run') {
          if (row.result) assert.deepEqual(result.metadata, row.result.metadata);
        } else assert.deepEqual(result, row.result);
      }
    });
    assert.equal(worker.stderr, '');
  } finally { await worker.close(); fs.rmSync(temporary, {recursive:true, force:true}); }
});
