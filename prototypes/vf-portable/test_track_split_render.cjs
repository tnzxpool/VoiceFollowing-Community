const test=require('node:test');const assert=require('node:assert/strict');const fs=require('node:fs');const vm=require('node:vm');
const js=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const scrub=js.slice(js.indexOf('const auditionPositions='),js.indexOf('function rememberAudition('));
const source=scrub+js.slice(js.indexOf('function safeLocalCandidateUrl(value){'),js.indexOf('function resetTrackSplit()'));
const esc=x=>String(x??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
function render(state){const panel={hidden:true,innerHTML:''};const ctx={trackSplit:state,selectedSongId:'song',songById:()=>({id:'song',tracks:[{id:'track',label:'Chitarra'}]}),$:()=>panel,esc,tr:x=>x,URL};vm.runInNewContext(source+'\nrenderTrackSplit()',ctx);return panel.innerHTML}
const base={songId:'song',trackId:'track',models:[],busy:false,job:null};
test('only available models compatible with the selected track appear',()=>{
  const html=render({...base,models:[
    {id:'guitar',label:'G',available:false,termsUrl:'https://example.test/terms'},
    {id:'bass',available:true,sourceTrackId:'bass'},
    {id:'ready',available:true,sourceTrackId:'track'},
  ]});
  assert.doesNotMatch(html,/guitar|bass|example\.test/);
  assert.match(html,/value="ready"/);
});
test('queue shows actual progress and cancel only when explicitly advertised',()=>{let html=render({...base,job:{status:'running',progress:43,canCancel:true}});assert.match(html,/value="43"/);assert.match(html,/data-split-cancel/);html=render({...base,job:{status:'running',progress:null}});assert.doesNotMatch(html,/<progress/);assert.doesNotMatch(html,/data-split-cancel/)});
test('only advertised, implemented candidate actions are enabled',()=>{let html=render({...base,job:{status:'ready',candidates:[{id:'a',url:'/candidate/a'},{id:'b'},{id:'c',url:'//example.test/c'},{id:'d',url:'/\\example.test'}]}});assert.equal((html.match(/data-audition-candidate/g)||[]).length,4);assert.doesNotMatch(html,/data-split-accept/);assert.doesNotMatch(html,/data-split-discard/);assert.match(html,/data-audition-candidate="b" disabled/);assert.match(html,/data-audition-candidate="c" disabled/);assert.match(html,/data-audition-candidate="d" disabled/);html=render({...base,job:{status:'ready',canAccept:true,canDiscard:true,candidates:[{id:'a',url:'/candidate/a'}]}});assert.match(html,/data-split-accept/);assert.match(html,/data-split-discard/)});
test('specialist is disabled until explicit consent and both source links are valid',()=>{const model={id:'bs-roformer-guitar',label:'Chitarra',available:true,consentRequired:true,sourceUrl:'https://example.test/source',termsUrl:'https://example.test/terms'};let state={...base,models:[model],modelId:'bs-roformer-guitar',consent:false};let html=render(state);assert.match(html,/id="track-split-consent"/);assert.match(html,/data-split-start disabled/);state={...state,consent:true};html=render(state);assert.match(html,/id="track-split-consent" checked/);assert.doesNotMatch(html,/data-split-start disabled/);state={...state,models:[{...model,termsUrl:'javascript:alert(1)'}]};html=render(state);assert.match(html,/data-split-start disabled/);assert.doesNotMatch(html,/href="javascript:/)});
test('changing specialist resets earlier consent',()=>{const state={...base,modelId:'previous',consent:true,models:[{id:'new',label:'N',available:true,consentRequired:true,sourceUrl:'https://example.test/s',termsUrl:'https://example.test/t'}]};const html=render(state);assert.equal(state.modelId,'new');assert.equal(state.consent,false);assert.match(html,/data-split-start disabled/)});
function startHandler(state){
  const fragment=js.slice(js.indexOf("    if(button.hasAttribute('data-split-start')){"),js.indexOf("    if(button.hasAttribute('data-split-cancel')){"));
  const calls=[],button={hasAttribute:x=>x==='data-split-start'},ctx={trackSplit:state,URL,$:()=>({value:'bs-roformer-guitar'}),renderTrackSplit(){},showToast(){},setTimeout(){},pollTrackSplit(){},api:async(path,options)=>{calls.push({path,body:JSON.parse(options.body)});return {id:'job',status:'ready'}}};
  vm.createContext(ctx);vm.runInContext(`async function start(button){${fragment}}`,ctx);return {calls,run:()=>ctx.start(button)};
}
test('specialist POST is blocked until consent, and submits consent explicitly after choice',async()=>{
  const model={id:'bs-roformer-guitar',available:true,sourceUrl:'https://example.test/source',termsUrl:'https://example.test/terms'};
  let state={...base,models:[model],modelId:model.id,consent:false},h=startHandler(state);await h.run();assert.equal(h.calls.length,0);
  state={...base,models:[model],modelId:model.id,consent:true};h=startHandler(state);await h.run();assert.equal(h.calls.length,1);assert.deepEqual(h.calls[0].body,{songId:'song',trackId:'track',modelId:'bs-roformer-guitar',consent:true});
  state={...base,models:[{...model,termsUrl:'javascript:bad'}],modelId:model.id,consent:true};h=startHandler(state);await h.run();assert.equal(h.calls.length,0);
});

test('recalculation saves checked roles and retries only the persisted selection',async()=>{
  const fragment=js.slice(js.indexOf('const trackRecalculationEndpoint'),js.indexOf('function renderSongs()'));
  const id='a'.repeat(32),path='/api/track-recalculations/'+id;
  const panel={hidden:true,innerHTML:''},saveButton={};
  const candidates=['bass','guitar'].map(role=>({id:role,url:`${path}/audio/${role}`}));
  let stored={id,status:'ready',candidates,canAccept:true,canDiscard:true};
  const state={songId:'song',job:stored,selected:new Set(['guitar']),request:0,busy:false};
  const calls=[];
  const player={pause(){},removeAttribute(){},load(){}};
  const context={
    activeTrackRecalculation:state,view:'songs',selectedSongId:'song',
    data:{capabilities:{trackRecalculate:true}},labels:{bass:'Basso',guitar:'Chitarra'},
    songById:()=>({tracks:[{id:'bass'}]}),tr:x=>x,esc,
    $:id=>({'#track-recalculation-panel':panel,'#track-recalculation-save':saveButton,'#track-preview-player':player}[id]||{}),
    clearTimeout(){},showToast(){},async refresh(){},
    async api(url,options){
      if(!options)return stored;
      assert.equal(url,path+'/accept');
      const body=JSON.parse(options.body);
      calls.push(body.roles);
      if(calls.length===1){
        stored={...stored,status:'accepting',acceptingRoles:body.roles};
        throw new Error('Interrupted');
      }
      return {...stored,status:'accepted'};
    }
  };
  vm.createContext(context);
  vm.runInContext(scrub+fragment,context);
  context.renderTrackRecalculation();
  assert.match(panel.innerHTML,/data-track-recalc-role="guitar" checked/);
  assert.match(panel.innerHTML,/data-audition-track="bass"/);
  assert.match(panel.innerHTML,/data-track-recalc-audition="guitar"/);
  await context.changeTrackRecalculation('accept');
  assert.match(panel.innerHTML,/Salva le tracce selezionate/);
  assert.equal(saveButton.disabled,false);
  state.selected=new Set(['bass']);
  await context.changeTrackRecalculation('accept');
  assert.deepEqual(calls,[['guitar'],['guitar']]);
  assert.equal(state.job.status,'accepted');
});

test('timeline uses the same song position and isolates other songs',()=>{
  const ctx={duration:n=>String(n),esc,tr:x=>x};
  vm.runInNewContext(scrub+"auditionPositions.set('first',91);",ctx);
  assert.match(ctx.auditionStrip({id:'first',duration:220},'A'),/value="91"/);
  assert.match(ctx.auditionStrip({id:'next',duration:220},'A'),/value="0"/);
  assert.equal(ctx.auditionStrip({id:'unknown'},'A'),'');
});
