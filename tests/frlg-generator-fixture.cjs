const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { unzipSync } = require('fflate');
const { createHash } = require('node:crypto');

function loadFixture(name) {
  const zip = unzipSync(fs.readFileSync(path.join(__dirname, 'fixtures', name)));
  return { reference: JSON.parse(Buffer.from(zip['reference.json'])), blob: key => Buffer.from(zip['blobs/' + key]) };
}
function copySource(fixture, directory, removed = []) {
  for (const [name, key] of Object.entries(fixture.reference.source)) {
    if (removed.includes(name)) continue;
    const file = path.join(directory, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, fixture.blob(key));
  }
}
function editSource(directory, edits = []) {
  for (const edit of edits) {
    const file = path.join(directory, edit.path);
    const text = fs.readFileSync(file, 'utf8').replace(/^\ufeff/, '').replace(/\r\n|\r/g, '\n');
    assert.ok(text.includes(edit.old), 'source edit must match the frozen input');
    fs.writeFileSync(file, text.replace(edit.old, edit.new).replaceAll('\n', '\r\n'));
  }
}
function files(directory) {
  return fs.readdirSync(directory, { withFileTypes: true, recursive: true }).filter(item => item.isFile())
    .map(item => path.relative(directory, path.join(item.parentPath, item.name)).replaceAll('\\', '/')).sort();
}
function compareFiles(fixture, directory, expected, normalize = value => value) {
  assert.deepEqual(files(directory), Object.keys(expected).sort(), 'complete generated file inventory');
  for (const [name, key] of Object.entries(expected)) {
    const actual = fs.readFileSync(path.join(directory, name));
    const wanted = fixture.blob(key);
    if (name.endsWith('.json')) assert.deepEqual(normalize(JSON.parse(actual)), JSON.parse(wanted), name);
    else assert.equal(createHash('sha256').update(actual).digest('hex'), key, name + ': exact frozen bytes');
  }
}
const explicitLegacy = options => options && typeof options === 'object' && !Array.isArray(options)
  ? { ...options, controller_version: 1, controller_selection_version: 2 } : options;
// Keep the frozen legacy oracle for unchanged scripts/libraries. The intentional
// total-cache injection changes main + its backup/derived hashes; the native
// save/restart regression verifies that changed execution path independently.
function legacyContract(value, { ignoreOldCache = false, ignoreMain = false } = {}) {
  if (Array.isArray(value)) return value.map(item => legacyContract(item, { ignoreOldCache, ignoreMain }));
  if (!value || typeof value !== 'object') return value;
  const result = Object.fromEntries(Object.entries(value).map(([key, item]) => [key, legacyContract(item, { ignoreOldCache, ignoreMain })]));
  for (const name of ['options', 'easycon118_options']) if (result[name]) {
    for (const key of ['controller_version', 'controller_selection_version', 'calibration_scene_id', 'calibration_transport_id']) delete result[name][key];
    if (ignoreOldCache) for (const key of ['precalibration_seed_ns1','precalibration_seed_ns2','precalibration_frame_ns1','precalibration_frame_ns2']) delete result[name][key];
  }
  if (result.precalibration) {
    for (const key of ['controller_version','cache_version','frame_semantics','identity','store','legacy_cache_ignored']) delete result.precalibration[key];
    if (ignoreOldCache) delete result.precalibration.loaded;
  }
  if (ignoreMain && result.runtime_overrides?.non_target_shiny?.files) delete result.runtime_overrides.non_target_shiny.files['main.ecs'];
  if (ignoreMain && result.runtime_overrides?.python_main_reverse) delete result.runtime_overrides.python_main_reverse.sha256;
  if (ignoreMain && result.backup?.endsWith('/main.ecs')) delete result.sha256;
  return result;
}
function compareLegacyFiles(fixture, directory, expected, normalize = value => value, flags = {}) {
  assert.deepEqual(files(directory), Object.keys(expected).sort(), 'complete legacy project inventory');
  for (const [name, key] of Object.entries(expected)) {
    const actual = fs.readFileSync(path.join(directory, name)), wanted = fixture.blob(key);
    if (name.endsWith('.json')) assert.deepEqual(legacyContract(normalize(JSON.parse(actual)), flags), legacyContract(JSON.parse(wanted), flags), name);
    else if ((name === 'main.ecs' || name.endsWith('/main.ecs')) && flags.ignoreMain) {
      assert.match(actual.toString('utf8'), /\$消耗帧实际执行修正量 = \$消耗帧预校准修正/);
      assert.doesNotMatch(actual.toString('utf8'), /\$消耗帧实际执行修正量 \+= \$消耗帧预校准修正/);
    } else assert.equal(createHash('sha256').update(actual).digest('hex'), key, name + ': exact preserved bytes');
  }
}
module.exports = { loadFixture, copySource, editSource, compareFiles, explicitLegacy, legacyContract, compareLegacyFiles };
