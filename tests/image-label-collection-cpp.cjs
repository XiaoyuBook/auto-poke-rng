const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {NativeJsonl} = require('./native-jsonl.cjs');
const fixture = require('./fixtures/image-labels/collection.json');
test('native .IL collection priority, parsing, diagnostics and preflight match frozen files', async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '图像 标签集合-'));
  const worker = new NativeJsonl('image');
  try {
    await worker.ready;
    for (const [index, row] of fixture.cases.entries()) await t.test(row.id, async () => {
      const directory = path.join(root,String(index));
      for (const [name, content] of Object.entries(row.files)) {
        const file = path.join(directory,name); fs.mkdirSync(path.dirname(file),{recursive:true});
        if (content.directory) fs.mkdirSync(file);
        else fs.writeFileSync(file, content.hex ? Buffer.from(content.hex,'hex') : content.text);
      }
      const normalize = value => JSON.parse(JSON.stringify(value).split(JSON.stringify(directory).slice(1,-1)).join('<root>'));
      const params = {roots:row.roots.map(name => path.join(directory,name)),
        imageBase64:fs.readFileSync(path.join(__dirname,'fixtures/image-labels',row.frame || fixture.frame)).toString('base64')};
      if (row.error) await assert.rejects(worker.call('image.load_labels',params), error =>
        assert.deepEqual(normalize({type:error.code,message:error.message}),row.error) === undefined);
      else assert.deepEqual(normalize(await worker.call('image.load_labels',params)),row.result);
    });
    assert.equal(worker.stderr,'');
  } finally {await worker.close(); fs.rmSync(root,{recursive:true,force:true});}
});
