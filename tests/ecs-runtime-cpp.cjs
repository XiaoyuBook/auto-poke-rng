const {test} = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const {spawnSync} = require('node:child_process');
const fixture = require('./fixtures/ecs-reference.json');
test('native ECS evaluator exactly matches frozen values, output, device calls, full traces and failures', () => {
  const result = spawnSync(path.resolve(__dirname, '../runtime/build/Release/ecs-runtime-tests.exe'),
    [path.join(__dirname, 'fixtures/ecs-reference.json')], {encoding:'utf8', windowsHide:true, timeout:30000});
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, new RegExp(`${fixture.cases.filter(row => row.kind === 'run').length} execution cases; 0 failures`));
});
