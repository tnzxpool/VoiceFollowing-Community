const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const source=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const imports=source.slice(source.indexOf('function mp3PreparationAvailable(state){'),source.indexOf('const setlistFacts=new Map();'));

function fixture(choice,completeScan=true){
  const events=[];
  const data={experimental:true,capabilities:{completeScan,mp3Prepare:true,mediaPrepare:true,originalImport:true,youtubeDirect:true},
    separationProfiles:['scnet_int8','cpu5','cpu6'].map(id=>({id,available:true}))};
  const picker=()=>({dataset:{selectedProfile:choice},value:choice});
  const local=picker(),web=picker(),file={name:'live.mp3'};
  const rows=[0,1,2].map(n=>({querySelector:selector=>({value:selector+n})}));
  const nodes={'#mp3-model':local,'#youtube-direct-model':web,'#mp3-file':{files:[file]},'#mp3-artist':{value:'Artist'},
    '#mp3-title':{value:'Live'},'#mp3-status':{},'#upload-mp3':{},'#youtube-direct-prepare-status':{},
    '#youtube-direct-results':{querySelectorAll:()=>rows},'#youtube-direct-input':{},'#youtube-direct-status':{}};
  const ctx=vm.createContext({
    data,mp3UploadInFlight:false,mp3UploadMessage:'',youtubeSubmitting:false,youtubeSearch:null,
    youtubeChoices:new Map(rows.map((row,i)=>[row,{youtubeUrl:'https://example.invalid/'+i}])),
    tr:String,esc:String,$:selector=>nodes[selector],showToast(){},localStorage:{getItem:()=> '1'},
    vfQueueCompleteImports:ids=>events.push([...ids]),refresh:async()=>events.push('refresh'),
    fetch:async url=>{events.push(url);return {ok:true,json:async()=>({id:'local-000000000001'})}}
  });
  vm.runInContext(imports,ctx);
  ctx.clearYoutubePreview=()=>{};
  return {ctx,events,local,web,file,data};
}

test('existing selectors offer complete only with the capability and respect cpu5 readiness',()=>{
  const {ctx,data,local,web}=fixture(undefined,false);
  ctx.renderMp3Availability();
  assert.doesNotMatch(local.innerHTML,/value="complete"/);
  assert.equal(local.value,'scnet_int8');
  data.capabilities.completeScan=true;
  ctx.renderMp3Availability();
  assert.equal(local.value,'cpu5');
  assert.match(local.innerHTML,/value="cpu5">Classica · 5 tracce/);
  assert.match(local.innerHTML,/value="complete">Completa · 5 tracce \+ strumenti/);
  for(const id of ['scnet_int8','cpu6','original'])assert.ok(local.innerHTML.includes('value="'+id+'"'));
  data.separationProfiles.find(p=>p.id==='cpu5').available=false;
  ctx.renderPreparationModel('youtube-direct-model');
  assert.match(web.innerHTML,/value="complete" disabled/);
  ctx.VFModelSetup={can:id=>id==='cpu5'};
  web.dataset.selectedProfile='complete';
  ctx.renderPreparationModel('youtube-direct-model');
  assert.equal(web.value,'complete');
  assert.match(web.innerHTML,/value="complete">Completa · 5 tracce \+ strumenti · scarica al primo uso/);
});

test('both local routes use cpu5 and queue only the accepted complete job before refresh',async()=>{
  for(const choice of ['cpu5','complete','original']){
    const {ctx,events,file,local}=fixture(choice);
    for(const format of choice==='original'?['mp3']:['mp3','mp4']){
      file.name='live.'+format;
      await ctx.uploadMp3();
      const url=events.shift();
      if(choice==='original')assert.match(url,/^\/api\/portable-original\?/);
      else assert.match(url,format==='mp3'?/^\/api\/mp3\?.*&model=cpu5$/:/^\/api\/local-media\?.*&model=cpu5$/);
      assert.equal(local.value,choice);
      if(choice==='complete')assert.deepEqual(events.shift(),['local-000000000001']);
      assert.deepEqual(events.splice(0),['refresh']);
    }
  }
});

test('complete never falls back to another profile or queues a failed upload',async()=>{
  const {ctx,events,data}=fixture('complete',false);
  await assert.rejects(ctx.uploadMp3(),/Scegli un modello/);
  data.capabilities.completeScan=true;
  ctx.fetch=async()=>({ok:false,json:async()=>({error:'failed'})});
  await assert.rejects(ctx.uploadMp3(),/failed/);
  assert.deepEqual(events,[]);
});

test('web batch queues only returned IDs even when picker changes during submission',async()=>{
  for(const choice of ['complete','cpu5']){
    const {ctx,events,web}=fixture(choice);
    const ids=['vf-000000000003','vf-000000000006'];
    ctx.api=async(url,{body})=>{
      const payload=JSON.parse(body);
      events.push(url,payload.modelId,payload.items.length);
      web.value=choice==='complete'?'cpu5':'complete';
      return {jobs:ids.map(id=>({id})),skipped:1};
    };
    await ctx.submitYoutubeDirect();
    assert.deepEqual(events,['/api/jobs/youtube','cpu5',3,...(choice==='complete'?[ids]:[]),'refresh']);
  }
});
