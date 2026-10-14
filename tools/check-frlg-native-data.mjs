import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { resolve } from 'node:path';
const directory = resolve(import.meta.dirname, '../runtime/assets/frlg');
const manifest = JSON.parse(readFileSync(resolve(directory, 'manifest.json')));
for (const [name, expected] of Object.entries(manifest.files)) {
  const actual = createHash('sha256').update(readFileSync(resolve(directory, name))).digest('hex');
  if (actual !== expected) throw new Error(`FRLG native asset fingerprint mismatch: ${name}`);
}
console.log(`Verified ${Object.keys(manifest.files).length} FRLG data assets from ${manifest.source_revision}`);
