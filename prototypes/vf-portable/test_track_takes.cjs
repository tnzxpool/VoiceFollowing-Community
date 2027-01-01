const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm');
const src=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const ctx={trackRecalculationEndpoint:'/api/track-recalculations',labels:{bass:'Basso',guitar:'Chitarra',winds:'Fiati',other:'Altri'}};
vm.runInNewContext(src.slice(src.indexOf('function trackRecalculationJobPath('),src.indexOf('function trackRecalculationRoles('))+
  src.slice(src.indexOf('function vfTrialRows('),src.indexOf('function vfDeskBadge(')),ctx);
const song={id:'a',tracks:['bass','other','guitar'].map(id=>({id}))};
function run(n,...roles){
  const id=String(n).padStart(32,'0');
  return {songId:'a',status:'ready',id,candidates:roles.map(r=>({id:r,url:'/api/track-recalculations/'+id+'/audio/'+r}))};
}
test('trials stay attached to their own instrument, oldest first, with no duplicate references',()=>{
  const one=run(1,'bass','guitar'),two=run(2,'bass');
  const lanes=ctx.vfTrialRows(song,[two,one,one]);
  assert.deepEqual(Array.from(lanes.get('bass'),t=>t.job.id),[one.id,two.id]);
  assert.equal(lanes.get('guitar')[0].job.id,one.id);
  assert.equal(lanes.get('other').length,0);
});
test('unavailable trials, URLs outside this job, other songs and duplicate roles are excluded',()=>{
  const wrong=run(4,'bass');wrong.candidates[0].url=run(5,'bass').candidates[0].url;
  const records=['discarded','failed','accepted','running','cancelled'].map((status,i)=>({...run(i+20,'bass'),status}));
  const lanes=ctx.vfTrialRows(song,[...records,wrong,{...run(9,'bass'),songId:'b'},run(8,'bass','bass','surprise')]);
  assert.equal(lanes.get('bass').length,1);assert.equal(lanes.get('bass')[0].job.id,run(8).id);
});
test('a new isolated sound is auditioned from its source without adding a channel',()=>{
  const job={...run(2,'winds','other'),targetRole:'winds',sourceRole:'other'};
  const lanes=ctx.vfTrialRows(song,[job]);assert.equal(lanes.size,3);
  assert.equal(lanes.get('other').length,1);assert.equal(lanes.get('other')[0].id,'winds');
  assert.equal(lanes.get('bass').length,0);
});
test('one trial number per distinct audio on each lane, duplicate records stay manageable',()=>{
  const a=run(1,'bass'),copy=run(3,'bass'),next=run(6,'bass');
  a.candidates[0].contentSha256=copy.candidates[0].contentSha256='1'.repeat(64);
  next.candidates[0].contentSha256='2'.repeat(64);
  const items=ctx.vfTrialRows(song,[next,copy,a]).get('bass');
  assert.deepEqual(Array.from(items,t=>t.number),[1,1,2]);
  assert.equal(items[0].copies,2);
  assert.equal(items[1].duplicate,true);
  assert.notEqual(items[1].url,items[0].url);
});
