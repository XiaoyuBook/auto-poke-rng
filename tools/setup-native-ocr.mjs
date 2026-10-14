// Build-time model installation uses Node; the delivered runtime only reads its assets.
import {readFile,writeFile,mkdir,copyFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {resolve,join} from 'node:path';
import {fileURLToPath} from 'node:url';
const project=fileURLToPath(new URL('../',import.meta.url));
const destination=resolve(process.argv[2]||join(project,'runtime/bin/Release/ocr-models'));
const cache=join(project,'.deps/ocr-models');
const manifest=JSON.parse(await readFile(join(project,'docs/ocr-model-selection.json'),'utf8'));
await mkdir(cache,{recursive:true});await mkdir(destination,{recursive:true});
for(const entry of [...manifest.models,manifest.adapterInitializationDependency]) {
  const file=join(cache,entry.file);
  let bytes;try{bytes=await readFile(file);}catch(error){if(error.code!=='ENOENT')throw error;}
  if(!bytes) {
    const response=await fetch(entry.url);
    if(!response.ok)throw Error(`OCR download failed: ${response.status} ${entry.file}`);
    bytes=Buffer.from(await response.arrayBuffer());
  }
  if(bytes.length!==entry.bytes||createHash('sha256').update(bytes).digest('hex')!==entry.sha256)throw Error(`OCR checksum mismatch: ${entry.file}`);
  await writeFile(file,bytes);await copyFile(file,join(destination,entry.file));
}
await copyFile(join(project,'docs/ocr-model-selection.json'),join(destination,'manifest.json'));
console.log('PP-OCRv6 models verified and installed (no Python required)');
