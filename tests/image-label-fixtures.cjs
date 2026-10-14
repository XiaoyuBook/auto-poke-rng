const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {createHash}=require('node:crypto');
const reference=require('./fixtures/image-labels/reference.json');
function request(row) {
  const params=structuredClone(row.params);
  for(const object of [params,params.label])if(object?.imageAsset) {
    const asset=reference.assets[object.imageAsset];
    const data=fs.readFileSync(path.join(__dirname,'fixtures/image-labels',asset.file));
    assert.equal(createHash('sha256').update(data).digest('hex'),asset.sha256);
    object.imageBase64=data.toString('base64');delete object.imageAsset;
  }
  return params;
}
module.exports={request,reference};
