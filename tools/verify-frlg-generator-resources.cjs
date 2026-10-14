// Build-time verification uses Node, never the development reference Python.
const fs = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const directory = path.join(__dirname, '../runtime/assets/frlg');
for (const file of ['generator-manifest.json', 'generator-overlays-manifest.json', 'generator-template-manifest.json', 'generator-project-manifest.json', 'local-policies-manifest.json']) {
  const manifest = JSON.parse(fs.readFileSync(path.join(directory, file)));
  for (const [name, expected] of Object.entries(manifest.files)) {
    const bytes = fs.readFileSync(path.join(directory, name));
    if (bytes.length !== expected.bytes || createHash('sha256').update(bytes).digest('hex') !== expected.sha256)
      throw new Error('Frozen FRLG generator resource differs: ' + name);
  }
}
console.log('Verified frozen FRLG generator text resources (no Python required)');
