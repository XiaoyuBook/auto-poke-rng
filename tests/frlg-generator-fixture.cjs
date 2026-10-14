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
module.exports = { loadFixture, copySource, editSource, compareFiles };
