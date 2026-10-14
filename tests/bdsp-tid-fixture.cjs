const fs=require('node:fs'),path=require('node:path');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
function playback(directory){
  const row=loadFixture('bdsp-capture-reference.zip').reference.cases.find(row=>row.id==='tid/normal');
  const images={};for(const name of ['open-frame','closed-frame','screen']){
    images[name]=path.join(directory,name+'.png');fs.copyFileSync(path.join(__dirname,'fixtures/blink',name+'.png'),images[name]);
  }
  const file=path.join(directory,'完整 TID帧.json');fs.writeFileSync(file,JSON.stringify({images,frames:row.input.frames}));return file;
}
module.exports={playback};
