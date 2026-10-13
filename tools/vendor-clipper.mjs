// The same Clipper source compiled into pyclipper 1.4.0. No local patches.
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdirSync,writeFileSync,readFileSync} from 'node:fs';
import {resolve,join,dirname} from 'node:path';
const revision='f998920369565dca56d346bb30c5741e273f0b9b';
const destination=resolve('third_party/clipper');
if(process.argv.includes('--check')) {
  const manifest=JSON.parse(readFileSync(join(destination,'manifest.json'),'utf8'));
  for(const [file,hash] of Object.entries(manifest.hashes)) {
    if(createHash('sha256').update(readFileSync(join(destination,file))).digest('hex')!==hash)throw Error(`Clipper checksum mismatch: ${file}`);
  }
  console.log('Clipper 6.4.2 unchanged source verified');
} else {
  const source=resolve(process.argv[2]);
  if(execFileSync('git',['-C',source,'rev-parse','HEAD'],{encoding:'utf8'}).trim()!==revision)throw Error('Unexpected pyclipper source');
  const hashes={};
  for(const file of ['src/clipper.cpp','src/clipper.hpp','LICENSE']) {
    const bytes=execFileSync('git',['-C',source,'show',`${revision}:${file}`],{maxBuffer:1024*1024});
    mkdirSync(dirname(join(destination,file)),{recursive:true});writeFileSync(join(destination,file),bytes);
    hashes[file]=createHash('sha256').update(bytes).digest('hex');
  }
  writeFileSync(join(destination,'manifest.json'),JSON.stringify({repository:'https://github.com/fonttools/pyclipper',revision,
    wrapperVersion:'1.4.0',version:'6.4.2',license:'BSL-1.0',hashes},null,2)+'\n');
}
