const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const src = fs.readFileSync(require('node:path').join(__dirname, 'model-download.js'), 'utf8');
const read = (a,b) => {
  const pos=src.indexOf(a), end=src.indexOf(b,pos);
  assert.ok(pos>=0 && end>pos);
  return src.slice(pos,end);
};
function setup(profile, allow=false) {
  const id=profile.id;
  const calls=[];
  const storage=new Map();
  const ctx=vm.createContext({
    URL, el:()=>({}), lastState:{localProfiles:[profile]}, items:[[id]], choices:new Map([[id,{}]]),
    localStorage:{getItem:k=>storage.get(k)}, ensure:async k=>calls.push(k),
  });
  vm.runInContext(read('const info=id=>','const catalog=')+
                  read('function offer(id)','async function ensure(id'),ctx);
  if(allow) storage.set('vf-demand-v1',JSON.stringify({[id]:ctx.identity(id)}));
  return {ctx,calls};
}
for(const id of ['studio-organ','studio-harmonica','studio-violin','studio-accordion','studio-synth']){
  const p={id, engineReady:true, memoryReady:true, diskReady:true, available:false, installed:false,
    download:{sourceUrl:'https://example.test/weights',authorTermsUrl:'https://example.test/terms',totalBytes:77618636}};
  test(id+' downloads only on first use and survives a new session',async()=>{
    const first=setup(p,true);
    assert.deepEqual(first.calls,[]);
    assert.equal(first.ctx.offer(id),p.download.totalBytes);
    await first.ctx.request(id);
    assert.deepEqual(first.calls,[id]);
    const next=setup({...p,installed:true,available:true},false);
    assert.equal(next.ctx.offer(id),0);
    await next.ctx.request(id);
    await next.ctx.request(id);
    assert.deepEqual(next.calls,[]);
  });
  test(id+' low RAM cannot trigger another download',async()=>{
    const {ctx,calls}=setup({...p,installed:true,memoryReady:false},true);
    assert.equal(ctx.offer(id),0);
    await assert.rejects(ctx.request(id),/RAM/);
    assert.deepEqual(calls,[]);
  });
}