const test=require('node:test');const assert=require('node:assert/strict');const fs=require('node:fs');const vm=require('node:vm');
const js=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const source=js.slice(js.indexOf('function mp3PreparationAvailable(state){'),js.indexOf('function renderSetlists(){'));
function setup(state,{refreshFails=false,uploadFails=false}={}){
  const file={name:'song.mp3',size:1024}, nodes={'#mp3-file':{files:[file]},'#mp3-artist':{value:'Artista'},'#mp3-title':{value:'Titolo'},'#upload-mp3':{disabled:false,textContent:''},'#mp3-status':{textContent:''}},calls=[],toasts=[];
  const classes=new Set();
  nodes['#mp3-status'].classList={add:k=>classes.add(k),remove:k=>classes.delete(k),contains:k=>classes.has(k)};
  for(const name of ['#mp3-artist','#mp3-title','#mp3-file']){
    const el=nodes[name];
    el.setAttribute=(k,v)=>el[k]=v;
    el.removeAttribute=k=>delete el[k];
    el.focus=()=>{el.focused=true};
  }
  const ctx={data:state,mp3UploadInFlight:false,mp3UploadMessage:'',tr:x=>x,esc:String,$:x=>nodes[x],showToast:x=>toasts.push(x),encodeURIComponent,fetch:async(url,options)=>{calls.push({url,options});return {ok:!uploadFails,json:async()=>uploadFails?({error:'Motore non disponibile'}):({id:'job',status:'running'})}},refresh:async()=>{if(refreshFails)throw Error('offline')}};
  vm.createContext(ctx);vm.runInContext(source,ctx);return {ctx,nodes,calls,toasts,file};
}
test('Rust portable is disabled when capability is absent or false; old Python remains unchanged',()=>{
  for(const state of [{experimental:true},{experimental:true,capabilities:{mp3Prepare:false}}]){const s=setup(state);s.ctx.renderMp3Availability();assert.equal(s.nodes['#upload-mp3'].disabled,true);assert.match(s.nodes['#mp3-status'].textContent,/non disponibile/)}
  assert.equal(setup({}).ctx.mp3PreparationAvailable({}),true);
  assert.equal(setup({experimental:true,capabilities:{mp3Prepare:true}}).ctx.mp3PreparationAvailable({experimental:true,capabilities:{mp3Prepare:true}}),true);
});
test('empty fields are flagged before any download, focus moves to the first missing value',async()=>{
  const s=setup({experimental:true,capabilities:{mp3Prepare:true}});
  s.nodes['#mp3-artist'].value='   ';
  s.nodes['#mp3-title'].value='';
  await s.ctx.uploadMp3();
  assert.equal(s.calls.length,0);
  assert.match(s.nodes['#mp3-status'].textContent,/Artista, Titolo/);
  assert.equal(s.nodes['#mp3-artist'].focused,true);
  assert.equal(s.nodes['#mp3-title']['aria-invalid'],'true');
  s.nodes['#mp3-artist'].value='Artista';
  s.nodes['#mp3-artist'].oninput();
  assert.equal(s.nodes['#mp3-title']['aria-invalid'],'true');
  assert.equal(s.nodes['#mp3-artist']['aria-invalid'],undefined);
  assert.match(s.nodes['#mp3-status'].textContent,/Titolo/);
  s.nodes['#mp3-title'].value='Titolo';
  s.nodes['#mp3-title'].oninput();
  assert.equal(s.nodes['#mp3-title']['aria-invalid'],undefined);
  assert.equal(s.nodes['#mp3-status'].textContent,'');
});
test('unavailable upload never sends a file',async()=>{const s=setup({experimental:true,capabilities:{mp3Prepare:false}});await s.ctx.uploadMp3();assert.equal(s.calls.length,0);assert.equal(s.nodes['#upload-mp3'].disabled,true)});
test('allowed upload sends MP3, reports receipt even if refresh later fails',async()=>{const s=setup({experimental:true,capabilities:{mp3Prepare:true}},{refreshFails:true});await s.ctx.uploadMp3();assert.equal(s.calls.length,1);assert.equal(s.calls[0].options.body,s.file);assert.equal(s.calls[0].options.headers['Content-Type'],'audio/mpeg');assert.match(s.nodes['#mp3-status'].textContent,/MP3 ricevuto/);assert.equal(s.nodes['#upload-mp3'].disabled,false)});
test('backend error is shown without a false success and leaves retry possible',async()=>{const s=setup({experimental:true,capabilities:{mp3Prepare:true}},{uploadFails:true});await assert.rejects(s.ctx.uploadMp3(),/Motore non disponibile/);assert.equal(s.nodes['#mp3-status'].textContent,'Motore non disponibile');assert.equal(s.nodes['#upload-mp3'].disabled,false);assert.equal(s.toasts.length,0)});
test('Rust portable original import adds MP3 without claiming separation',async()=>{
  const s=setup({experimental:true,capabilities:{mp3Prepare:false,originalImport:true}});
  await s.ctx.uploadMp3();
  assert.match(s.calls[0].url,/^\/api\/portable-original\?/);
  assert.match(s.nodes['#upload-mp3'].textContent,/Aggiungi alla libreria/);
  assert.match(s.nodes['#mp3-status'].textContent,/non separate/);
});

test('with SCNet ready, preparation ignores stale original-only choices',async()=>{
  const state={experimental:true,capabilities:{mp3Prepare:true,originalImport:true}};
  const s=setup(state);
  s.nodes['#mp3-original-only']={checked:false};
  s.nodes['#mp3-original-choice']={hidden:true};
  await s.ctx.uploadMp3();
  assert.equal(s.nodes['#mp3-original-choice'].hidden,true);
  assert.match(s.calls[0].url,/^\/api\/mp3\?/);
  s.nodes['#mp3-original-only'].checked=true;
  await s.ctx.uploadMp3();
  assert.match(s.calls[1].url,/^\/api\/mp3\?/);
});

test('a local video uses the Rust media endpoint only when advertised',async()=>{
  const s=setup({experimental:true,capabilities:{mp3Prepare:true,originalImport:true,mediaPrepare:true}});
  s.file.name='source.webm';
  s.nodes['#mp3-original-only']={checked:true};
  s.nodes['#mp3-original-choice']={hidden:true};
  await s.ctx.uploadMp3();
  assert.equal(s.nodes['#mp3-original-choice'].hidden,true);
  assert.match(s.calls[0].url,/^\/api\/local-media\?.*&format=webm$/);
  assert.equal(s.calls[0].options.headers['Content-Type'],'video/webm');
  s.ctx.data.capabilities.mediaPrepare=false;
  await s.ctx.uploadMp3();
  assert.equal(s.calls.length,1);
});

test('Demucs announces installation and unavailable profiles cannot be selected silently',async()=>{
  const state={experimental:true,capabilities:{mp3Prepare:true},separationProfiles:[
    {id:'scnet_int8',channels:4,available:true},
    {id:'cpu5',channels:5,available:true},
    {id:'cpu6',channels:6,available:false},
  ]};
  const s=setup(state);
  const picker=s.nodes['#mp3-model']={value:'cpu5',dataset:{selectedProfile:'cpu5'}};
  await s.ctx.uploadMp3();
  assert.match(picker.innerHTML,/value="cpu5"/);
  assert.match(picker.innerHTML,/value="cpu6" disabled>Demucs · 6 tracce/);
  assert.match(s.calls[0].url,/&model=cpu5$/);
  state.separationProfiles[1].available=false;
  await assert.rejects(s.ctx.uploadMp3(),/Scegli un modello disponibile/);
  assert.equal(s.calls.length,1);
  state.separationProfiles[2].installed=true;
  s.ctx.renderPreparationModel('mp3-model');
  assert.match(picker.innerHTML,/value="cpu6" disabled>Demucs · 6 tracce · verifica in Modelli/);
  state.separationProfiles[2].memoryReady=false;
  s.ctx.renderPreparationModel('mp3-model');
  assert.match(picker.innerHTML,/value="cpu6" disabled>Demucs · 6 tracce · RAM insufficiente/);
  state.separationProfiles[2].memoryReady=true;
  state.separationProfiles[2].available=true;
  s.ctx.renderPreparationModel('mp3-model');
  assert.match(picker.innerHTML,/value="cpu6">Demucs · 6 tracce/);
});

test('on demand fetches the selected model only with resources and consent, then checks readiness again',async()=>{
  const profile={id:'cpu6',installed:false,available:false};
  const {ctx}=setup({separationProfiles:[profile]});
  const downloads=[];
  assert.equal(ctx.vfCanPrepare(profile),false);
  ctx.VFModelSetup={can:()=>true,ensure:async id=>downloads.push(id)};
  for(const key of ['engineReady','memoryReady','diskReady']){
    assert.equal(ctx.vfCanPrepare({...profile,[key]:false}),false);
  }
  ctx.api=async()=>({separationProfiles:[{...profile,available:true}]});
  await ctx.vfRequireModel('cpu6');
  await ctx.vfRequireModel('cpu6');
  assert.deepEqual(downloads,['cpu6']);
  ctx.data.separationProfiles=[profile];
  ctx.api=async()=>({separationProfiles:[profile]});
  await assert.rejects(ctx.vfRequireModel('cpu6'),/Modello non pronto/);
});

test('Originale in the existing model menu skips separation even with a ready model',async()=>{
  const s=setup({experimental:true,capabilities:{mp3Prepare:true,originalImport:true,mediaPrepare:true},
                 separationProfiles:[{id:'cpu6',available:true}]});
  const picker=s.nodes['#mp3-model']={dataset:{selectedProfile:'original'},innerHTML:''};
  s.ctx.renderMp3Availability();
  assert.match(picker.innerHTML,/value="original"/);
  assert.equal(picker.value,'original');
  assert.equal(s.nodes['#upload-mp3'].textContent,'Aggiungi alla libreria');
  await s.ctx.uploadMp3();
  assert.match(s.calls[0].url,/^\/api\/portable-original\?/);
  assert(!s.calls[0].url.includes('model='));
  s.file.name='source.webm';
  s.ctx.renderMp3Availability();
  assert(!picker.innerHTML.includes('value="original"'));
  s.file.name='song.mp3';
  s.ctx.data.capabilities.originalImport=false;
  s.ctx.renderMp3Availability();
  assert(!picker.innerHTML.includes('value="original"'));
  assert(!s.ctx.mp3ImportOriginalOnly(s.ctx.data));
});
