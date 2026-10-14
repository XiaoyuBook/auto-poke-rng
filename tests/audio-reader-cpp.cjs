const {test}=require('node:test');
const assert=require('node:assert/strict');
const http=require('node:http');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('audio-reader-reference.zip'),{reference}=fixture;
const normalized=requests=>requests.map(row=>({authorization:row.authorization,query:Object.fromEntries(new URLSearchParams(row.query))}));
test('native PCM consumer preserves frozen HTTP, flags, cursor atomicity and old single protocol',{timeout:30000},async t=>{
  const worker=new NativeJsonl('script');
  try {
    for(const row of reference.cases)await t.test(row.id,async()=>{
      const requests=[],responses=[...row.responses];
      const server=http.createServer((request,response)=>{
        requests.push({query:request.url.split('?')[1],authorization:request.headers.authorization});
        const wire=responses.shift();assert.ok(wire,'unexpected native request');
        response.writeHead(wire.status,wire.headers);response.end(fixture.blob(wire.body));
      });
      server.on('clientError',()=>{});
      await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
      try {
        const actual=await worker.call('script.audio_reader',{descriptor:{...row.descriptor,baseUrl:`http://127.0.0.1:${server.address().port}`},cursor:row.cursor,operations:row.operations});
        assert.deepEqual(actual,row.expected.results);
        assert.deepEqual(normalized(requests),normalized(row.expected.requests));
      }finally{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
    });
    assert.equal(worker.stderr,'');
  }finally{await worker.close();}
});
