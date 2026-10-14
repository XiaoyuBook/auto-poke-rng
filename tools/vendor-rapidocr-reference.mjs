// Development reference only. Verify against the installed wheel's RECORD.
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {readFileSync,writeFileSync,mkdirSync} from 'node:fs';
import {resolve,join,dirname} from 'node:path';
const destination=resolve('third_party/rapidocr-reference');
if(process.argv.includes('--check')) {
  const manifest=JSON.parse(readFileSync(join(destination,'manifest.json'),'utf8'));
  for(const [file,expected] of Object.entries(manifest.hashes)) {
    if(createHash('sha256').update(readFileSync(join(destination,file))).digest('hex')!==expected)throw Error(`RapidOCR reference changed: ${file}`);
  }
  console.log('RapidOCR 3.9.2 reference source verified');
} else {
  const packages=resolve(process.argv[2]);
  const metadata=readFileSync(join(packages,'rapidocr-3.9.2.dist-info/METADATA'),'utf8');
  if(!/^Version: 3\.9\.2\r?$/m.test(metadata))throw Error('Unexpected RapidOCR version');
  const records=new Map(readFileSync(join(packages,'rapidocr-3.9.2.dist-info/RECORD'),'utf8').trim().split(/\r?\n/).map(line=>line.split(',')));
  const files=['main.py','config.yaml','utils/process_img.py','ch_ppocr_det/main.py','ch_ppocr_det/utils.py',
    'ch_ppocr_rec/main.py','ch_ppocr_rec/utils.py','inference_engine/onnxruntime/main.py'];
  const hashes={};
  for(const file of files) {
    const data=readFileSync(join(packages,'rapidocr',file));
    const digest=createHash('sha256').update(data).digest();
    if(records.get('rapidocr/'+file)!=='sha256='+digest.toString('base64url'))throw Error(`Installed wheel was modified: ${file}`);
    mkdirSync(dirname(join(destination,file)),{recursive:true});writeFileSync(join(destination,file),data);hashes[file]=digest.toString('hex');
  }
  // Apache-2.0 license text from the audited native upstream; no runtime code is imported from it.
  const audited='675e73fe4c8b9e1d0be558bb5959a1b37696ed90';
  const license=execFileSync('git',['-C',resolve(process.argv[3]),'show',audited+':LICENSE']);
  writeFileSync(join(destination,'LICENSE'),license);hashes.LICENSE=createHash('sha256').update(license).digest('hex');
  writeFileSync(join(destination,'manifest.json'),JSON.stringify({repository:'https://github.com/RapidAI/RapidOCR',
    release:'https://pypi.org/project/rapidocr/3.9.2/',version:'3.9.2',license:'Apache-2.0',
    referenceOnly:true,provenance:'Unmodified installed wheel files verified against RECORD; no Git revision is claimed',
    nativeUpstreamAudited:{repository:'https://github.com/RapidAI/RapidOcrOnnx',revision:audited},hashes},null,2)+'\n');
}
