const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync(require('node:path').join(__dirname, 'app.js'), 'utf8');
const alignment = source.slice(source.indexOf('async function saveChordpro(id)'), source.indexOf('async function loadChordSuggestions'));
const id='0123456789abcdef', nextId='fedcba9876543210';
const idle=()=>new Promise(resolve=>setImmediate(resolve));
function deferred(){let resolve;const promise=new Promise(done=>{resolve=done});return {promise,resolve}}
function editor(api) {
  const timers=new Map(),nodes={},catalog=[{id:'whisper-base-q5',installed:true,available:true}];
  let sequence=0;
  const ctx={data:{capabilities:{lyricsAlign:true}},docDrafts:{[id]:'prima strofa'},savedLyricsText:new Map(),
    lyricsAlignState:new Map(),lyricsAlignTimers:new Map(),lyricRequests:new Map(),lyricsQueue:new Set(),
    awaitingLyricsCatalog:new Set(),vfGate:false,lyricsWorkerBusy:false,selectedLyricsProfile:null,setlistFacts:new Map(),
    selectedSongId:id,view:'songs',liveSong:null,document:{addEventListener(){}},VFModelSetup:{lyricProfiles:()=>catalog},
    hasLyricsContent:s=>Boolean(s?.trim()),tr:s=>s,$:key=>nodes[key]??={},api,
    setTimeout:fn=>{timers.set(++sequence,fn);return sequence},clearTimeout:key=>timers.delete(key)};
  vm.createContext(ctx);vm.runInContext(alignment,ctx);
  async function fireTimers(){const actions=Array.from(timers.values());timers.clear();for(const fn of actions)fn();await idle()}
  return {ctx,timers,catalog,fireTimers};
}
function saveSnapshot(ctx,songId,text){ctx.docDrafts[songId]=text;ctx.savedLyricsText.set(songId,text)}
test('salva il testo aggiornato prima di allinearlo e deduplica i render successivi',async()=>{
  const calls=[];
  const {ctx,timers,fireTimers}=editor(async(path,options)=>{calls.push([path,JSON.parse(options.body)]);return {status:'missing-model'}});
  ctx.scheduleLyricsAlign(id);assert.equal(timers.size,0);
  await ctx.saveChordpro(id);
  ctx.docDrafts[id]='strofa aggiornata';await ctx.saveChordpro(id);ctx.scheduleLyricsAlign(id);
  assert.equal(timers.size,1);assert.deepEqual(calls.map(c=>c[0]),['/api/chordpro','/api/chordpro']);
  await fireTimers();ctx.scheduleLyricsAlign(id);
  assert.equal(timers.size,0);assert.equal(ctx.lyricsAlignState.get(id).status,'missing-model');
  assert.deepEqual(calls[2],['/api/lyrics/align',{songId:id,profile:'whisper-base-q5',replaceGenerated:true}]);
});
test('una modifica salvata durante la prima sincronizzazione è elaborata una volta e in sequenza',async()=>{
  const first=deferred(),calls=[];let ctx;
  const ui=editor(async(path)=>{if(path==='/api/chordpro')return {};calls.push(ctx.savedLyricsText.get(id));return calls.length===1?first.promise:{status:'done'}});ctx=ui.ctx;
  await ctx.saveChordpro(id);await ui.fireTimers();assert.equal(ctx.lyricsWorkerBusy,true);
  ctx.docDrafts[id]='seconda versione';await ctx.saveChordpro(id);ctx.scheduleLyricsAlign(id);await ui.fireTimers();
  assert.deepEqual(calls,['prima strofa']);assert.ok(ctx.lyricsQueue.has(id));
  first.resolve({status:'stale'});await idle();
  assert.deepEqual(calls,['prima strofa','seconda versione']);assert.equal(ctx.lyricsQueue.size,0);
  assert.equal(ctx.lyricsAlignState.get(id).status,'done');assert.equal(ctx.lyricsWorkerBusy,false);
});
test('in LIVE non inizia un nuovo lavoro; la coda riparte uscendo dal LIVE',async()=>{
  const posts=[];const {ctx,fireTimers}=editor(async(path,options)=>{posts.push(JSON.parse(options.body).songId);return {status:'empty-text'}});
  ctx.view='live';saveSnapshot(ctx,id,'Testo A');saveSnapshot(ctx,nextId,'Testo B');
  ctx.scheduleLyricsAlign(id);ctx.scheduleLyricsAlign(nextId);await fireTimers();await ctx.drainLyricsQueue();
  assert.deepEqual(posts,[]);assert.equal(ctx.lyricsQueue.size,2);
  ctx.view='songs';await ctx.drainLyricsQueue();assert.deepEqual(posts,[id,nextId]);
});
test('il risultato di un lavoro già avviato entra nel LIVE senza riavviare il trasporto',async()=>{
  const pending=deferred(),draw=[],paths=[];
  const {ctx,fireTimers}=editor(async path=>{paths.push(path);return path==='/api/lyrics/align'?pending.promise:{lrc:'[00:02.00]Testo'}});
  saveSnapshot(ctx,id,'Testo');ctx.scheduleLyricsAlign(id);await fireTimers();
  Object.assign(ctx,{liveSong:{id},view:'live',liveSettings:[{base:true}],liveIndex:0,mixer:{engine:{currentPosition:()=>12}},
    parseLrc:()=>[{time:2,text:'Testo'}],renderLyricsPanel:()=>draw.push('lines'),updateLyrics:t=>draw.push(t)});
  pending.resolve({status:'done'});await idle();
  assert.deepEqual(paths,['/api/lyrics/align','/api/song?id='+id]);assert.deepEqual(draw,['lines',12]);
  assert.equal(ctx.liveSong.lrc,'[00:02.00]Testo');
});
test('il catalogo non ancora pronto trattiene il lavoro e un modello appena installato abilita il nuovo tentativo',async()=>{
  const calls=[];const {ctx,timers,catalog,fireTimers}=editor(async()=>{calls.push(id);return {status:'missing-model'}});
  const profile=catalog.pop();saveSnapshot(ctx,id,'Testo');ctx.scheduleLyricsAlign(id);
  assert.ok(ctx.awaitingLyricsCatalog.has(id));assert.equal(timers.size,0);
  profile.installed=false;catalog.push(profile);ctx.scheduleLyricsAlign(id);await fireTimers();
  ctx.scheduleLyricsAlign(id);assert.equal(timers.size,0);
  profile.installed=true;ctx.scheduleLyricsAlign(id);await fireTimers();assert.equal(calls.length,2);
});
test('editor limita il comando ai brani modificabili del server',()=>{
  const {ctx}=editor(async()=>{});assert.equal(ctx.canAlignLyrics('catalog-demo'),false);
  assert.equal(ctx.canAlignLyrics('p_in_coda'),false);assert.equal(ctx.canAlignLyrics(id),true);
});
test('Whisper riceve la lingua riconosciuta e decide autonomamente se è incerta',async()=>{
  for(const [textLanguage,expected] of [['it','it'],['en-us','en'],[null,undefined]]){
    let body;const {ctx,fireTimers}=editor(async(path,options)=>{body=JSON.parse(options.body);return {status:'missing-model'}});
    ctx.VFTextLanguage={detect:()=>({language:textLanguage})};saveSnapshot(ctx,id,'Testo');ctx.scheduleLyricsAlign(id);await fireTimers();assert.equal(body.language,expected);
  }
});

test('motore occupato, due tentativi aggiuntivi al massimo e nessuna attesa in LIVE',async()=>{
  let n=0;const {ctx,fireTimers,timers}=editor(async()=>{n++;return {status:'busy'}});
  saveSnapshot(ctx,id,'Testo');ctx.scheduleLyricsAlign(id);await fireTimers();assert.equal(n,1);
  ctx.view='live';await fireTimers();assert.equal(n,1);ctx.view='songs';await ctx.drainLyricsQueue();
  assert.equal(n,2);await fireTimers();assert.equal(n,3);assert.equal(timers.size,0);
});
test('un risultato obsoleto riparte sullo stesso testo e poi si ferma',async()=>{
  let n=0;const {ctx,fireTimers,timers}=editor(async()=>({status:++n===1?'stale':'done'}));
  saveSnapshot(ctx,id,'Uno');ctx.scheduleLyricsAlign(id);await fireTimers();await fireTimers();
  assert.equal(n,2);assert.equal(ctx.lyricsAlignState.get(id).status,'done');assert.equal(timers.size,0);
});
test('due salvataggi dello stesso brano mantengono ordine e ultima revisione',async()=>{
  const first=deferred(),calls=[];
  const {ctx}=editor(async(path,opt)=>{calls.push(JSON.parse(opt.body).text);if(calls.length===1)return first.promise;return {}});
  const a=ctx.saveChordpro(id);ctx.docDrafts[id]='ultima';const b=ctx.saveChordpro(id);
  assert.deepEqual(calls,['prima strofa']);first.resolve({});await Promise.all([a,b]);
  assert.deepEqual(calls,['prima strofa','ultima']);assert.equal(ctx.savedLyricsText.get(id),'ultima');
});
test('se il testo cambia durante il rinvio il tentativo precedente decade',async()=>{
  let n=0;const {ctx,fireTimers}=editor(async()=>{n++;return {status:'busy'}});
  saveSnapshot(ctx,id,'Vecchio');ctx.scheduleLyricsAlign(id);await fireTimers();ctx.docDrafts[id]='Nuovo';
  await fireTimers();assert.equal(n,1);assert.equal(ctx.lyricRequests.has(id),false);
});
