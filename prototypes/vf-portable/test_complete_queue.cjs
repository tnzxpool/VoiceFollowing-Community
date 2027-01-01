const test=require('node:test');
const assert=require('node:assert/strict');
const vm=require('node:vm');
const fs=require('node:fs');
const src=fs.readFileSync(require('node:path').join(__dirname,'studio-ux.js'),'utf8');
const lib=src.slice(src.indexOf('// Completa persists'));
function profile(opts={}){
  const calls=[],storage=new Map(),reports=[],jobs=new Map();
  const candidate={sourceRole:'other',targetRole:'violin',modelId:'studio-violin',startSec:183.36};
  const ctx={
    tr:v=>v,labels:{violin:'Violino'},duration:n=>String(n),showToast:m=>reports.push(m),view:'songs',vfGate:false,
    data:{jobs:[],capabilities:{completeScan:true},library:[{id:'selected',tracks:[]}]},
    vfRunningJobs:new Map(),trackRecalculationEndpoint:'/jobs',vfDeskBadge(){},vfWatchJob(){},
    document:{querySelectorAll:()=>[]},
    localStorage:{getItem:k=>storage.get(k),setItem:(k,v)=>{if(opts.blockStorage)throw Error();storage.set(k,v)}},
    setTimeout:()=>1,trackRecalculationPending:j=>j.status==='running',
    vfRequireModel:async id=>{calls.push(['model',id]);if(opts.decline)throw Error('declined')},
    api:async(url,opt)=>{
      const body=opt?.body?JSON.parse(opt.body):undefined;
      calls.push([url,body]);
      if(url.includes('complete-import'))return jobs.get(url.split('=')[1]);
      if(url.startsWith('/jobs?'))return {trials:opts.trials||[]};
      if(url==='/jobs')return {...body,status:'queued'};
      if(url==='/api/complete-scan'){
        if(opts.defer)throw Object.assign(Error('Attendi la separazione in corso'),{status:409});
        return {songId:body.songId,candidates:opts.weak?[]:[opts.candidate||candidate]};
      }
      throw Error(url);
    }
  };
  vm.runInNewContext(lib,ctx);
  const id='local-1234567890ab';
  jobs.set(id,{id,status:'complete',resultSongIds:['one','two']});
  return {ctx,calls,reports,jobs,id,candidate,sent:()=>calls.filter(c=>c[0]==='/jobs').map(c=>c[1])};
}
test('Completa queues one result at a time, never the active selection',async()=>{
  const {ctx,sent,id}=profile();
  ctx.vfQueueCompleteImports([id,id,'../missing']);
  await ctx.vfDrainCompleteQueue();
  assert.equal(sent().length,1);
  assert.deepEqual(sent()[0],{songId:'one',sourceRole:'other',targetRole:'violin',modelId:'studio-violin',keepTrials:true,autoAdd:false});
  await ctx.vfDrainCompleteQueue();
  await ctx.vfDrainCompleteQueue();
  assert.deepEqual(sent().map(j=>j.songId),['one','two']);
  assert.equal(ctx.vfReadCompleteQueue().size,0);
});
test('failed import, weak evidence or denied model does not dispatch a job',async()=>{
  for(const opts of [{decline:true},{weak:true},{failed:true},{candidate:{sourceRole:'other',targetRole:'violin',modelId:'studio-piano'}}]){
    const {ctx,sent,jobs,id}=profile(opts);
    ctx.vfQueueCompleteImports([id]);
    if(opts.failed)jobs.get(id).status='failed';
    await ctx.vfDrainCompleteQueue();
    assert.equal(sent().length,0);
  }
});
test('in-memory fallback, temporary busy and LIVE are safe',async()=>{
  const opt={blockStorage:true,defer:true};
  const {ctx,sent,id}=profile(opt);
  ctx.vfQueueCompleteImports([id]);
  await ctx.vfDrainCompleteQueue();
  assert.equal(ctx.vfReadCompleteQueue().get(id).length,0);
  opt.defer=false;ctx.view='live';
  await ctx.vfDrainCompleteQueue();
  assert.equal(sent().length,0);
  ctx.view='songs';
  await ctx.vfDrainCompleteQueue();
  assert.equal(sent().length,1);
});
test('deduplicate double clicks, do not overwrite existing violin',async()=>{
  const {ctx,sent}=profile();
  await Promise.all([ctx.vfRunComplete('one'),ctx.vfRunComplete('one')]);
  assert.equal(sent().length,1);
  ctx.data.library.push({id:'two',tracks:[{id:'violin'}]});
  await ctx.vfRunComplete('two');
  assert.equal(sent().length,1);
});
test('watch a matching running job only for the correct song',async()=>{
  const opt={},p=profile(opt);
  opt.trials=[{...p.candidate,status:'running',songId:'one'}];
  await p.ctx.vfRunComplete('one');
  await p.ctx.vfRunComplete('two');
  assert.deepEqual(p.sent().map(j=>j.songId),['two']);
});
test('same colour family across the player and editor',()=>{
  const {ctx}=profile();
  assert.equal(ctx.vfInstrumentColor('violin'),ctx.vfInstrumentColor('strings'));
  assert.equal(new Set(['vocals','drums','guitar','piano','bass','other'].map(ctx.vfInstrumentColor)).size,6);
});
