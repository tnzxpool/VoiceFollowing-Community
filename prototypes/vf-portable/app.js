const $ = selector => document.querySelector(selector);
const esc = value => String(value ?? '').replace(/[&<>"']/g, char => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[char]));
const tr = (key, options) => (window.vfT?.(key, options) || key);
function setUiText(root, selector, key){
  const element=root.querySelector(selector);if(!element)return;
  const text=[...element.childNodes].find(node=>node.nodeType===Node.TEXT_NODE&&node.nodeValue.trim());
  if(text)text.nodeValue=text.nodeValue.replace(text.nodeValue.trim(),tr(key));
  else element.textContent=tr(key);
}
const labels = {"harmonica":"Armonica","organ":"Organo","accordion":"Fisarmonica","synth":"Sintetizzatore","percussion": "Percussioni", "wind": "Fiati", "woodwind": "Legni", "brass": "Ottoni", "violin": "Violino", "viola": "Viola", "cello": "Violoncello", "doublebass": "Contrabbasso", "flute": "Flauto", "oboe": "Oboe", "clarinet": "Clarinetto", "bassoon": "Fagotto", "saxophone": "Sassofono", "trumpet": "Tromba", "trombone": "Trombone", "tuba": "Tuba", "frenchhorn": "Corno", "kick": "Cassa", "snare": "Rullante", "toms": "Tom", "hh": "Hi-hat", "congas": "Congas", "tambourine": "Tamburello", "timpani": "Timpani", "electricguitar": "Chitarra elettrica", "acousticguitar": "Chitarra acustica",strings:'Archi',choir:'Cori',vocals:'Voce',drums:'Batteria',bass:'Basso',guitar:'Chitarra',piano:'Piano',other:'Altri'};
const defaultRoles = Object.keys(labels);
const CLICK_MAX_GAIN = .34;
function clickOutputGain(click){
  return click.enabled?CLICK_MAX_GAIN*Math.min(100,Math.max(0,Number(click.volume)||0))/100:0;
}
let data = {library:[],pendingSongs:{},setlists:[],jobs:[],selectedSetlist:null,mixPresets:{}};
let view = 'songs';
let selectedId = null;
let singleDraft = '';
let batchDraft = '';
let matchResult = null;
let batchIssues = [];
let batchNotes = [];
let libraryFilter = '';
let addFilter = '';
let songsFilter = '';
let acquireDraft = '';
let acquireAddToSetlist = true;
let acquireSetlistId = null;
let importedMissingIds = [];
let selectedSongId = null;
// The default first row in Brani is not a request to change the setlist.
let pickedForLive = null;
let trackSplit = {songId:null,trackId:null,models:null,modelId:null,consent:false,job:null,busy:false,timer:null};
const trackRecalculationDrafts = new Map();
let activeTrackRecalculation = null;
let trackCleanup = {songId:null,trackId:null,available:false,reason:'',jobs:[],busy:false,timer:null};
let mp3UploadInFlight=false,mp3UploadMessage='';
let youtubeSubmitting=false;
let youtubeSearch=null;
const youtubeChoices=new WeakMap();
let youtubeChoiceSequence=0;
const lyricsLookup=new Map();
const docDrafts = {};
const lyricsAlignState = new Map();
let selectedLyricsProfile;
try { selectedLyricsProfile=localStorage.getItem('vf-lyrics-model'); } catch {}
const lyricsQueue = new Set();
const lyricRequests = new Map();
const savedLyricsText = new Map();
let lyricsWorkerBusy=false;
const awaitingLyricsCatalog=new Set();
const lyricsAlignTimers = new Map();
const docSaveTimers = {};
const chordDocs = {};

let liveEntries = [];
let liveSettings = [];
let liveIndex = 0;
let liveSong = null;
// Rehearsals from Brani have their own settings and never overwrite a concert mix.
let livePreviewList = null;
let liveTempoPending = null;
const liveTempoBySlot = new Map();
const liveBassLevels = new Map();
let lrcLines = [];
let activeLyric = -1;
let mixer = null;
let voiceReady = false;
let voicePlaying = false;
let voicePollTimer = null;
let voiceGeneration = 0;
let trackingLines = [];
let saveTimer = null;
let mixTimer = null;
let saveQueue = Promise.resolve();
let vfStarted=false;
async function vfStartup(){
  if(window.vfChooseLanguage && $('#ui-language')){
    const splash=document.createElement('dialog');
    splash.id='vf-language';
    splash.innerHTML='<form method="dialog"><strong>VoiceFollowing</strong><label for="vf-locale">Lingua / Language</label><button class="button primary" value="continue"></button><small role="alert"></small></form>';
    const pick=$('#ui-language').cloneNode(true);
    pick.id='vf-locale';pick.value=$('#ui-language').value;
    const go=splash.querySelector('button');
    go.before(pick);go.textContent=tr('Continua')+' →';
    splash.setAttribute('aria-labelledby','vf-language-title');
    splash.querySelector('strong').id='vf-language-title';
    pick.removeAttribute('aria-label');
    pick.addEventListener('change',()=>{
      if(window.i18next?.getFixedT)go.textContent=i18next.getFixedT(pick.value)('Continua')+' →';
    });
    document.body.append(splash);
    splash.oncancel=e=>e.preventDefault();
    splash.querySelector('form').onsubmit=async e=>{
      e.preventDefault();go.disabled=true;
      if(await window.vfSaveLanguage(pick.value))splash.close();
      else {
        go.disabled=false;
        splash.querySelector('small').textContent=tr('Riprova');
        if(!splash.querySelector('[data-skip]')){
          const skip=document.createElement('button');skip.type='button';skip.dataset.skip='1';
          skip.textContent=tr('Continua');skip.onclick=()=>splash.close();go.after(skip);
        }
      }
    };
    await new Promise(resolve=>{splash.onclose=resolve;splash.showModal()});
    splash.remove();
  }
  await refresh();
  document.documentElement.removeAttribute('data-vf-start');
  vfStarted=true;
  if(location.hash)await openRehearsalBookmark();
  if(/^#(?:live|prova)/.test(location.hash) && view!=='live')void processBeatPreparation();
}
const cancellingJobs = new Set();
let lastNotifiedUpdate = '';
let liveWidgetLayout={floating:false,x:0,y:0,width:280,height:260,transitionSeconds:3};
let liveLoadGeneration=0;
let liveTransition=null;
let liveMixerClosing=Promise.resolve();
const beatPreparationQueue=new Set();
const beatPreparationStatus=new Map();
let beatPreparationRunning=false;
let beatJobHistoryReady=false;

function saveLiveWidgetLayout(){api('/api/ui-layout',{method:'POST',body:JSON.stringify(liveWidgetLayout)}).catch(error=>showToast(error.message))}

function setLiveQueue(open){
  const button=$('#stage-queue');
  if(!button)return;
  if(open&&matchMedia('(max-width: 899px)').matches)setStageMix(false);
  if(!open&&$('#view-live').classList.contains('queue-open')){
    $('#live-setlist-widget .queue-change').hidden=true;
    if($('#live-setlist-widget').contains(document.activeElement))button.focus({preventScroll:true});
  }
  $('#view-live').classList.toggle('queue-open',open);
  button.setAttribute('aria-expanded',String(open));
  if(open)renderLiveSetlistWidget();
}
function renderLiveSetlistWidget(){
  const widget=$('#live-setlist-widget');
  if(!widget)return;
  widget.hidden=!liveEntries.length;
  widget.querySelector('strong').textContent=tr('Scaletta');
  widget.querySelector('small').textContent=liveEntries.length?`${liveIndex+1} / ${liveEntries.length}`:'';
  widget.querySelector('.queue-change').hidden=true;
  const list=widget.querySelector('.setlist-widget-list');
  const focused=list.contains(document.activeElement);
  list.innerHTML=liveEntries.map((id,index)=>{
    const song=songById(id),title=song?.title||'—',artist=song?.artist||'',issue=setlistAudioIssue(id);
    const current=index===liveIndex;
    return `<button type="button" class="setlist-widget-row${current?' current':''}${issue?' missing-audio':''}" data-live-slot="${index}"${current?' aria-current="step"':''} title="${esc((artist?artist+' — '+title:title)+(issue?' · '+tr(issue):''))}">
      <span class="number">${index+1}</span><span class="name"><span class="queue-song-name">${esc(title)}${issue?' ⚠':''}</span><small>${esc(artist)}</small></span></button>`;
  }).join('');
  const row=list.querySelector('.current');
  if(!row)return;
  if(focused)row.focus({preventScroll:true});
  if(!list.clientHeight)return;
  // Centre on whole rows. Titles can span two lines, so fixed pixel steps would
  // cut off the first visible title or conceal the current song on a phone.
  let first=row,above=Math.max(0,(list.clientHeight-row.offsetHeight)/2);
  while(first.previousElementSibling&&first.previousElementSibling.offsetHeight<=above){
    first=first.previousElementSibling;
    above-=first.offsetHeight;
  }
  list.scrollTop+=first.getBoundingClientRect().top-list.getBoundingClientRect().top;
}
async function selectLiveSlot(index){
  if(view!=='live'||!Number.isInteger(index)||index<0||index>=liveEntries.length)return;
  cancelLiveTransition();
  $('#live-transition-status').textContent='';
  setLiveQueue(false);
  if(index===liveIndex&&liveSong?.id===liveEntries[index]&&(mixer||!liveSettings[liveIndex].base)){
    if(!mixer?.playing&&!voicePlaying)playButton(false,Boolean(mixer?.loading));
    return;
  }
  liveIndex=index;
  await loadLiveSong();
}
function initLiveSetlistWidget(){
  const widget=document.createElement('section');
  widget.id='live-setlist-widget';
  widget.className='live-setlist-widget';
  widget.hidden=true;
  widget.innerHTML=`<div class="setlist-widget-header"><strong></strong><small></small>
    <button class="queue-close" type="button" aria-label="${esc(tr('Chiudi'))}">×</button></div>
    <div class="setlist-widget-list"></div>
    <div class="queue-change" hidden><span role="status"></span>
      <button type="button" data-confirm-slot></button>
      <button type="button" data-cancel-slot>×</button>
    </div>`;
  $('.live-layout').prepend(widget);
  const compact=matchMedia('(max-width: 650px)');
  const selector=$('.live-setlist-select');
  const moveSelector=()=>{
    if(compact.matches)widget.querySelector('.setlist-widget-header').after(selector);
    else $('#stage-queue').after(selector);
  };
  compact.addEventListener('change',moveSelector);
  moveSelector();
  const prompt=widget.querySelector('.queue-change');
  const accept=prompt.querySelector('[data-confirm-slot]');
  const cancel=prompt.querySelector('[data-cancel-slot]');
  cancel.setAttribute('aria-label',tr('Annulla'));
  const focusRequestedRow=()=>widget.querySelector(`[data-live-slot="${accept.dataset.slot}"]`)?.focus();
  cancel.onclick=()=>{prompt.hidden=true;focusRequestedRow()};
  // A held Enter on a song must never also confirm stopping the playing track.
  accept.onkeydown=event=>{if(event.repeat&&event.key==='Enter')event.preventDefault()};
  widget.querySelector('.queue-close').onclick=()=>{setLiveQueue(false);$('#stage-queue').focus()};
  widget.querySelector('.setlist-widget-list').onclick=event=>{
    const row=event.target.closest('[data-live-slot]');
    if(!row)return;
    prompt.hidden=true;
    const index=Number(row.dataset.liveSlot);
    if((mixer?.playing||voicePlaying)&&index!==liveIndex){
      prompt.querySelector('span').textContent=songById(liveEntries[index])?.title||'';
      accept.textContent=tr('Ferma e cambia brano');
      accept.dataset.slot=String(index);
      prompt.hidden=false;
      accept.focus({preventScroll:true});
      return;
    }
    selectLiveSlot(index).catch(error=>showToast(error.message));
  };
  accept.onclick=()=>{
    prompt.hidden=true;
    focusRequestedRow();
    selectLiveSlot(Number(accept.dataset.slot)).catch(error=>showToast(error.message));
  };
  api('/api/ui-layout').then(layout=>{
    liveWidgetLayout={...liveWidgetLayout,...layout};
    $('#live-transition-seconds').value=liveWidgetLayout.transitionSeconds;
  }).catch(()=>{});
}
async function checkUpdateStatus(){
  if(!data.app?.updates?.enabled||view==='live')return;
  const status=await api('/api/update-status');
  if(status.status==='ready'&&status.version&&lastNotifiedUpdate!==status.version){
    lastNotifiedUpdate=status.version;
    showToast(`${tr('Aggiornamento')} ${status.version} ${tr('pronto: si installerà quando chiudi VoiceFollowing')}`);
  }
}

window.vfRequestClose=()=>true;
let applicationExiting=false;
async function finishApplicationExit(explicitLiveExit=false){
  if(applicationExiting)return;
  applicationExiting=true;
  try{
    if(saveTimer && currentSetlist())await saveSetlist(currentSetlist());
    await saveQueue;
    for(const id of Object.keys(docSaveTimers)){
      if(docDrafts[id]!==undefined && savedLyricsText.get(id)!==docDrafts[id]){
        clearTimeout(docSaveTimers[id]);
        await saveChordpro(id);
      }
    }
    await Promise.all(saveChordpro.pending?.values()||[]);
    if(view==='live' && !explicitLiveExit)return;
    if(window.chrome?.webview){window.chrome.webview.postMessage('vf-finish-close');return}
    if(!data.app?.canExit)return;
    const result=await fetch('/api/session/exit',{method:'POST',headers:{'X-VF-Exit':'desktop'}});
    if(result.status!==204){showToast(tr('Elaborazione in corso'));return}
    window.close();
    location.replace('about:blank');
  }catch(error){showToast(error.message)}
  finally{applicationExiting=false}
}
function requestApplicationExit(){
  if(window.vfRequestClose())void finishApplicationExit(view==='live');
}
function showToast(message){const node=$('#toast');node.textContent=message;node.hidden=false;clearTimeout(showToast.timer);showToast.timer=setTimeout(()=>node.hidden=true,3500)}
function duration(seconds){seconds=Math.max(0,Math.floor(Number(seconds)||0));return `${Math.floor(seconds/60)}:${String(seconds%60).padStart(2,'0')}`}
async function api(url,options={}){const response=await fetch(url,{headers:{'Content-Type':'application/json'},...options});const body=await response.json();if(!response.ok)throw Object.assign(Error(body.error||tr('Operazione non riuscita')),{status:response.status});return body}
async function refresh(){
  const previousSongs=beatJobHistoryReady?new Set(data.library.map(song=>song.id)):null;
  const previousJobs=new Map(data.jobs.map(item=>[item.id,item.status]));
  data=await api('/api/state');
  if(data.app?.version && $('#go-home small')) $('#go-home small').textContent=data.app.version.replace(' RC',' · RC');
  if(data.capabilities?.completeScan===true&&typeof vfResumeCompleteImports==='function')vfResumeCompleteImports();
  if(!selectedId||!data.setlists.some(item=>item.id===selectedId))selectedId=data.selectedSetlist||data.setlists[0]?.id;
  const completed=data.jobs.filter(item=>beatJobHistoryReady&&previousJobs.get(item.id)!=='complete'&&item.status==='complete');
  beatJobHistoryReady=true;
  const added=previousSongs?data.library.filter(song=>!previousSongs.has(song.id)).map(song=>song.id):[];
  for(const id of new Set([...added,...completed.flatMap(job=>job.resultSongIds||[])])){
    if(canAlignLyrics(id))loadSongDocument(id,true).catch(()=>{});
  }
  if(!previousSongs)queueBeatPreparation(currentSetlist()?.songIds||[],!vfStarted&&/^#(?:live|prova)/.test(location.hash));
  else if(added.length)queueBeatPreparation(added);
  if(completed.length){
    showToast(tr('Brani aggiunti alla Libreria'));
    queueBeatPreparation(completed.flatMap(job=>job.resultSongIds||[]));
  }
  render();
  checkUpdateStatus().catch(()=>{});
}
function currentSetlist(){return vfOpenFile||livePreviewList||data.setlists.find(item=>item.id===selectedId)||null}
function songById(id){return vfOpenFile?.songs.get(id)||data.library.find(item=>item.id===id)||data.pendingSongs?.[id]}
function beatPreparationSongIds(ids){
  const available=new Set(data.library.filter(song=>song.available!==false).map(song=>song.id));
  return [...new Set(ids)].filter(id=>!id.startsWith('p_')&&available.has(id));
}
function beatMapUrl(id){return `/api/beat-map?songId=${encodeURIComponent(id)}`}
function queueBeatPreparation(ids,defer=false){
  if(data.capabilities?.beatMap!==true)return;
  for(const id of beatPreparationSongIds(ids)){
    if(beatPreparationQueue.has(id))continue;
    beatPreparationQueue.add(id);
    beatPreparationStatus.set(id,'pending');
  }
  if(!defer)void processBeatPreparation();
}
async function processBeatPreparation(){
  if(vfGate||beatPreparationRunning||view==='live'||!beatPreparationQueue.size)return;
  beatPreparationRunning=true;
  try{
    for(const id of beatPreparationQueue){
      if(vfGate||view==='live')break;
      try{
        let accepted=false;
        while(!vfGate&&view!=='live'&&beatPreparationQueue.has(id)){
          const result=accepted?await api(beatMapUrl(id)):
            await api('/api/beat-map',{method:'POST',body:JSON.stringify({songId:id})});
          if(result.status==='pending'||(accepted&&result.status==='missing')){
            accepted=result.status==='pending'&&result.busy!==true;
            await new Promise(resolve=>setTimeout(resolve,result.busy?600:240));
            continue;
          }
          beatPreparationStatus.set(id,result.status==='ready'?'ready':'unavailable');
          if(setlistFacts.has(id)){
            setlistFacts.get(id).bpm=result.status==='ready'?result.map?.bpm:null;
            if(view==='scalette')updateSetlistFacts(id);
          }
          beatPreparationQueue.delete(id);
        }
      }catch{
        beatPreparationStatus.set(id,'unavailable');
        beatPreparationQueue.delete(id);
      }
    }
  }finally{beatPreparationRunning=false}
}
function provenanceWarning(song){
  if(song?.provenanceStatus==='conflict')return tr('Alcune tracce potrebbero appartenere a una sorgente diversa. Controlla prima dell’uso.');
  if(song?.provenanceStatus==='unverified')return tr('La provenienza di alcune tracce non è verificabile.');
  return '';
}
function pendingIds(list=currentSetlist()){return [...new Set((list?.songIds||[]).filter(id=>id.startsWith('p_')))]}
const jobHistoryKey='vf-hidden-job-results-v1';
let hiddenJobResults=[];
try{
  const saved=JSON.parse(localStorage.getItem(jobHistoryKey)||'[]');
  if(Array.isArray(saved))hiddenJobResults=saved.filter(id=>typeof id==='string').slice(-100);
}catch{}
function dismissibleJob(job){return ['complete','cancelled','failed','interrupted'].includes(job?.status)}
function dismissJobResult(id){
  if(!dismissibleJob(data.jobs.find(job=>job.id===id)))return;
  hiddenJobResults=[...hiddenJobResults.filter(existing=>existing!==id),id].slice(-100);
  try{localStorage.setItem(jobHistoryKey,JSON.stringify(hiddenJobResults))}catch{}
}
function setlistAudioIssue(id){
  const song=songById(id);
  if(song?.textOnly)return '';
  if(!id.startsWith('p_'))return !song||song.available===false?'File audio mancante':'';
  const last=data.jobs.findLast(job=>job.pendingIds?.includes(id));
  if(last?.status==='failed')return (last.message!=='Preparazione non riuscita'&&last.message)||'Il motore non ha indicato la causa. Riprova in Brani › Attività.';
  if(['cancelled','interrupted'].includes(last?.status))return 'Interrotto';
  return 'Da preparare';
}
function visibleJobs(){
  const newestBySong=new Map();
  for(const job of data.jobs.slice().reverse())for(const id of job.pendingIds||[])if(!newestBySong.has(id))newestBySong.set(id,job.id);
  return data.jobs.filter(job=>{if(dismissibleJob(job)&&hiddenJobResults.includes(job.id))return false;if(job.status==='complete'&&job.resultSongIds?.length&&!job.resultSongIds.some(id=>data.library.some(song=>song.id===id)))return false;if(job.status==='needs_review'&&job.pendingIds?.length&&!job.pendingIds.some(id=>data.pendingSongs?.[id]))return false;return !job.pendingIds?.length||job.pendingIds.some(id=>newestBySong.get(id)===job.id)});
}
function defaultLevels(id){const song=songById(id),base=new Set(['original','drums','bass','guitar','piano','other']);return Object.fromEntries((song?.tracks||[]).map(track=>[track.id,data.mixPresets?.[id]?.[track.id]??(track.defaultGain===0?0:base.has(track.id)?80:0)]))}
function settingsFor(list,index){
  const saved=list?.settings?.[index]||{},click=saved.click||{},id=list.songIds[index];
  const defaults=defaultLevels(id);
  const savedLevels=Object.entries(saved.levels||{}).filter(([role])=>id.startsWith('p_')||Object.hasOwn(defaults,role));
  return {base:saved.base!==false,speed:Number(saved.speed??1),key:Number(saved.key??0),
    levels:{...defaults,...Object.fromEntries(savedLevels)},voiceLanguage:['it','en-us'].includes(saved.voiceLanguage)?saved.voiceLanguage:'auto',
    click:{enabled:click.enabled===true,volume:Number(click.volume??35),bpm:Number(click.bpm??120),offset:Number(click.offset??0),
      auto:click.auto??(click.bpm===undefined||(click.bpm===120&&(!click.offset||click.offset===0))),detected:click.detected===true,continuous:click.continuous!==false,...(Number.isInteger(click.phaseTrimMs)&&Math.abs(click.phaseTrimMs)<=250&&click.phaseTrimMs!==0?{phaseTrimMs:click.phaseTrimMs}:{}),...(click.doubleTime&&click.auto?{doubleTime:true}:{})}};
}
function allSettings(list){return (list?.songIds||[]).map((_,index)=>settingsFor(list,index))}
function replacementLevels(song,levels,changedRole){
  const updated={...levels};
  const groups=new Map();
  for(const entry of song?.refinements||[]){
    if(entry.intent!=='propose-replacement')continue;
    const outputs=entry.outputTrackIds.filter(role=>Object.hasOwn(levels,role));
    if(!outputs.length)continue;
    if(!groups.has(entry.inputTrackId))groups.set(entry.inputTrackId,[]);
    groups.get(entry.inputTrackId).push(outputs);
  }
  for(const [input,alternatives] of groups){
    const explicitOriginal=changedRole===input&&updated[input]>0;
    const active=explicitOriginal?undefined:
      alternatives.find(outputs=>outputs.includes(changedRole)&&updated[changedRole]>0)||
      alternatives.find(outputs=>outputs.some(role=>updated[role]>0));
    if(active&&Object.hasOwn(updated,input))updated[input]=0;
    for(const outputs of alternatives)if(outputs!==active)for(const role of outputs)updated[role]=0;
  }
  return updated;
}
function levelsFor(id){
  const current=liveEntries[liveIndex]===id&&liveSettings[liveIndex];
  return replacementLevels(current&&liveSong?.id===id?liveSong:songById(id),
    current?current.levels:defaultLevels(id));
}
function playButton(playing,loading=false,message='Carico la base'){
  if(liveTempoPending?.committing)loading=true;
  if(loading)message=tr(message);
  if(liveTransition){playing=true;loading=false}
  const button=$('#live-play'),base=liveSettings[liveIndex]?.base!==false;
  setLiveTempoBusy(loading);
  button.disabled=loading;
  button.innerHTML=loading?`◌ <span>${esc(message)}</span>`:playing?`Ⅱ <span>${esc(tr('Pausa'))}</span>`:base?`▶ <span>${esc(tr('Avvia'))}</span>`:`▶ <span>${esc(tr('Segui voce'))}</span>`;
  button.setAttribute('aria-label',loading?message:playing?tr('Metti in pausa'):base?tr('Avvia la base'):tr('Avvia il seguito del canto dal microfono'));
  const detail=$('#live-open-song-detail');
  if(detail){
    detail.hidden=playing||loading||!liveSong?.id||liveSong.id.startsWith('p_');
    detail.textContent=liveSong?.fileAudio?tr('Testo e accordi'):tr('Apri scheda brano');
  }
}
let vfGate=false,vfLow=false;
function vfRelease(...ids){
 for(const id of ids){
  const p=document.getElementById(id);if(!p)continue;
  p.pause();p.removeAttribute('src');p.load();
  if(id==='track-preview-player')$('#track-preview-bar').hidden=true
 }
}
const vfLiveButton=()=>document.querySelector('.main-nav [data-view="live"]');
let vfProbeId=0;
async function vfReadiness(){
 const id=++vfProbeId, ctrl=new AbortController(),timer=setTimeout(()=>ctrl.abort(),vfGate?15000:3500);
 let state='unknown',message=tr('Stato non disponibile');
 try{
  const c=await api('/api/live-readiness',{signal:ctrl.signal,cache:'no-store'});
  if(typeof c.busy!=='boolean'||typeof c.lowMemory!=='boolean')throw Error();
  const reasons={filter:'Elaborazione della traccia',song:'Preparazione del brano',queue:'Brani in coda',lyrics:'Sincronizzazione del testo',beat:'Calcolo del click'};
  state=c.busy||lyricsWorkerBusy?'busy':c.lowMemory?'low':'ready';
  message=tr(state==='busy'?(reasons[lyricsWorkerBusy?'lyrics':c.reason]||'Elaborazione in corso'):state==='low'?'Memoria disponibile ridotta':'Pronto per LIVE');
 }catch{}finally{clearTimeout(timer)}
 const button=vfLiveButton();
 if(button&&id===vfProbeId){
  button.dataset.ready=state;
  button.dataset.hint=message;
  button.setAttribute('aria-description',message);
 }
 return {state,message};
}
async function vfCheckLive(){
 const {state,message}=await vfReadiness();
 if(state==='unknown'||state==='busy'){
  showToast(message+'. '+tr(state==='busy'?'LIVE sarà disponibile al termine del lavoro. Puoi continuare in Brani e Scalette.':'Riprova'));
  return false;
 }
 vfLow=state==='low';
 vfRelease('track-preview-player','song-preview-player');
 return true;
}
function vfPoll(){
 if(!document.hidden&&!vfGate&&view!=='live')void vfReadiness();
}
window.addEventListener('load',vfPoll);
document.addEventListener('visibilitychange',vfPoll);
setInterval(vfPoll,3500);


async function navigate(next,liveRequest=null){
 if(vfGate)return;
 if(next==='live'&&view!=='live'&&(liveRequest?.list||currentSetlist())?.songIds.length){
  vfGate=true;
  let ok=false;
  try{ok=await vfCheckLive()}finally{vfGate=false}
  if(!ok){void processBeatPreparation();void drainLyricsQueue();return}
 }
  let toOpen=null;
  if(next==='live'&&(!liveEntries.length||view!=='live')){const list=liveRequest?.list||currentSetlist();if(!list?.songIds.length){showToast(tr('Aggiungi almeno un brano alla scaletta'));next='scalette'}else toOpen=list}
  if(view==='live'&&next!=='live'){
    if(!vfOpenFile && liveSong?.id && !liveSong.id.startsWith('p_')){
      selectedSongId=pickedForLive=liveSong.id;
      if(songsFilter && !(liveSong.title+' '+liveSong.artist).toLocaleLowerCase().includes(songsFilter.toLocaleLowerCase()))songsFilter='';
    }
    if(livePreviewList && mixer?.engine && liveSong?.id===liveEntries[liveIndex]){
      const pos=liveClockPosition(mixer.engine.currentPosition(),mixer.fixed,null);
      rememberAudition(liveSong.id, pos>liveSong.duration-.5?0:pos);
    }
    if(mixer?.engine && mixer.fixed && liveSong?.id===liveEntries[liveIndex] && typeof rememberLiveTempo==='function')
      rememberLiveTempo(liveSong.id,mixer.fixed.bpm);
    cancelLiveTransition();
    cancelLiveTempo();
    ++liveLoadGeneration;
    ++voiceGeneration;
    stopMixer();
    await Promise.all([stopVoice(),flushLiveMix()]);
    livePreviewList=null;
    vfOpenFile=null;
    liveSong=null;
    liveEntries=[];
    liveSettings=[];
    liveTempoBySlot.clear();
    setLiveQueue(false);
  }
  if(view==='songs'&&next!=='songs'){
    unloadSongTempo();
    $('#song-preview-player')?.pause();
    closeTrackRecalculation();
    $('#track-preview-player').pause();
    $('#track-preview-bar').hidden=true;
  }
  if(next==='scalette'&&view!=='scalette'){setlistFacts.clear();queueBeatPreparation(currentSetlist()?.songIds||[])}
  if(next!==view){
    setStageMix(false);
    $('.live-playback-menu').open=false;
    if(next==='songs'&&!$('.mp3-import').dataset.visited){
      $('.mp3-import').open=!data.library.length;
      $('.mp3-import').dataset.visited='1';
    }
  }
  view=next;
  render();
  if(toOpen){await openLive(toOpen,liveRequest);if(vfLow&&view==='live')showToast('Memoria disponibile ridotta · LIVE attivo')}
  if(next!=='live'){void processBeatPreparation();void drainLyricsQueue()}
  window.scrollTo(0,0);
}
function workPhase(job){
  if(job.queued)return tr('In coda');
  const p=job.progress;
  if(job.audioFiles)return tr('Salvataggio')+' · '+job.audioFiles+'/5 MP3';
  const instrument=['Chitarra','Basso'].includes(job.message)?tr(job.message):'';
  if(p?.total>0&&p.done>=p.total)return tr('Salvataggio')+' · '+(instrument||'MP3');
  if(p?.total>0)return (instrument||tr('Separazione'))+' '+p.done+'/'+p.total;
  return tr(job.message||'In corso');
}
function vfWorkStatus(){
  let bar=$('#vf-work-status');
  const job=data.jobs.find(j=>j.status==='running'&&!j.queued)||data.jobs.find(j=>j.status==='running');
  const sync=[...lyricsAlignState.values()].find(s=>s.running&&s.started);
  if((!job&&!sync)||view==='live'){bar?.remove();return}
  if(!bar){
    bar=document.createElement('button');bar.id='vf-work-status';bar.type='button';
    bar.innerHTML='<span></span><progress></progress><small></small>';
    bar.onclick=async()=>{
      await navigate('songs');
      if(data.jobs.some(j=>j.status==='running')&&$('#songActivity')?.hidden)$('#showJobs')?.click();
    };
    document.body.append(bar);
  }
  const p=job?.progress, measured=p&&p.total>0&&p.done<p.total;
  const phase=job?workPhase(job):tr(sync.message)+' · Whisper';
  const now=Date.now();
  const elapsed=Math.max(0,(now-(job?Date.parse(job.startedAt||job.createdAt):sync.started))/1000)||0;
  const warn=job&&['Chitarra','Basso'].includes(job.message)&&now-Date.parse(job.phaseStartedAt||job.startedAt)>=900000;
  bar.classList.toggle('slow',!!warn);
  const title=bar.querySelector('span');
  if(title.textContent!==phase)title.textContent=phase;
  const meter=bar.querySelector('progress');
  meter.setAttribute('aria-label',phase);
  if(measured){meter.max=p.total;meter.value=p.done}else meter.removeAttribute('value');
  const eta=measured&&p.remainingSeconds>0?' · ~'+Math.ceil(p.remainingSeconds/60)+' min':'';
  bar.querySelector('small').textContent=warn?tr('Elaborazione lunga'):duration(elapsed)+eta+'  ›';
  bar.title=tr('Il lavoro prosegue anche se cambi schermata.');
}
setInterval(vfWorkStatus,1000);
function render(){
  vfWorkStatus();
  $('#vf-credits').hidden=view==='live';
  renderMp3Availability();
  renderYoutubeDirect();
  document.body.classList.toggle('live-mode',view==='live');
  for(const name of ['home','prepara','songs','scalette','live'])$(`#view-${name}`).hidden=view!==name;
  document.querySelectorAll('[data-view]').forEach(button=>button.classList.toggle('active',button.dataset.view===view));
  $('#top-status').textContent=`${data.library.filter(song=>song.available!==false).length} ${tr('brani disponibili')}`;
  const preview=currentSetlist();
  $('#preview-title').textContent=preview?.title||tr('La tua scaletta');
  const previewCount=preview?.songIds.length||0;
  $('#home-title').innerHTML=previewCount?`${esc(tr('La tua serata,'))}<br><em>${esc(tr('già pronta.'))}</em>`:`${esc(tr('La tua musica,'))}<br><em>${esc(tr('inizia qui.'))}</em>`;
  $('#preview-status').textContent=tr(previewCount?'PRONTA PER LA SERATA':'LA TUA PRIMA SCALETTA');
  $('#hero-count').textContent=`${previewCount} ${tr(previewCount===1?'BRANO':'BRANI')}`;
  document.querySelectorAll('.preview-song').forEach((row,index)=>{const song=songById(preview?.songIds[index]);row.hidden=!song;if(song){row.querySelector('strong').textContent=song.title;row.querySelector('small').textContent=song.artist;row.querySelector('b').textContent=song.id.startsWith('p_')?'○':'●'}});
  $('#home-library-count').textContent=`${data.library.length} ${tr('brani nella Libreria')}`;
  if(view==='prepara')renderPrepare();
  if(view==='songs'){renderSongs();studioUpdate()}
  if(view==='scalette')renderSetlists();
  if(view==='live')renderLive();
}
function renderPrepare(){
  $('#prepare-count').textContent=`${data.library.length} ${tr('brani in Libreria')}`;
  $('#song-single').value=singleDraft;
  $('#batch-list-input').value=batchDraft;
  $('#library-search').value=libraryFilter;
  renderMatch();
  renderBatchIssues();
  const jobs=visibleJobs().slice().reverse();
  $('#job-list').innerHTML=jobs.length?jobs.map(job=>`<div class="job-card"><span class="job-state ${esc(job.status)}">${esc(tr(({running:'In corso',complete:'Pronto',needs_review:'Da scegliere',failed:'Errore',interrupted:'Interrotto'})[job.status]||job.status))}</span><strong>${esc(job.text.length>95?job.text.slice(0,92)+'…':job.text)}</strong><p>${esc(job.message||'')}</p>${(job.review||[]).map(item=>`<div class="review-row">${esc(item.title||item.input||item.reason||JSON.stringify(item))}</div>`).join('')}</div>`).join(''):`<div class="job-empty">${esc(tr('Qui vedrai i brani mentre VF li prepara.'))}<br>${esc(tr('Il lavoro prosegue anche se cambi schermata.'))}</div>`;
  renderReviewChoices();
  const filtered=data.library.filter(song=>`${song.title} ${song.artist}`.toLocaleLowerCase().includes(libraryFilter.toLocaleLowerCase())).sort((a,b)=>a.title.localeCompare(b.title,document.documentElement.lang));
  const list=$('#library-list'),scroll=list.scrollTop;
  list.innerHTML=filtered.map(song=>`<div class="library-row"><span class="row-title" title="${esc(song.title)}">${esc(song.title)}</span><span class="row-artist" title="${esc(song.artist)}">${esc(song.artist)}</span><span class="row-meta">${song.textStatus==='missing'?esc(tr('Solo audio')):duration(song.duration)}</span><button type="button" data-add="${song.id}" aria-label="${esc(tr('Aggiungi'))} ${esc(song.title)} ${esc(tr('alla scaletta'))}">${esc(tr('Aggiungi +'))}</button></div>`).join('')||`<p class="empty-list">${esc(tr('Nessun brano trovato.'))}</p>`;
  list.scrollTop=scroll;
  renderPrepareSidebar();
}
function renderPrepareSidebar(){
  const list=currentSetlist(),ids=list?.songIds||[],missing=pendingIds(list);
  $('#prepare-setlist-picker').innerHTML=data.setlists.map(item=>`<option value="${esc(item.id)}" ${item.id===selectedId?'selected':''}>${esc(item.title)}</option>`).join('');
  $('#sidebar-count').textContent=`${ids.length} ${tr(ids.length===1?'brano':'brani')}`;
  $('#prepare-missing-count').textContent=missing.length?`${missing.length} ${tr(missing.length===1?'brano da preparare':'brani da preparare')}`:tr('Audio pronto per tutti i brani');
  $('#prepare-missing').disabled=!missing.length||data.jobs.some(job=>job.status==='running'&&job.pendingIds?.some(id=>missing.includes(id)));
  const panel=$('#prepare-setlist-items'),scroll=panel.scrollTop;
  panel.innerHTML=ids.length?ids.map((id,index)=>{const song=songById(id),pending=id.startsWith('p_');return `<div class="mini-setlist-row"><span class="mini-index">${String(index+1).padStart(2,'0')}</span><span class="mini-song"><strong>${esc(song?.title||tr('Brano assente'))}</strong><small>${esc(song?.artist|| (pending?tr('Titolo da verificare'):''))}</small></span><span class="mini-status ${pending?'':'ready'}">${esc(tr(pending?'Da preparare':'Pronto'))}</span></div>`}).join(''):`<div class="empty-list">${esc(tr('Aggiungi il primo brano.'))}</div>`;
  panel.scrollTop=scroll;
}
function renderMatch(){
  const panel=$('#match-panel');panel.hidden=!matchResult;if(!matchResult){panel.innerHTML='';return}
  const candidateButtons=matchResult.candidates.map(item=>`<button type="button" data-use-match="${esc(item.id)}">${esc(item.title)} · ${esc(item.artist||tr('artista da indicare'))}${item.status==='pending'?' · '+esc(tr('da preparare')):''}</button>`).join('');
  const heading=tr(matchResult.status==='existing'?'Questo brano è già nella tua Libreria.':matchResult.status==='similar'?'Ho trovato brani simili. Quale intendi?':'Questo titolo non è ancora nella Libreria.');
  panel.innerHTML=`<strong>${esc(heading)}</strong><p>${esc(tr(matchResult.status==='missing'?'Puoi inserirlo subito nella scaletta e preparare l’audio più tardi.':'Controlla la versione prima di aggiungerla: VF non crea una copia senza la tua scelta.'))}</p><div class="match-options">${candidateButtons}<button type="button" class="new-version" data-create-pending="${matchResult.status==='missing'?'normal':'force'}">${esc(tr(matchResult.status==='missing'?'Aggiungi da preparare':'È un altro brano'))}</button></div>`;
}
function renderBatchIssues(){
  $('#batch-review').innerHTML=(batchNotes.map(note=>`<p>${esc(note)}</p>`).join(''))+(batchIssues.length?`<p>${batchIssues.length} ${esc(tr(batchIssues.length===1?'titolo somiglia':'titoli somigliano'))} ${esc(tr('a brani esistenti. Scegli per ciascuno.'))}</p>`+batchIssues.map((issue,index)=>`<div class="batch-issue"><strong>${esc(issue.input)}</strong><div class="match-options">${issue.candidates.map(candidate=>`<button type="button" data-batch-use="${index}:${esc(candidate.id)}">${esc(candidate.title)} · ${esc(candidate.artist)}</button>`).join('')}<button type="button" class="new-version" data-batch-new="${index}">${esc(tr('È un altro brano'))}</button></div></div>`).join(''):'');
}
function safeLocalCandidateUrl(value){return typeof value==='string'&&value.startsWith('/')&&!value.startsWith('//')&&!/[\\\x00-\x20\x7f]/.test(value)}
function renderTrackSplit(){
  const panel=$('#track-split-panel');if(!panel)return;
  const state=trackSplit, song=songById(state.songId);
  if(!song||song.id!==selectedSongId||!state.trackId){panel.hidden=true;return}
  panel.hidden=false;
  const track=song.tracks.find(item=>item.id===state.trackId);
  if(!track){panel.hidden=true;return}
  // Availability must come from the backend after its own checkpoint and engine checks.
  const models=(state.models||[]).filter(model=>model?.available===true&&
    (!model.sourceTrackId||model.sourceTrackId===state.trackId));
  const selectedModel=models.find(model=>model.id===state.modelId)||models[0];
  if(selectedModel&&state.modelId!==selectedModel.id){state.modelId=selectedModel.id;state.consent=false}
  const options=models.map(model=>`<option value="${esc(model.id)}" ${model.id===state.modelId?'selected':''}>${esc(model.label||model.id)}</option>`).join('');
  const hasModels=models.length>0;
  const job=state.job;
  const candidates=Array.isArray(job?.candidates)?job.candidates:[];
  const ready=job?.status==='ready'&&candidates.length>0;
  const progress=typeof job?.progress==='number'&&Number.isFinite(job.progress)?Math.max(0,Math.min(100,job.progress)):null;
  const safeSourceUrl=value=>{try{const u=new URL(value);return u.protocol==='https:'&&!u.username&&!u.password?u.href:''}catch{return ''}};
  const sourceDetails=models.map(model=>{
    const source=safeSourceUrl(model.sourceUrl),terms=safeSourceUrl(model.termsUrl);
    if(!source&&!terms)return '';
    return `<details><summary>${esc(tr('Fonte e condizioni'))} · ${esc(model.label||model.id)}</summary>${source?`<a href="${esc(source)}" target="_blank" rel="noopener noreferrer">${esc(tr('Fonte del modello'))}</a>`:''} ${terms?`<a href="${esc(terms)}" target="_blank" rel="noopener noreferrer">${esc(tr('Condizioni dell’autore'))}</a>`:''}</details>`;
  }).join('');
  let body='';
  if(state.busy&&!job)body=`<p role="status">${esc(tr('Caricamento modelli…'))}</p>`;
  else if(job&&!ready){const status={queued:'In coda',pending:'In coda',running:'In lavorazione',cancelled:'Annullata',failed:'Preparazione non riuscita',interrupted:'Interrotta'};body=`<p role="status">${esc(job.error||job.message||tr(status[job.status]||'Preparazione delle tracce in corso…'))}</p>${progress===null?'':`<progress max="100" value="${progress}">${progress}%</progress>`}${job.canCancel===true&&['queued','pending','running'].includes(job.status)?`<button type="button" class="button secondary" data-split-cancel ${state.busy?'disabled':''}>${esc(tr('Annulla'))}</button>`:''}${['failed','cancelled','interrupted'].includes(job.status)?`<button type="button" class="button secondary" data-split-reset>${esc(tr('Chiudi'))}</button>`:''}`}
  else if(ready){
    const original=`<div><strong>${esc(tr('Originale'))}</strong><button type="button" class="button secondary" data-audition-track="${esc(track.id)}">${esc(tr('Ascolta'))}</button>${auditionStrip(song,track.label)}</div>`;
    const treatments=candidates.map(candidate=>`<div><strong>${esc(candidate.label||candidate.id)}</strong><button type="button" class="button secondary" data-audition-candidate="${esc(candidate.id)}" ${safeLocalCandidateUrl(candidate.url)?'':'disabled'}>${esc(tr('Ascolta'))}</button>${auditionStrip(song,candidate.label||candidate.id)}</div>`).join('');
    body=`<div class="track-candidates">${original}${treatments}</div>${job.acceptReason?`<p role="status">${esc(job.acceptReason)}</p>`:''}
      <div class="track-split-actions">${job.canAccept===true?`<button type="button" class="button primary" data-split-accept ${state.busy?'disabled':''}>${esc(tr('Salva'))}</button>`:''}${job.canDiscard===true?`<button type="button" class="button secondary" data-split-discard ${state.busy?'disabled':''}>${esc(tr('× Scarta i risultati'))}</button>`:''}<button type="button" class="button secondary" data-split-hide>${esc(tr('Chiudi'))}</button></div>`;
  }else if(hasModels){
    const consentRequired=selectedModel.consentRequired===true||selectedModel.id==='bs-roformer-guitar';
    const termsVisible=!consentRequired||!!(safeSourceUrl(selectedModel.sourceUrl)&&safeSourceUrl(selectedModel.termsUrl));
    body=`<label>${esc(tr('Modello di separazione'))}<select id="track-split-model">${options}</select></label>
      ${consentRequired?`<label class="track-remove-original"><input type="checkbox" id="track-split-consent" ${state.consent?'checked':''} ${termsVisible?'':'disabled'}> ${esc(tr('Ho letto la fonte e le condizioni del modello.'))}</label>`:''}
      <div class="track-split-actions"><button type="button" class="button primary" data-split-start ${state.busy||!termsVisible||(consentRequired&&!state.consent)?'disabled':''}>${esc(tr('Dividi traccia'))}</button><button type="button" class="button secondary" data-split-reset>${esc(tr('Chiudi'))}</button></div>`;
  }else body=`<p role="status">${esc(tr('Nessun modello di separazione aggiuntivo è disponibile.'))}</p><button type="button" class="button secondary" data-split-reset>${esc(tr('Chiudi'))}</button>`;
  panel.innerHTML=`<div class="track-split-heading"><strong>${esc(tr('Dividi'))}: ${esc(track.label)}</strong></div>${body}${!job?sourceDetails:''}`;
}
function resetTrackSplit(){clearTimeout(trackSplit.timer);trackSplit={songId:null,trackId:null,models:null,modelId:null,consent:false,job:null,busy:false,timer:null};renderTrackSplit()}
// One playhead per song, shared by source, stems and candidates.
// Range controls never create another decoder or start playback by themselves.
const auditionPositions=new Map();
function auditionStrip(song,label){
  const max=Number(song?.duration);
  if(!song?.id||!(max>0))return '';
  const position=auditionPositions.get(song.id)||0;
  return `<span class="vfScrub"><input type="range" min="0" max="${max}" step="0.1" value="${position}" data-scrub="${esc(song.id)}" aria-label="${esc(tr('Posizione')+' · '+label)}" aria-valuetext="${duration(position)}"><span>${duration(position)}</span></span>`;
}
function rememberAudition(id,seconds){
  if(!id||!Number.isFinite(seconds))return;
  auditionPositions.set(id,seconds);
  const stamp=duration(seconds);
  document.querySelectorAll('input[data-scrub]').forEach(range=>{
    if(range.dataset.scrub!==id)return;
    range.value=seconds;
    if(range.parentElement?.classList.contains('vfMiniWave'))range.style.setProperty('--head',(100*Number(range.value)/Number(range.max))+'%');
    if(range.nextElementSibling.textContent!==stamp){
      range.nextElementSibling.textContent=stamp;
      range.setAttribute('aria-valuetext',stamp);
    }
  });
}
function bindAudition(player,id){
  player.dataset.auditionSong=id;
  player.ontimeupdate=()=>{
    if(player.readyState&&!player.paused&&player.getAttribute('src'))
      rememberAudition(id,player.currentTime);
  };
  player.onseeked=()=>{
    if(player.readyState&&player.getAttribute('src'))rememberAudition(id,player.currentTime);
  };
  player.onended=()=>rememberAudition(id,0);
}
function cueAudition(player,id,url){
  const pos=auditionPositions.get(id)||0;
  player.pause();
  bindAudition(player,id);
  player.src=url;
  player.currentTime=pos;
}
document.addEventListener('input',event=>{
  const id=event.target.dataset?.scrub;
  if(!id)return;
  const seconds=Number(event.target.value);
  rememberAudition(id,seconds);
  const desk=event.target.closest('#vfDesk');
  if(desk){
    desk.dispatchEvent(new CustomEvent('vf-seek',{detail:seconds}));
    return;
  }
  for(const player of [$('#track-preview-player'),$('#song-preview-player')]){
    if(player?.dataset.auditionSong!==id||!player.getAttribute('src'))continue;
    if(player.id==='song-preview-player'&&songTempoPanel?.id===id)songTempoPanel.setPosition(seconds);
    else player.currentTime=seconds;
  }
});

function renderTrackCleanup(){
  const panel=$('#track-cleanup-panel');if(!panel)return;
  const state=trackCleanup,song=songById(state.songId),track=song?.tracks?.find(item=>item.id===state.trackId);
  if(!track||state.songId!==selectedSongId){panel.hidden=true;return}
  panel.hidden=false;
  const active=new Set(['queued','running','deferred','ready','interrupted']);
  const duplicate=state.jobs.some(job=>job.songId===state.songId&&job.trackId===state.trackId&&active.has(job.status));
  const statuses={deferred:'Da avviare',queued:'In coda',running:'In lavorazione',ready:'Da ascoltare',cancelled:'Annullata',failed:'Non riuscita',interrupted:'Interrotta'};
  const queue=state.jobs.map(job=>{
    const owner=songById(job.songId),name=owner?.tracks?.find(item=>item.id===job.trackId)?.label||job.trackId||tr('Traccia');
    const pct=Number(job.progress),progress=Number.isFinite(pct)&&pct>=0?Math.max(0,Math.min(100,pct)):null;
    const seconds=Number(job.etaSeconds),eta=Number.isFinite(seconds)&&seconds>0?`${esc(tr('Tempo rimanente stimato'))}: ${Math.ceil(seconds/60)} ${esc(tr('min'))}`:'';
    const ready=job.status==='ready',canCancel=['queued','running','deferred'].includes(job.status),canDiscard=['ready','failed','cancelled','interrupted'].includes(job.status);
    return `<li><strong>${esc(owner?.title||tr('Brano'))} · ${esc(name)}</strong><span>${esc(tr(statuses[job.status]||'In lavorazione'))}</span>${job.message?`<p>${esc(job.message)}</p>`:''}${progress===null?'':`<progress max="100" value="${progress}">${progress}%</progress>`}${eta?`<small>${eta}</small>`:''}<div class="track-split-actions">${ready?`<button type="button" class="button secondary" data-cleanup-audition="${esc(job.id)}">${esc(tr('Ascolta risultato'))}</button>${auditionStrip(owner,name)}<button type="button" class="button primary" data-cleanup-action="accept" data-cleanup-id="${esc(job.id)}" ${state.busy?'disabled':''}>${esc(tr('Sostituisci traccia'))}</button>`:''}${job.status==='deferred'?`<button type="button" class="button secondary" data-cleanup-action="start" data-cleanup-id="${esc(job.id)}" ${state.busy?'disabled':''}>${esc(tr('Avvia'))}</button>`:''}${canCancel?`<button type="button" class="button secondary" data-cleanup-action="cancel" data-cleanup-id="${esc(job.id)}" ${state.busy?'disabled':''}>${esc(tr('Annulla'))}</button>`:''}${canDiscard?`<button type="button" class="button secondary" data-cleanup-action="discard" data-cleanup-id="${esc(job.id)}" ${state.busy?'disabled':''}>${esc(tr('Scarta'))}</button>`:''}</div></li>`;
  }).join('');
  panel.innerHTML=`<div class="track-split-heading"><strong>${esc(tr('Migliora traccia'))}: ${esc(track.label)}</strong></div><p>${esc(tr('Questa operazione può richiedere molto tempo. Il risultato è provvisorio finché non lo approvi.'))}</p>${state.available?`<p>${esc(tr('Tempo stimato: disponibile durante la lavorazione.'))}</p><label class="track-remove-original"><input type="checkbox" id="track-cleanup-deferred"> ${esc(tr('Avvia più tardi'))}</label><button type="button" class="button primary" data-cleanup-submit ${state.busy||duplicate?'disabled':''}>${esc(tr('Aggiungi alla coda'))}</button>${duplicate?`<p>${esc(tr('La traccia è già in preparazione.'))}</p>`:''}`:`<p role="status">${esc(state.busy?tr('Caricamento…'):state.reason||tr('Pulizia non disponibile in questa versione.'))}</p>`}${queue?`<h4>${esc(tr('Coda di pulizia'))}</h4><ul class="track-cleanup-queue">${queue}</ul>`:''}<div class="track-split-actions"><button type="button" class="button secondary" data-cleanup-close>${esc(tr('Chiudi'))}</button></div>`;
}
function resetTrackCleanup(){clearTimeout(trackCleanup.timer);trackCleanup={songId:null,trackId:null,available:false,reason:'',jobs:[],busy:false,timer:null};renderTrackCleanup()}
async function pollTrackCleanup(){
  const state=trackCleanup;if(!state.trackId)return;
  try{const response=await api('/api/track-cleanup');if(trackCleanup!==state)return;state.available=response.available===true;state.reason=response.reason||'';state.jobs=Array.isArray(response.jobs)?response.jobs:[];state.busy=false;renderTrackCleanup();if(state.jobs.some(job=>['queued','running'].includes(job.status)))state.timer=setTimeout(pollTrackCleanup,3000)}
  catch(error){if(trackCleanup===state){state.busy=false;state.available=false;state.reason=error.message;renderTrackCleanup()}}
}
async function pollTrackSplit(){
  const id=trackSplit.job?.id;if(!id)return;
  try{
    const job=await api(`/api/track-splits/${encodeURIComponent(id)}`);
    if(trackSplit.job?.id!==id)return;
    trackSplit.job=job;trackSplit.busy=false;renderTrackSplit();
    if(['queued','running','pending'].includes(job.status))trackSplit.timer=setTimeout(pollTrackSplit,2000);
  }catch(error){if(trackSplit.job?.id===id){trackSplit.job={...trackSplit.job,status:'failed',error:error.message};trackSplit.busy=false;renderTrackSplit()}}
}
const trackRecalculationEndpoint = '/api/track-recalculations';
function supportsRole(model,role){
  return !role||['vocals','drums','bass','other'].includes(role)||
    (model.id==='cpu6'&&['guitar','piano'].includes(role));
}
function trackRecalculationModels(role,song=songById(selectedSongId)){
  const base=(data.separationProfiles||[]).filter(model=>supportsRole(model,role)&&
    (model.id==='scnet_int8'||model.id==='cpu6')).map(m=>({...m,key:m.id}));
  const special=[];
  const sources=new Set(song?.tracks?.map(track=>track.id));
  const names=new Set();
  for(const [from,to,id] of data.capabilities?.studioFilters||[]){
    if(!id.startsWith('studio-')||!sources.has(from)||role&&role!==from)continue;
    const model=data.studioProfiles?.find(p=>p.id===id);
    if(!model)continue;
    const key=[id,from,to].join('/');
    if(names.has(key))continue;
    names.add(key);special.push({...model,from,to,key});
  }
  const rank=m=>['guitar','piano','vocals','choir','strings','drums','percussion','wind'].includes(m.to)?0:1;
  special.sort((a,b)=>rank(a)-rank(b)||tr(labels[a.to]||a.to).localeCompare(tr(labels[b.to]||b.to)));
  return [...base,...special];
}
function vfChoiceHelp(panel,models,song){
  const picker=panel.querySelector('#track-recalculation-model'),hint=panel.querySelector('.vfPlan');
  if(!picker||!hint)return;
  const m=models.find(x=>x.key===picker.value);
  const start=panel.querySelector('[data-track-recalc-start]');
  if(!m){hint.textContent='Nessun modello disponibile per queste tracce.';if(start)start.disabled=true;return}
  const name=role=>tr(labels[role]||role);
  if(start){
    start.disabled=picker.disabled||!vfModelReady(m);
    start.textContent=m.to?tr('Estrai traccia')+' · '+name(m.to):tr('Ricalcola tracce');
  }
  const download=globalThis.VFModelSetup?.offer?.(m.id);
  const prep=m.available?'':download?Math.ceil(download/1e6)+' MB · ':'';
  const fresh=m.to&&!song.tracks.some(t=>t.id===m.to);
  const plan=m.to?name(m.from)+' → '+name(m.to):'Mix → '+(m.id==='cpu6'?6:4)+' '+tr('Tracce');
  hint.textContent=prep+plan+'. '+(fresh?tr('La nuova traccia entra nel brano e nel mixer LIVE a volume zero.'):
    m.to?tr('Potrai confrontare le versioni prima di sostituirla.'):
    tr('Le nuove tracce entrano nel mixer a volume zero. Scegli tu se sostituire quelle esistenti.'));
}
function trackRecalculationVisible(state){
  return activeTrackRecalculation===state&&view==='songs'&&selectedSongId===state.songId;
}
function trackRecalculationPending(job){
  return ['queued','running','accepting','cancelling'].includes(job?.status);
}
function trackRecalculationJobPath(job){
  return /^[a-f0-9]{32}$/.test(job?.id||'')?`${trackRecalculationEndpoint}/${job.id}`:null;
}
function trackRecalculationCandidates(job){
  return Array.isArray(job?.candidates)?job.candidates.filter(candidate=>Object.hasOwn(labels,candidate?.id)):[];
}
function trackRecalculationUrl(job,candidate){
  const prefix=trackRecalculationJobPath(job),url=candidate?.url;
  return prefix&&url===`${prefix}/audio/${candidate?.id}`?url:null;
}
function trackRecalculationRoles(state){
  const job=state.job;
  const chosen=job?.status==='accepting'&&Array.isArray(job.acceptingRoles)?new Set(job.acceptingRoles):state.selected;
  return trackRecalculationCandidates(job).filter(candidate=>chosen.has(candidate.id)&&(!state.focusRole||job.status==='accepting'||candidate.id===state.focusRole)).map(candidate=>candidate.id);
}
function updateTrackRecalculationSave(state){
  const button=$('#track-recalculation-save');
  if(button)button.disabled=state.busy||!trackRecalculationRoles(state).length;
}
function vfTimeWarning(parent,seconds,elapsed=false){
 if(!(seconds>900))return;
 const note=document.createElement('span');
 note.className='vfTimeWarning';
 note.textContent=tr('Elaborazione lunga')+' · '+tr(elapsed?'Superati 15 min per traccia':'Stima oltre 15 min per traccia');
 parent.append(note);
}
function vfWorkReport(job){
  const blocks=job.blocks,done=blocks?.done||0,total=blocks?.total||0;
  const seconds=Math.floor(job.elapsedSeconds||0),age=Math.max(0,blocks?.age||0);
  const fmt=n=>{n=Math.max(0,Math.round(n));return (n>=3600?Math.floor(n/3600)+' h ':'')+
    (n>=60?Math.floor(n/60)%60+' min ':'')+(n%60)+' s'};
  const percent=Number.isFinite(job.progress)?Math.max(0,Math.min(99,job.progress)):0;
  const end=total&&done===total;
  const label=job.targetRole?tr(labels[job.targetRole]||job.targetRole):job.modelId||tr('Tracce');
  const phase=job.status==='queued'?tr('In coda'):job.status==='cancelling'?tr('Interruzione'):end?tr('Codifica e verifica audio'):
    total?tr('Separazione')+' · '+tr('blocchi completati')+' '+done+' / '+total:seconds<15?tr('Preparazione audio e modello'):tr('In attesa dei dati dal motore');
  const unit=done?blocks.elapsed/done:0;
  const slow=age>Math.max(90,3*unit);
  let eta=slow?tr('Nessun nuovo blocco da')+' '+fmt(age)+' · '+tr('stima sospesa'):end?tr('Salvataggio in corso'):
    Number.isFinite(blocks?.remainingSeconds)&&blocks.remainingSeconds>age?
    tr('Separazione residua')+' ≈ '+fmt(blocks.remainingSeconds-age):
    total&&done<2?tr('Stima dopo 2 blocchi'):tr('Tempo residuo da aggiornare');
  if(!total&&seconds>90)eta=tr('Nessun aggiornamento dal motore');
  if(!total&&globalThis.vfPackagePlatform==='mac')return '<div class="vfWork" role="status"><strong>'+esc(label+' · '+tr('Separazione'))+'</strong><small class="vfTime">'+esc(tr('Trascorso')+' '+fmt(seconds))+'</small></div>';
  const desc=label+' · '+phase+(total||percent?' · '+percent+'%':'');
  return '<div class="vfWork" role="status"><strong>'+esc(desc)+'</strong><progress max="100" value="'+percent+'" aria-label="'+esc(desc)+'"></progress>'+
    '<small class="vfTime'+(slow?' vfSlow':'')+'">'+esc(tr('Trascorso')+' '+fmt(seconds)+' · '+eta)+'</small></div>';
}
function renderTrackRecalculation(){
  const panel=$('#track-recalculation-panel'),state=activeTrackRecalculation;
  if(!panel)return;
  panel.hidden=!state||!trackRecalculationVisible(state);
  if(panel.hidden)return;
  const song=songById(state.songId),job=state.job,models=trackRecalculationModels(state.focusRole,song);
  const heading=`<div class="track-split-heading"><strong>${esc(tr('Ricalcola tracce'))}</strong><button type="button" class="button secondary" data-track-recalc-close>${esc(tr('Chiudi'))}</button></div>`;
  const error=state.error?`<p role="alert">${esc(state.error)}</p>`:'';
  let content;
  if(job?.status==='ready'){
    const candidates=trackRecalculationCandidates(job).filter(c=>!state.focusRole||c.id===state.focusRole);
    const rows=candidates.map(candidate=>{
      const current=song?.tracks?.find(track=>track.id===candidate.id);
      const label=tr(labels[candidate.id]||candidate.label||candidate.id),id=esc(candidate.id);
      return `<div class="track-recalc-row">
        <label><input type="checkbox" data-track-recalc-role="${id}" ${state.selected.has(candidate.id)?'checked':''} ${job.canAccept!==true||state.busy?'disabled':''}> <span>${esc(label)}${current?'':` <small>${esc(tr('Nuova traccia'))}</small>`}</span></label>
        <span class="track-row-actions">
          ${current?`<button type="button" class="button secondary" data-audition-track="${id}" aria-label="${esc(tr('Ascolta traccia attuale'))} · ${esc(label)}">${esc(tr('Attuale'))}</button>`:''}
          <button type="button" class="button secondary" data-track-recalc-audition="${id}" aria-label="${esc(tr('Ascolta traccia ricalcolata'))} · ${esc(label)}" ${trackRecalculationUrl(job,candidate)?'':'disabled'}>${esc(tr('Ricalcolata'))}</button>${auditionStrip(song,label)}
        </span></div>`;
    }).join('');
    content=`<fieldset class="track-recalc-candidates"><legend>${esc(tr('Scegli le tracce da salvare. Le altre restano come sono.'))}</legend>${rows}</fieldset>
      <div class="track-split-actions">${job.canAccept===true?`<button id="track-recalculation-save" type="button" class="button primary" data-track-recalc-action="accept">${esc(tr('Salva le tracce selezionate'))}</button>`:''}
      ${job.canDiscard===true?`<button type="button" class="button secondary" data-track-recalc-action="discard" ${state.busy?'disabled':''}>${esc(tr('× Scarta i risultati'))}</button>`:''}</div>`;
  }else if(job?.status==='accepting'&&job.canAccept===true){
    const roles=trackRecalculationRoles(state).map(role=>esc(tr(labels[role]))).join(', ');
    content=`<p role="status">${esc(tr('Salvataggio…'))} ${roles}</p>
      <button id="track-recalculation-save" type="button" class="button primary" data-track-recalc-action="accept">${esc(tr('Salva le tracce selezionate'))}</button>`;
  }else if(trackRecalculationPending(job)){
    content=`${vfWorkReport(job)}
      ${job.canCancel===true?`<button type="button" class="button secondary" data-track-recalc-action="cancel" ${state.busy?'disabled':''}>${esc(tr('Annulla'))}</button>`:''}
      ${state.error?`<button type="button" class="button secondary" data-track-recalc-refresh>${esc(tr('Aggiorna stato'))}</button>`:''}`;
  }else if(state.loading){
    content=`<p role="status">${esc(tr('Caricamento…'))}</p>`;
  }else{
    const status={accepted:'Salvato',cancelled:'Annullata',discarded:'Risultati scartati',failed:'Preparazione non riuscita',interrupted:'Interrotta'};
    const message=job?.error||job?.message||(status[job?.status]?tr(status[job.status]):'');
    const option=m=>{
      const title=m.to?tr(labels[m.to]||m.to)+' · '+tr('da')+' '+tr(labels[m.from]||m.from):
        m.id==='scnet_int8'?'SCNet · 4 tracce':'Demucs · 6 tracce';
      const enabled=vfModelReady(m),stateLabel=m.available?tr('pronto'):enabled?tr('scaricabile'):vfProfileIssue(m);
      return '<option value="'+esc(m.key)+'" '+(m.to?'data-vf-source="'+esc(m.from)+'" ':'')+(enabled?'':'disabled ')+(state.modelId===m.key&&enabled?'selected':'')+'>'+esc(title+' · '+stateLabel)+'</option>';
    };
    const group=(title,items)=>items.length?'<optgroup label="'+title+'">'+items.map(option).join('')+'</optgroup>':'';
    const options=group(esc(tr('Dal mix originale')),models.filter(m=>!m.to))+group(esc(tr('Specialisti sulle tracce')),models.filter(m=>m.to));
    content=(message?`<p role="status">${esc(message)}</p>`:'')+(models.length?
      `<label class="track-recalc-model">${esc(tr('Scegli cosa ottenere'))}<select id="track-recalculation-model" ${state.busy?'disabled':''}>${options}</select></label><p class="vfPlan" role="status"></p>
      <div class="track-split-actions"><button type="button" class="button primary" data-track-recalc-start ${state.busy?'disabled':''}>${esc(tr('Ricalcola tracce'))}</button></div>`:
      `<p role="status">${esc(tr('Nessun modello disponibile'))}</p>`);
  }
  const focus=state.focusRole;
  let help='';
  if(focus){
    const missing=job?.status==='ready'&&!trackRecalculationCandidates(job).some(c=>c.id===focus);
    const message=missing?'Questo risultato non contiene la traccia scelta. Apri Ricalcola tracce per esaminare il lavoro esistente.':
      job?.status==='ready'?'Ascolta entrambe le versioni. Per tenere quella nuova, spunta la traccia e salva. Le altre resteranno come sono.':
      job?.status==='accepting'||trackRecalculationPending(job)?'Elaborazione del brano in corso.':
      !models.length?'Apri Modelli e verifica il profilo richiesto e le risorse disponibili.':
      'Il modello separa di nuovo tutto il brano. Potrai ascoltare e salvare solo questa traccia. Con lo stesso modello il risultato può essere identico.';
    help='<div class="focus-info"><b>'+esc(tr(labels[focus]))+'</b><p>'+esc(message)+'</p></div>';
  }
  const added=job?.addedRoles||[];
  const note=added.length&&job?.status==='ready'?'<p class="vfAdded">'+esc(added.map(role=>labels[role]||role).join(', ')+' già nel mixer LIVE. Confronta solo le tracce esistenti.')+'</p>':'';
  panel.innerHTML=heading+help+error+note+(job?.status==='ready'&&job.error?'<p role="alert">'+esc(job.error)+'</p>':'')+content;
  if(job)vfTimeWarning(panel,job.elapsedSeconds,true);
  else vfTimeWarning(panel,Number(song?.duration)*1.55);
  if(focus){
    panel.querySelector('.track-split-heading strong').textContent=(job?.status==='ready'?'Confronta · ':'Ricalcola · ')+tr(labels[focus]);
    panel.querySelector('.focus-info b')?.remove();
    panel.querySelector('.track-recalc-candidates legend')?.remove();
    const save=panel.querySelector('#track-recalculation-save');
    if(save&&job?.status==='ready')save.textContent='Salva solo '+tr(labels[focus]);
    const start=panel.querySelector('[data-track-recalc-start]');
    if(start)start.textContent='Avvia il ricalcolo';
    const discard=panel.querySelector('[data-track-recalc-action="discard"]');
    if(discard){discard.textContent='× Scarta il ricalcolo completo';discard.title='Scarta tutti gli strumenti ricalcolati'}
    const cancel=panel.querySelector('[data-track-recalc-action="cancel"]');
    if(cancel)cancel.textContent='Annulla il ricalcolo del brano';
    if(job?.status==='ready'&&!trackRecalculationCandidates(job).some(c=>c.id===focus))panel.querySelector('fieldset')?.remove();
  }
  if(panel.querySelector?.('.vfPlan')){
    panel.querySelector('.focus-info')?.remove();
    vfChoiceHelp(panel,models,song);
  }
  updateTrackRecalculationSave(state);
}
function closeTrackRecalculation(){
  if(!activeTrackRecalculation)return;
  clearTimeout(activeTrackRecalculation.timer);
  activeTrackRecalculation=null;
  renderTrackRecalculation();
}
const vfNewTracks=new Map(),vfRunningJobs=new Map();
// Earlier signed Mac engines return previews. Only accept an entirely new
// selection explicitly started here. Existing or mixed roles stay in review.
const vfLegacyAdds=new Map();
function vfRememberExtraction(job,song){
  if(!job?.id||!song||Object.hasOwn(job,'addedRoles')||globalThis.vfPackagePlatform!=='mac')return;
  vfLegacyAdds.set(job.id,new Set(song.tracks.map(t=>t.id)));
}
async function vfFinishExtraction(job,path){
  const before=vfLegacyAdds.get(job.id);
  if(!before||job.status!=='ready'||job.canAccept!==true)return job;
  const roles=job.candidates.map(c=>c.id);
  if(!roles.length||roles.some(r=>before.has(r)))return job;
  const current=await api('/api/song?id='+encodeURIComponent(job.songId));
  if(!current?.tracks||roles.some(r=>current.tracks.some(t=>t.id===r)))return job;
  const result=await api(path+'/accept',{method:'POST',body:JSON.stringify({roles})});
  if(result.status==='accepted')return {...result,addedRoles:roles};
  return result;
}
async function vfTrackUpdate(job){
  if(!job?.addedRoles?.length||job.status==='discarded')return;
  const id=job.songId;
  if(!job.addedRoles.some(role=>!data.library?.find(s=>s.id===id)?.tracks?.some(t=>t.id===role)))return;
  if(view==='live'||vfGate)return;
  const fresh=await api('/api/state',{cache:'no-store'});
  const song=fresh.library?.find(s=>s.id===id);
  if(!song)return;
  const roles=job.addedRoles.filter(role=>song.tracks.some(t=>t.id===role));
  if(!roles.length)return;
  const index=data.library.findIndex(s=>s.id===id);
  if(index<0)return;
  data.library[index]=song;setlistFacts.delete(id);
  vfNewTracks.set(id,new Set([...(vfNewTracks.get(id)||[]),...roles]));
  if(job.status==='accepted'&&activeTrackRecalculation?.job?.id===job.id){
    closeTrackRecalculation();trackRecalculationDrafts.delete(id);
  }
  if(view==='songs'&&selectedSongId===id){
    const ed=$('#chordpro-editor'),editing=document.activeElement===ed&&!!ed;
    const selection=editing?[ed.selectionStart,ed.selectionEnd,ed.scrollTop]:null;
    renderSongs();
    if(editing){
      const next=$('#chordpro-editor');next.focus({preventScroll:true});next.setSelectionRange(selection[0],selection[1]);next.scrollTop=selection[2];
    }else if(!$('#vfDesk'))$('.vfNewTrack')?.scrollIntoView({block:'nearest'});
  }else if(view==='scalette')render();
  showToast(roles.map(r=>labels[r]||r).join(', ')+' · Nel mixer LIVE a volume zero');
}
function vfWatchJob(job){
  const path=trackRecalculationJobPath(job);
  if(!path||vfRunningJobs.has(job.id)||!['queued','running','cancelling'].includes(job.status))return;
  let failures=0;
  const check=async()=>{
    try{
      let latest=await api(path);
      vfDeskBadge(job.songId,latest);
      const badge=document.querySelector('[data-vf-work-song="'+job.songId+'"]');
      if(badge){
        badge.hidden=!trackRecalculationPending(latest)||!!activeTrackRecalculation;
        badge.innerHTML=badge.hidden?'':vfWorkReport(latest);
      }
      if(['queued','running','cancelling'].includes(latest.status)||view==='live'||vfGate){
        vfRunningJobs.set(job.id,setTimeout(check,2200));return;
      }
      latest=await vfFinishExtraction(latest,path);
      const st=trackRecalculationDrafts.get(job.songId);
      if(st?.job?.id===latest.id)updateTrackRecalculationJob(st,latest);
      await vfTrackUpdate(latest);
      if(st&&trackRecalculationVisible(st))renderTrackRecalculation();
      if(latest.status==='failed')showToast(latest.error||'Estrazione non riuscita.');
    }catch(error){
      if(++failures<4){vfRunningJobs.set(job.id,setTimeout(check,3200));return}
      showToast(error.message);
    }
    vfRunningJobs.delete(job.id);vfLegacyAdds.delete(job.id);
  };
  vfRunningJobs.set(job.id,setTimeout(check,1600));
}
function updateTrackRecalculationJob(state,job){
  if(state.job?.id!==job?.id)state.selected.clear();
  state.job=job;
  if(job&&trackRecalculationPending(job))vfWatchJob(job);
  if(job?.targetRole&&['ready','running','queued','accepting'].includes(job.status)){
    state.focusRole=job.targetRole;
    if(job.status==='ready'&&job.canAccept===true&&job.candidates?.length===1)state.selected.add(job.targetRole);
  }
  clearTimeout(state.timer);
  if(trackRecalculationVisible(state)&&trackRecalculationPending(job)&&!(job.status==='accepting'&&job.canAccept===true)){
    state.timer=setTimeout(()=>pollTrackRecalculation(state),2000);
  }
}
async function pollTrackRecalculation(state){
  if(!trackRecalculationVisible(state)||state.busy)return;
  clearTimeout(state.timer);
  const c=++state.request,path=trackRecalculationJobPath(state.job);
  state.error='';
  try{
    const result=await api(path||`${trackRecalculationEndpoint}?songId=${encodeURIComponent(state.songId)}`);
    if(c!==state.request)return;
    const response=path?result:result.job;
    updateTrackRecalculationJob(state,response);
    if(response?.addedRoles?.length&&!vfRunningJobs.has(response.id))await vfTrackUpdate(response);
  }catch(error){if(c===state.request)state.error=error.message}
  finally{
    if(c===state.request){
      state.loading=false;
      if(trackRecalculationVisible(state))renderTrackRecalculation();
    }
  }
}
async function openTrackRecalculation(songId,focusRole=null){
  const song=songById(songId);
  if(data.capabilities?.trackRecalculate!==true||!song||song.available===false)return;
  closeTrackRecalculation();
  let state=trackRecalculationDrafts.get(songId);
  if(!state){
    state={songId,selected:new Set(),modelId:null,job:null,error:'',busy:false,loading:true,request:0,timer:null};
    trackRecalculationDrafts.set(songId,state);
  }
  if(state.busy){activeTrackRecalculation=state;renderTrackRecalculation();return}
  if(state.focusRole!==focusRole){state.selected.clear();state.modelId=null}
  state.focusRole=focusRole;
  activeTrackRecalculation=state;
  renderTrackRecalculation();
  await pollTrackRecalculation(state);
  if(trackRecalculationVisible(state))$('#track-recalculation-panel')?.scrollIntoView({block:'nearest'});
}
async function changeTrackRecalculation(action){
  const state=activeTrackRecalculation;
  if(!state||!trackRecalculationVisible(state)||state.busy||data.capabilities?.trackRecalculate!==true)return;
  const job=state.job,path=trackRecalculationJobPath(job);
  const roles=trackRecalculationRoles(state);
  let url=path&&`${path}/${action}`,payload={};
  if(action==='start'){
    const key=$('#track-recalculation-model')?.value;
    const model=trackRecalculationModels(state.focusRole,songById(state.songId)).find(m=>m.key===key);
    if(trackRecalculationPending(job)||job?.status==='ready'||!model||!vfModelReady(model))return;
    url=trackRecalculationEndpoint;
    state.modelId=key;
    payload={songId:state.songId,modelId:model.id,autoAdd:true};
    if(model.to)Object.assign(payload,{sourceRole:model.from,targetRole:model.to});
  }else if(action==='accept'){
    if(!['ready','accepting'].includes(job?.status)||job.canAccept!==true||!roles.length)return;
    payload={roles};
  }else if(action==='discard'){
    if(job?.status!=='ready'||job.canDiscard!==true)return;
  }else if(action==='cancel'){
    if(!trackRecalculationPending(job)||job.canCancel!==true)return;
  }else return;
  if(!url)return;
  if(action==='accept'||action==='discard'||action==='cancel'){
    const player=$('#track-preview-player');
    player.pause();player.removeAttribute('src');player.load();
    $('#track-preview-bar').hidden=true;
  }
  ++state.request;
  state.busy=true;
  state.error='';
  clearTimeout(state.timer);
  renderTrackRecalculation();
  try{
    if(action==='start'){
      await vfRequireModel(payload.modelId);
      if(!trackRecalculationVisible(state))return;
    }
    const response=await api(url,{method:'POST',body:JSON.stringify(payload)});
    if(action==='start')vfRememberExtraction(response,songById(state.songId));
    updateTrackRecalculationJob(state,response);
    if(state.job?.status==='accepted'){if(payload.roles?.includes('vocals'))lyricRequests.delete(state.songId);await refresh();showToast('Tracce salvate · Apri Studio Mode per ascoltarle')}else if(state.job?.status==='cancelled')showToast('Ricalcolo interrotto');
  }catch(error){
    state.error=error.message;
    if(action==='accept'){
      const recovered=await api(path).catch(()=>null);
      if(recovered){
        updateTrackRecalculationJob(state,recovered);
        if(recovered.status==='accepted'){
          state.error='';
          await refresh().catch(error=>{state.error=error.message});
        }
      }
    }
  }finally{
    state.busy=false;
    if(trackRecalculationVisible(state))renderTrackRecalculation();
  }
}
let songTempoPanel=null;

function mapTempoPosition(time,input,output){
  if(time<=input[0])return output[0];
  const last=input.length-1;
  if(time>=input[last])return output[last];
  let low=0,high=last;
  while(low+1<high){
    const mid=(low+high)>>>1;
    if(time<input[mid])high=mid;else low=mid;
  }
  return output[low]+(time-input[low])*(output[high]-output[low])/(input[high]-input[low]);
}
function unloadSongTempo(){
  songTempoPanel?.abort.abort();
  songTempoPanel=null;
}
function listAudioFacts(entries){
  let ready=0,totalSeconds=0,measured=0;
  for(const song of entries){
    if(song&&song.available!==false)ready++;
    if(Number.isFinite(song?.duration)&&song.duration>0){totalSeconds+=song.duration;measured++}
  }
  return {count:entries.length,ready,measured,totalSeconds};
}


let songLibraryOrder='artist';
function renderSongs(){
  renderReviewChoices();
  if(!data.setlists.some(item=>item.id===acquireSetlistId))acquireSetlistId=data.setlists.some(item=>item.id===selectedId)?selectedId:data.setlists[0]?.id||null;
  if(!acquireSetlistId)acquireAddToSetlist=false;
  $('#acquire-add-setlist').checked=acquireAddToSetlist;
  $('#acquire-setlist-options').hidden=!acquireAddToSetlist;
  $('#acquire-setlist-picker').innerHTML=data.setlists.map(item=>`<option value="${esc(item.id)}" ${item.id===acquireSetlistId?'selected':''}>${esc(item.title)}</option>`).join('');
  $('#acquire-setlist-picker').disabled=!data.setlists.length;
  $('#songs-count').textContent=`${data.library.filter(song=>song.available!==false).length} ${tr('brani in Libreria')}`;
  $('#songs-acquire-input').value=acquireDraft;
  $('#songs-acquire-start').firstChild.nodeValue=tr(importedMissingIds.length?'Scarica i brani mancanti':'Trova e prepara i brani')+' ';
  const jobs=visibleJobs().slice().reverse();
  const recent=[...jobs.filter(job=>job.status==='running').reverse(),
    ...jobs.filter(job=>job.status!=='running').slice(0,5)];
  $('#vf-game').hidden=!data.jobs.some(job=>job.status==='running');
  if($('#vf-game').hidden && $('#vf-game').open)$('#vf-game').open=false;
  $('#songs-job-list').innerHTML=recent.map(job=>{
    const results=(job.resultSongIds||[]).map(id=>data.library.find(song=>song.id===id)).filter(Boolean);
    const names=(results.length?results:(job.pendingIds||[]).map(id=>data.pendingSongs?.[id]).filter(Boolean)).map(song=>[song.artist,song.title].filter(Boolean).join(' — '));
    const label=names.length?names.join(' · '):(job.title||job.text||tr('Brano')).replace(/\s*\|\s*https?:\/\/[^\s]+/g,'');
    const status=job.status==='needs_review'?'Da scegliere':job.status==='cancelled'?'Interrotto':job.status==='failed'&&(!job.message||job.message==='Preparazione non riuscita')?'Causa non comunicata dal motore. Riprova oppure importa una copia locale.':job.message||job.status;
    const active=job.status==='running'&&!job.queued;
    const hint=Math.floor(Date.now()/7000)%2?tr('Il lavoro prosegue anche se cambi schermata.'):tr('In corso');
    const phase=(Date.now()%9000)/1000, progress=job.progress;
    const measured=progress&&progress.total>0&&progress.done<progress.total;
    const retry=['cancelled','failed','interrupted'].includes(job.status)&&
      (job.kind==='youtube_direct'||job.pendingIds?.length);
    const elapsed=Math.max(0,Date.now()-Date.parse(job.startedAt||job.createdAt))||0;
    const detail=duration(elapsed/1000)+' · '+(measured&&progress.remainingSeconds>0
      ?'≈ '+Math.ceil(progress.remainingSeconds/60)+' min':hint);
    const line=measured?`<span class="measured" style="transform:scaleX(${progress.done/progress.total})"></span>`:`<span style="animation-delay:-${phase}s"></span>`;
    const dismiss=dismissibleJob(job)?`<button type="button" class="song-job-dismiss" data-dismiss-job="${esc(job.id)}" title="${esc(tr('Chiudi'))}" aria-label="${esc(tr('Chiudi'))} · ${esc(label)}">×</button>`:'';
    const action=job.status==='running'?`<button type="button" class="song-job-stop" data-stop-job="${esc(job.id)}" ${cancellingJobs.has(job.id)?'disabled':''}>${esc(tr('Stop'))}</button>`:retry?`<button type="button" class="song-job-retry" data-retry-job="${esc(job.id)}">${esc(tr('Riprova il brano.'))}</button>`:'';
    return `<div class="song-job ${esc(job.status)}${job.queued?' queued':''}"><span class="song-job-mark" aria-hidden="true">${active?'●':job.queued?'◷':job.status==='complete'?'✓':job.status==='failed'?'!':'●'}</span><div role="status"><strong title="${esc(label)}">${esc(label)}</strong><small>${esc(active?workPhase(job):tr(status))}</small>${active?`<div class="job-motion" aria-hidden="true">${line}</div><small class="job-hint">${esc(detail)}</small>`:''}</div>${action||dismiss?`<div class="song-job-actions">${action}${dismiss}</div>`:''}</div>`;
  }).join('');
  const textOrder=(a,b,key)=>(a[key]||'').localeCompare(b[key]||'',document.documentElement.lang,{sensitivity:'base'});
  const sorted=[...data.library].sort((a,b)=>songLibraryOrder==='duration'
    ?(b.duration||0)-(a.duration||0)||textOrder(a,b,'title')
    :textOrder(a,b,songLibraryOrder)||textOrder(a,b,songLibraryOrder==='artist'?'title':'artist'));
  document.querySelector('.songs-workspace').hidden=!sorted.length;
  document.querySelector('.songs-library-heading').hidden=!sorted.length;
  if(!selectedSongId||!sorted.some(song=>song.id===selectedSongId))selectedSongId=sorted[0]?.id||null;
  $('#songs-search').value=songsFilter;
  const visible=sorted.filter(song=>`${song.title} ${song.artist}`.toLocaleLowerCase().includes(songsFilter.toLocaleLowerCase()));
  if(visible.length===1 && songsFilter.trim() && document.activeElement===$('#songs-search')){
    selectedSongId=visible[0].id;
    pickedForLive=selectedSongId;
  }
  const libraryFacts=listAudioFacts(visible);
  const titleOrder=$('#song-library-order');
  if(titleOrder){
    titleOrder.value=songLibraryOrder;
    $('#song-list-properties').textContent=(libraryFacts.count===sorted.length?String(sorted.length):libraryFacts.count+' / '+sorted.length)+' '+tr(libraryFacts.count===1?'brano':'brani')+' · '+duration(libraryFacts.totalSeconds);
  }
  $('#songs-list').innerHTML=visible.map(song=>`<button type="button" class="songs-row ${song.id===selectedSongId?'selected':''}" data-select-song="${song.id}"><span><strong>${esc(song.artist||tr('artista da indicare'))}</strong><small>${esc(song.title)}</small></span><b>${duration(song.duration)}</b></button>`).join('')||`<p class="empty-list">${esc(tr('Nessun brano trovato.'))}</p>`;
  for(const row of $('#songs-list').querySelectorAll('[data-select-song]')){
    const item=visible.find(song=>song.id===row.dataset.selectSong);
    if(item?.available===false){row.classList.add('missing-audio');row.querySelector('b').textContent=tr('File audio mancante')}
  }
  const song=sorted.find(item=>item.id===selectedSongId);
  // Search and local deep links can change the song without clicking a row.
  const earlier=$('#song-detail')?.dataset.songId;
  if(earlier&&earlier!==song?.id){
    closeTrackRecalculation();
    const previous=$('#track-preview-player');
    if(previous?.getAttribute('src')){
      if(previous.readyState&&!previous.ended)rememberAudition(earlier,previous.currentTime);
      vfRelease('track-preview-player');
    }
  }
  const selectedRow=$('#songs-list .songs-row.selected');
  if(selectedRow){
    selectedRow.setAttribute('aria-current','true');
    const list=$('#songs-list'), row=selectedRow.getBoundingClientRect(),area=list.getBoundingClientRect();
    if(list.clientHeight && (row.top<area.top||row.bottom>area.bottom))list.scrollTop+=row.top-area.top-(area.height-row.height)/2;
  }
  const detail=$('#song-detail');
  if(songTempoPanel?.id!==song?.id||song?.available===false)unloadSongTempo();
  const savedTempo=songTempoPanel?.element;
  if(savedTempo)savedTempo.remove();
  const legendOpen=detail.dataset.songId===song?.id&&detail.querySelector('.chord-legend')?.open===true;

  const tracksOpen=detail.dataset.songId===song?.id&&detail.querySelector('.track-inspector')?.open===true;
  $('#song-detail').innerHTML=song?`<div class="song-detail-top"><div><div class="eyebrow">Brano nella Libreria</div><h2>${esc(song.title)}</h2><p>${esc(song.artist)}</p></div><span class="ready-badge">${duration(song.duration)}</span></div><div class="song-facts"><span>${song.textStatus==='missing'?'Testo da aggiungere':'Testo disponibile'}</span><span>${song.tracks.length} tracce audio</span><span>${song.audioReview==='pending'?'Audio da ascoltare':'Audio verificato'}</span></div><audio id="song-preview-player" class="song-preview-player" controls preload="metadata" src="/media/${encodeURIComponent(song.id)}/${song.tracks.some(track=>track.id==='original')?'original':'audio'}" aria-label="Ascolta ${esc(song.title)}"></audio><div class="song-tracks-title"><h3>Tracce</h3><span>Pronte per il mix</span></div><div class="song-tracks">${song.tracks.map((track,index)=>`<div class="song-track"><span>${String(index+1).padStart(2,'0')}</span><strong>${esc(track.label)}</strong><small>StemBatch</small></div>`).join('')}</div><div class="song-document"><div class="song-document-title"><div><h3>Testo e accordi</h3></div><span id="doc-save-state">${docDrafts[song.id]===undefined?'Caricamento…':'Salvato'}</span></div><div class="song-document-grid"><label>Modifica<textarea id="chordpro-editor" rows="12" spellcheck="false" placeholder="Scrivi il testo del brano">${esc(docDrafts[song.id]||'')}</textarea></label><div><span class="preview-label">Come apparirà</span><div id="chordpro-preview" class="chordpro-preview"></div></div></div><button type="button" class="button secondary" id="save-chordpro">Salva testo</button></div><button type="button" class="button primary song-to-setlist" id="song-to-setlist">Aggiungi alla scaletta <span aria-hidden="true">↗</span></button>`:'<div class="empty-list">Nessun brano nella Libreria.</div>';
  detail.dataset.songId=song?.id||'';
  if(song){
    detail.querySelectorAll('.song-track>span').forEach(number=>number.remove());
    const trashButton=document.createElement('button');
    trashButton.type='button';trashButton.id='song-trash-delete';trashButton.className='button secondary song-trash-delete';
    trashButton.textContent=tr('Sposta nel cestino');detail.querySelector('.song-detail-top').append(trashButton);
    if(song.available===false){
      detail.querySelector('.ready-badge').textContent=tr('File audio mancante');
      detail.querySelector('#song-preview-player').removeAttribute('src');
      detail.querySelector('#song-preview-player').hidden=true;
      detail.querySelector('#song-to-setlist').disabled=true;
    }
    setUiText(detail,'.song-detail-top .eyebrow','Brano nella Libreria');
    const facts=detail.querySelectorAll('.song-facts span');
    facts[0].textContent=tr(song.textStatus==='missing'?'Testo da aggiungere':'Testo disponibile');
    facts[1].textContent=`${song.tracks.length} ${tr('tracce audio')}`;
    facts[2].textContent=tr(song.audioReview==='pending'?'Audio da ascoltare':'Audio verificato');
    bindAudition(detail.querySelector('#song-preview-player'),song.id);
    detail.querySelector('#song-preview-player').setAttribute('aria-label',`${tr('Ascolta')} ${song.title}`);
    for(const [selector,key] of [['.song-tracks-title h3','Tracce'],['.song-tracks-title span','Pronte per il mix'],['.song-document-title h3','Testo e accordi'],['#doc-save-state',docDrafts[song.id]===undefined?'Caricamento…':'Salvato'],['.song-document-grid label','Modifica'],['.preview-label','Come apparirà'],['#save-chordpro','Salva testo'],['#song-to-setlist','Aggiungi alla scaletta']])setUiText(detail,selector,key);
    detail.querySelector('.song-facts').innerHTML=`<span>${esc(tr('Tonalità'))}: —</span><span>${esc(tr('Velocità'))}: —</span>`;
    detail.querySelector('.song-tracks-title').remove();
    detail.querySelector('.song-tracks').remove();
    const portable=data.experimental===true,unavailable=song.available===false?'disabled':'';
    const recalculate=data.capabilities?.trackRecalculate===true&&song.available!==false;
    const trackRows=song.tracks.map(track=>{
      const id=esc(track.id);
      const deleteLocked=trackSplit.songId===song.id&&trackSplit.trackId===track.id&&
        ['queued','pending','running','ready'].includes(trackSplit.job?.status);
      const canDelete=!portable||(data.capabilities?.trackDelete===true&&song.available!==false&&
        song.tracks.length>1&&track.format?.toLowerCase()==='mp3'&&!['original','audio'].includes(track.id));
      const fresh=vfNewTracks.get(song.id)?.has(track.id);
      return `<div data-vf-row="${id}" class="${fresh?'vfNewTrack':''}"><strong>${esc(labels[track.id]||track.label)}${fresh?'<small>Nuova · LIVE</small>':''}</strong><span class="track-row-actions">
        <button type="button" class="button secondary" data-audition-track="${id}" ${unavailable}>${esc(tr('Ascolta'))}</button>${auditionStrip(song,track.label)}
        ${recalculate&&!['choir','strings'].includes(track.id)&&Object.hasOwn(labels,track.id)?`<button type="button" class="button secondary" data-rework="${id}" aria-label="Ricalcola ${esc(track.label)}">Ricalcola</button>`:''}
        ${!portable||track.id==='other'&&!data.capabilities?.studioFilters?.length?`<button type="button" class="button secondary" data-split-track="${id}" ${unavailable}>${esc(tr('Dividi'))}</button>`:''}
        ${!portable?`<button type="button" class="button secondary" data-cleanup-track="${id}" ${unavailable}>${esc(tr('Migliora'))}</button>`:''}
        ${canDelete?`<button type="button" class="button secondary track-remove" data-delete-track="${id}" title="${esc(tr('Elimina definitivamente'))}" aria-label="${esc(tr('Elimina definitivamente'))} · ${esc(track.label)}" ${deleteLocked?'disabled':''}>×</button>`:''}</span></div>`;
    }).join('');
    detail.querySelector('.song-detail-top').insertAdjacentHTML('afterend',`<details class="track-inspector" ${tracksOpen?'open':''}>
      <summary>${esc(tr('Tracce'))} · ${song.tracks.length}</summary>
      ${recalculate?`<div class="track-recalc-toolbar"><button type="button" class="button secondary" data-track-recalc-open>${esc(tr('Ricalcola tracce'))}</button></div><div id="track-recalculation-panel" class="track-split-panel" hidden></div>`:''}
      <div class="track-inspector-list">${trackRows}</div>
      <div id="track-split-panel" class="track-split-panel" hidden></div><div id="track-cleanup-panel" class="track-split-panel" hidden></div></details>`);
    const provenance=provenanceWarning(song);
    if(provenance)detail.querySelector('.song-detail-top').insertAdjacentHTML('afterend',`<p class="audio-prep-status" role="status">${esc(provenance)}</p>`);
    renderTrackSplit();
    renderTrackCleanup();
    renderTrackRecalculation();
    const add=detail.querySelector('#song-to-setlist');
    add.textContent=tr('Aggiungi alla scaletta');detail.querySelector('.song-detail-top').append(add);
    // The catalog status can be stale: show the hint only after reading the document.
    const lookupTitle=song.title.replace(/\s*[\[(](?:testo(?: lyrics)?|lyrics(?: testo)?|official (?:lyric |music )?video|video ufficiale)[\])]\s*$/i,'');
    const google='https://www.google.com/search?q='+encodeURIComponent([song.artist,lookupTitle,'testo'].filter(Boolean).join(' '));
    detail.querySelector('.song-document-title h3').insertAdjacentHTML('afterend',`<div class="lyrics-missing" hidden><p>${esc(tr('Testo da aggiungere'))}</p>
      ${data.capabilities?.lyricsLookup===true?'<button type="button" class="button secondary" id="lyrics-auto-retry">Trova testo online</button>':''}
      ${canAlignLyrics(song.id)?'<select aria-label="Lingua del canto" id="vfListenLang"><option value="it">Italiano</option><option value="en">English</option></select> <button class="button secondary" type="button" id="vfListen">Trascrivi il canto nel testo</button>':''}
      <a class="vfWeb" target="_blank" rel="noopener noreferrer" href="${esc(google)}">${esc(tr('Cerca su Google'))} ↗</a>
      <p class="lyrics-auto-status" role="status"></p></div>`);
    const chordExamples = [
      ['chord-major','C','Accordo maggiore','Do · Mi · Sol'],
      ['chord-minor','Am','Accordo minore','La · Do · Mi'],
      ['chord-seventh','G7','Accordo di settima','Sol · Si · Re · Fa'],
      ['chord-seventh','Cmaj7','Accordo di settima','Do · Mi · Sol · Si'],
      ['chord-seventh','Am7','Accordo di settima','La · Do · Mi · Sol'],
    ];
    const examples = chordExamples.map(([style, symbol, quality, notes]) =>
      `<span class="${style}"><b>[${symbol}]</b> ${esc(tr(quality))} · ${esc(tr(notes))}</span>`).join('');
    detail.querySelector('.song-document-title').insertAdjacentHTML('afterend',`<details class="chord-legend"><summary>${esc(tr('Legenda accordi'))}</summary><div class="chord-legend-card"><p>${esc(tr('Posiziona l’accordo tra parentesi prima della parola'))}</p><div class="chord-legend-examples">${examples}</div></div></details><div class="chord-tools"><button type="button" class="button secondary" id="analyze-chords">${esc(tr('Ricalcola accordi'))}</button>
      <button type="button" class="button secondary" id="vf-undo-chords" hidden>Annulla inserimento</button>
      <div id="vf-bar-options" hidden><label>Movimenti <select id="vf-meter"><option>2</option><option>3</option><option selected>4</option><option>5</option><option>6</option><option>7</option></select></label>
      <label>Primo movimento <input id="vf-phase" type="number" min="1" max="4" value="1"></label>
      <label>BPM <input id="vf-bpm" type="number" min="30" max="300" value="120"></label></div>
      <span id="chord-suggestions" role="status"></span></div>`);
    if(canAlignLyrics(song.id)){
      detail.querySelector('#save-chordpro').insertAdjacentHTML('afterend',
        ` ${lyricsProfileMenu()} <span id="lyrics-sync-status" role="status"></span> <span id="lyrics-model-offer" hidden><button type="button" class="button secondary" id="lyrics-sync-model"></button> <a id="lyrics-model-source" target="_blank" rel="noopener noreferrer">${esc(tr('Fonte del modello'))}</a> · <a id="lyrics-model-terms" target="_blank" rel="noopener noreferrer">${esc(tr('Condizioni dell’autore'))}</a></span>`);
      paintLyricsAlign(song.id);
      if(view==='songs')scheduleLyricsAlign(song.id);
    }
    const player=detail.querySelector('#song-preview-player'),tracks=detail.querySelector('.track-inspector'),doc=detail.querySelector('.song-document');
    vfSuggestions(song.id,doc);
    const strip=document.createElement('div');strip.className='song-switch';
    strip.innerHTML='<button type="button"></button><button type="button"></button>';
    const [sound,words]=strip.children;
    sound.textContent=tr('Tracce')+' ('+song.tracks.length+')';words.textContent=tr('Testo e accordi');
    tracks.before(player,strip);mountStudio(song,tracks,strip);
    tracks.open=true;
    const bar=strip.parentElement;
    bar.before(doc);
    bar.classList.add('vfTrackHead');
    const heading=document.createElement('strong');heading.textContent=tr('Tracce')+' · '+song.tracks.length;
    bar.prepend(heading);strip.hidden=true;
    const direct=document.createElement('button');
    direct.type='button';direct.className='vfQuick';direct.textContent='+ '+tr('Estrai traccia');
    direct.hidden=!recalculate;
    if(!trackRecalculationModels(null,song).some(m=>m.to))direct.textContent=tr('Separa tracce');
    direct.onclick=async()=>{
      tracks.open=true;
      await openTrackRecalculation(song.id);
      if(selectedSongId!==song.id)return;
      const picker=$('#track-recalculation-model');
      const first=picker?.querySelector('option[data-vf-source]:not(:disabled)');
      if(first){picker.value=first.value;picker.dispatchEvent(new Event('change',{bubbles:true}));picker.focus()}
    };
    strip.after(direct);
    const comparison=tracks.querySelector('#track-recalculation-panel');
    if(comparison){
      strip.parentElement.after(comparison);
      const badge=document.createElement('div');badge.dataset.vfWorkSong=song.id;badge.hidden=true;
      comparison.after(badge);
    }
    detail.append(trashButton);
    const missing=doc.querySelector('.lyrics-missing');
    const grid=doc.querySelector('.song-document-grid'),ideas=doc.querySelector('.vfIdeas');
    doc.querySelector('.song-document-title').after(missing,ideas.querySelector('.vfProposals'),grid);
    doc.append(ideas);
    const extra=document.createElement('details');
    const textHelp=document.createElement('button');
    textHelp.type='button';textHelp.className='vfStudioHelp';textHelp.textContent='? '+tr('Guida');
    textHelp.onclick=()=>vfExplainStudio(true);
    extra.className='vfTextOptions';extra.innerHTML='<summary>'+esc(tr('Opzioni testo'))+'</summary>';
    doc.append(extra);
    const legend=doc.querySelector('.chord-legend'),tools=doc.querySelector('.chord-tools');
    const title=doc.querySelector('.song-document-title');
    extra.append(legend,ideas);
    const setup=doc.querySelector('#lyrics-sync-profile');
    if(setup)extra.prepend(setup);
    title.append(textHelp,extra);
    const step=document.createElement('section');step.id='vfSongStep';
    step.innerHTML='<button type="button" class="button primary">Sincronizza voce e accordi</button><span role="status"></span>';
    title.after(step);
    step.querySelector('button').onclick=async()=>{
      const id=song.id;
      if(id!==selectedSongId||vfGate||view!=='songs')return;
      if(!hasLyricsContent(docDrafts[id])){
        const offer=vfIdeas.get(id)?.words;
        if(offer?.text)doc.querySelector('.vfAcceptWords')?.click();
        else await ideas.vfLookup();
        return;
      }
      clearTimeout(docSaveTimers[id]);lyricRequests.delete(id);lyricsAlignState.delete(id);
      try{await saveChordpro(id)}catch(e){showToast(e.message)}
    };
    vfSongStep(song.id);
    ideas.open=true;
    extra.addEventListener('toggle',()=>{if(extra.open)ideas.open=true});
    const analyzer=tools.querySelector('#analyze-chords');
    if(analyzer)extra.prepend(analyzer);
    const result=tools.querySelector('#chord-suggestions');
    if(result)result.classList.add('vfChartInfo');
    const search=missing.querySelector('#lyrics-auto-retry');
    if(search)search.textContent=tr('Trova testo');
    if(!canAlignLyrics(song.id)){
      const sync=doc.querySelector('#lyrics-sync-profile');if(sync)sync.hidden=true;
    }
    const listen=missing.querySelector('#vfListen');
    if(listen)listen.textContent=tr('Trascrivi voce');
    doc.querySelector('.song-document-title').prepend(Object.assign(document.createElement('strong'),{textContent:tr('Testo e accordi')}));
    const save=detail.querySelector('#save-chordpro');
    extra.append(save);
    attachSongWorkspace(song,detail,player,tracks,doc,strip);
    if(docDrafts[song.id]!==undefined&&chordDocs[song.id])queueMicrotask(()=>doc.querySelector('.vfIdeas')?.vfRun());
    if(detail.dataset.prevSong!==song.id){detail.scrollTop=0;detail.dataset.prevSong=song.id}
    detail.querySelector('.chord-legend').open=legendOpen;

    detail.querySelector('#chordpro-editor').placeholder=tr('Scrivi il testo del brano');
  }else setUiText(detail,'.empty-list','Nessun brano nella Libreria.');
  if(song){if(docDrafts[song.id]===undefined)loadSongDocument(song.id).catch(error=>showToast(error.message));else {updateMissingLyricsHint(docDrafts[song.id]);renderChordPreview()}if(!chordDocs[song.id])loadChordSuggestions(song.id).catch(error=>showToast(error.message));else renderChordSuggestions()}
  const trash=Array.isArray(data.trashSongs)?data.trashSongs:[];
  document.querySelector('.songs-trash').hidden=false;
  $('#songs-trash-count').textContent=String(trash.length);
  $('#songs-trash-list').innerHTML=trash.map(item=>`<div class="trash-row"><div><strong>${esc(item.title)}</strong><small>${esc(item.artist)}${item.available===false?' · '+esc(tr('File audio mancante')):''}</small></div><div class="trash-row-actions"><button type="button" data-trash-restore="${esc(item.id)}">${esc(tr('Recupera'))}</button><button type="button" class="trash-purge" data-trash-purge="${esc(item.id)}" aria-label="${esc(tr('Elimina definitivamente'))}: ${esc(item.artist)} — ${esc(item.title)}">${esc(tr('Elimina definitivamente'))}</button></div></div>`).join('')||`<p class="empty-list">${esc(tr('Il cestino è vuoto.'))}</p>`;
  $('#songs-trash-empty').disabled=!trash.length;
}
function reviewForPending(id){
  const latest=data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(id));
  return latest?.status==='needs_review'?(latest.review||[]).find(item=>item.pendingId===id):null;
}
function youtubeId(raw){
  try{
    const url=new URL(raw);
    if(url.protocol!=='https:')return null;
    const host=url.hostname.toLowerCase();
    const id=host==='youtu.be'?url.pathname.slice(1):['youtube.com','www.youtube.com','m.youtube.com','music.youtube.com'].includes(host)?(url.pathname==='/watch'?url.searchParams.get('v'):url.pathname.startsWith('/shorts/')||url.pathname.startsWith('/live/')?url.pathname.split('/')[2]:null):null;
    return /^[A-Za-z0-9_-]{11}$/.test(id||'')?id:null;
  }catch{return null}
}
function renderReviewChoices(){
  const pending=data.pendingSongs||{};
  const cards=Object.values(pending).map(song=>{
    const review=reviewForPending(song.id);
    if(!review)return '';
    if(review.type==='error')return `<section class="source-choice"><div class="eyebrow">${esc(song.title)}</div><h3>${esc(tr('Preparazione non riuscita'))}</h3><p>${esc(review.reason||tr('Riprova il brano.'))}</p></section>`;
    const candidates=(review.candidates||[]).slice(0,5).map((candidate,index)=>{
      const url=candidate.youtube_url||candidate.url||'';
      const videoId=youtubeId(url);
      const safeUrl=videoId?`https://www.youtube.com/watch?v=${videoId}`:null;
      const preview=videoId?`<button type="button" class="source-thumb" data-preview-source="${videoId}" aria-label="${esc(tr('Anteprima video'))}: ${esc(candidate.video_title||candidate.title||song.title)}"><img src="https://i.ytimg.com/vi/${videoId}/mqdefault.jpg" alt="" loading="lazy"><span aria-hidden="true">▶</span></button>`:'<span class="source-thumb source-thumb-empty" aria-hidden="true">♪</span>';
      return `<div class="source-option">${preview}<div class="source-info"><strong>${esc(candidate.video_title||candidate.title||song.title)}</strong><small>${esc([song.artist||candidate.artist,song.title].filter(Boolean).join(' — '))}</small><details class="source-correction"><summary>${esc(tr('Modifica'))}</summary><label class="source-artist">${esc(tr('Artista'))}<input class="candidate-artist" type="text" maxlength="100" value="${esc(song.artist||candidate.artist||'')}" aria-label="${esc(tr('Artista'))}"></label><label class="source-artist">${esc(tr('Titolo'))}<input class="candidate-title" type="text" maxlength="150" value="${esc(song.title||candidate.title||'')}" aria-label="${esc(tr('Titolo'))}"></label></details></div><div class="source-actions">${safeUrl?`<a href="${safeUrl}" target="_blank" rel="noopener noreferrer">${esc(tr('Apri YouTube'))}</a>`:''}<button type="button" data-choose-source="${song.id}:${index}" ${safeUrl?'':'disabled'}>${esc(tr('Usa questa'))}</button></div><div class="source-video" hidden></div></div>`;
    }).join('');
    return `<section class="source-choice"><div class="eyebrow">${esc(tr('Una scelta per'))} ${esc([song.artist,song.title].filter(Boolean).join(' — '))}</div><h3>${esc(tr('Quale registrazione vuoi?'))}</h3><p>${esc(review.reason||tr('Scegli una versione e VF riprende la preparazione.'))}</p>${candidates}<details><summary>${esc(tr('Ho un altro link YouTube'))}</summary><div class="source-manual" data-manual="${song.id}"><input type="text" class="manual-artist" placeholder="${esc(tr('Artista'))}" value="${esc(song.artist||'')}" aria-label="${esc(tr('Artista'))} ${esc(tr('per'))} ${esc(song.title)}"><input type="url" class="manual-url" placeholder="${esc(tr('URL YouTube del video'))}" aria-label="${esc(tr('URL YouTube del video'))} ${esc(tr('per'))} ${esc(song.title)}"><button type="button" data-manual-source="${song.id}">${esc(tr('Usa questo link'))}</button></div></details></section>`;
  }).join('');
  for(const id of ['#job-choices','#songs-choices']){const node=$(id);if(node)node.innerHTML=cards}
}
async function chooseSource(id,candidate){
  const pending=data.pendingSongs[id];if(!pending)return;
  const url=candidate.youtube_url||candidate.url;
  if(!youtubeId(url))throw Error(tr('Indica artista e URL YouTube validi'));
  const artist=(candidate.selectedArtist??(pending.artist||candidate.artist||'')).trim();
  const title=(candidate.selectedTitle||pending.title||candidate.title||candidate.video_title||'').replace(/\s*(?:\((?:official|audio|video|lyric|lyrics|testo|remaster|hd|4k)[^)]*\)|\[(?:official|audio|video|lyric|lyrics|testo|remaster|hd|4k)[^\]]*\])\s*$/i,'').trim();
  const buttons=document.querySelectorAll(`[data-choose-source^="${id}:"]`);
  buttons.forEach(button=>button.disabled=true);
  try{
    await api('/api/jobs',{method:'POST',body:JSON.stringify({pendingIds:[id],sources:{[id]:{artist,title,youtubeUrl:url,videoTitle:candidate.video_title||''}}})});
    await refresh();showToast(tr('Versione scelta. La preparazione riparte.'));
  }catch(error){buttons.forEach(button=>button.disabled=false);throw error}
}
async function acquireSongs(){
  acquireDraft=$('#songs-acquire-input').value.trim();
  if(!acquireDraft)return showToast(tr('Scrivi almeno un titolo'));
  const button=$('#songs-acquire-start'),feedback=$('#songs-acquire-feedback');
  if(importedMissingIds.length){
    button.disabled=true;
    try{
      const active=new Set(data.jobs.filter(job=>job.status==='running').flatMap(job=>job.pendingIds||[]));
      const ids=importedMissingIds.filter(id=>data.pendingSongs?.[id]&&!active.has(id)&&data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(id))?.status!=='needs_review');
      if(!ids.length){
        const needsChoice=importedMissingIds.some(id=>data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(id))?.status==='needs_review');
        return showToast(tr(needsChoice?'Da scegliere':'Preparazione già in corso'));
      }
      await api('/api/jobs',{method:'POST',body:JSON.stringify({pendingIds:ids})});
      importedMissingIds=[];acquireDraft='';await refresh();
      feedback.textContent=tr('Il lavoro prosegue anche se cambi schermata.');
    }finally{button.disabled=false}
    return;
  }
  const targetSetlist=acquireAddToSetlist?acquireSetlistId:null;
  if(acquireAddToSetlist&&!targetSetlist)return showToast(tr('Nuova scaletta +'));
  button.disabled=true;feedback.textContent=tr('Controllo i titoli…');
  try{
    let lines=acquireDraft.split(/\r?\n/).map(line=>line.trim()).filter(Boolean);
    if(/^https:\/\/(?:www\.|m\.)?youtube\.com\/playlist\?/i.test(acquireDraft)){
      const preview=await api('/api/playlist-preview',{method:'POST',body:JSON.stringify({url:acquireDraft})});
      lines=preview.songs.map(song=>`${song.artist} - ${song.title}`);
      if(preview.needsReview.length)feedback.textContent=`${preview.needsReview.length} ${tr('voci della playlist richiedono un titolo o artista più chiaro.')}`;
    }
    if(lines.length>100)throw Error(tr('Aggiungi fino a 100 brani per volta'));
    const ids=[],included=[],skipped=[];let restored=0;
    for(const line of lines){
      const result=await api(`/api/resolve?query=${encodeURIComponent(line)}`);
      if(result.status==='missing'){
        const song=await api('/api/pending',{method:'POST',body:JSON.stringify({input:line,force:false})});
        data.pendingSongs[song.id]=song;ids.push(song.id);included.push(song.id);
      }else if(result.status==='existing'&&result.matchId?.startsWith('p_')){
        included.push(result.matchId);
        const latest=data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(result.matchId));
        if(!data.jobs.some(job=>job.status==='running'&&job.pendingIds?.includes(result.matchId))&&latest?.status!=='needs_review')ids.push(result.matchId);
      }else if(result.status==='trashed'&&result.matchId){
        await api('/api/song-trash',{method:'POST',body:JSON.stringify({action:'restore',songId:result.matchId})});
        restored++;included.push(result.matchId);
      }else{if(result.status==='existing'&&result.matchId)included.push(result.matchId);skipped.push(line)}
    }
    if(targetSetlist&&included.length){
      if(saveTimer&&currentSetlist()?.id===targetSetlist)await saveSetlist(currentSetlist());
      await saveQueue.catch(()=>{});
      const list=data.setlists.find(item=>item.id===targetSetlist);
      if(!list)throw Error(tr('Scaletta'));
      const added=[...new Set(included)].filter(id=>!list.songIds.includes(id));
      if(added.length){
        const next={...list,songIds:[...list.songIds,...added],settings:allSettings(list)};
        const saved=await api('/api/setlists',{method:'POST',body:JSON.stringify({id:next.id,title:next.title,songIds:next.songIds,settings:allSettings(next)})});
        data.setlists=data.setlists.map(item=>item.id===saved.id?saved:item);
      }
    }
    if(ids.length)await api('/api/jobs',{method:'POST',body:JSON.stringify({pendingIds:[...new Set(ids)]})});
    acquireDraft='';$('#songs-acquire-input').value='';
    await refresh();
    feedback.textContent=ids.length?`${ids.length} ${tr(ids.length===1?'brano da preparare':'brani da preparare')}. ${tr('Il lavoro prosegue anche se cambi schermata.')}`:tr('Nessun nuovo brano da preparare.');
    if(restored)feedback.textContent+=` ${restored} ${tr(restored===1?'brano recuperato dal cestino.':'brani recuperati dal cestino.')}`;
    if(skipped.length)feedback.textContent+=` ${skipped.length} ${tr('già presenti o simili: controlla la Libreria.')}`;
  }finally{button.disabled=false}
}
async function changeSongTrash(action,songId){
  const body={action};if(songId)body.songId=songId;
  const result=await api('/api/song-trash',{method:'POST',body:JSON.stringify(body)});
  if(action==='delete')selectedSongId=null;
  await refresh();
  if(action==='delete')document.querySelector('.songs-trash').open=true;
  if(action==='purge'||action==='empty'){if(result.status==='partial')showToast(tr('Non tutti i brani sono stati eliminati. Riprova.'));else if(result.retainedExternal>0)showToast(tr('I file esterni o condivisi sono stati conservati.'))}
  return result;
}
// Keep the lyric text independent of chord labels and vocal tracking indices.
function vfVerse(line){
  if(vfInstrumental(line)&&line.includes('|')){
    const bars=line.split('|').filter(x=>x.trim());
    return '<span class="vf-bars">'+bars.map(bar=>'<span class="vf-measure">'+bar.trim().split(/\s+/).map(beat=>
      '<b>'+esc(beat.replace(/\]\[/g,' · ').replace(/[\[\]]/g,''))+'</b>').join('')+'</span>').join('')+'</span>';
  }
  if(!/\[[^\]\n]{1,30}\]/.test(line))return esc(line);
  // A ChordPro token applies to the next character, including a syllable inside a word.
  const cells=[];
  const joined=line.trim().replace(/(\[[^\]\n]{1,30}\])\s+(?=\S)/gu,'$1');
  for(const [group,word] of joined.split(/\s+/).entries()){
    let labels=[],part='';
    function emit(){
      if(!part&&!labels.length)return;
      cells.push({part,labels,group});labels=[];part='';
    }
    for(const token of word.split(/(\[[^\]\n]{1,30}\])/).filter(Boolean)){
      if(token.startsWith('[')&&token.endsWith(']')){
        if(part)emit();labels.push(token.slice(1,-1));
      }else part+=token;
    }
    emit();
  }
  const lyric=c=>'<span data-group="'+c.group+'">'+esc(c.part)+'</span>';
  const harmony=c=>'<span>'+c.labels.map(l=>'<b>'+esc(l)+'</b>').join(' ')+'</span>';
  return '<span class="vf-score"><span class="vf-pair"><span class="vf-text-row">'+cells.map(lyric).join('')+
    '</span><span class="vf-chord-row">'+cells.map(harmony).join('')+'</span></span></span>';
}
function vfFlow(host){
  if(!host?.querySelectorAll)return;
  // Measure each real glyph in its own font. Wrap whole words, not detached chords.
  const all=Array.from(host.querySelectorAll('.vf-score'));
  const jobs=all.map(score=>{
    const a=Array.from(score.querySelectorAll('.vf-text-row>span')),b=Array.from(score.querySelectorAll('.vf-chord-row>span'));
    if(!a.length||a.length!==b.length)return;
    const w=score.clientWidth;if(!w)return;
    const em=parseFloat(getComputedStyle(score).fontSize);
    const groups=[];
    for(let i=0;i<a.length;i++){
      const n=a[i].dataset.group;
      if(groups.at(-1)?.n!==n)groups.push({n,cols:[],width:0});
      const g=groups.at(-1),width=Math.ceil(Math.max(a[i].getBoundingClientRect().width,b[i].getBoundingClientRect().width));
      g.cols.push({i,width});g.width+=width;
    }
    return {score,a,b,w,em,groups};
  });
  for(const job of jobs){
    if(!job)continue;
    const {score,a,b,w,em,groups}=job;
    const frag=document.createDocumentFragment(),gap=Math.ceil(em*.34);
    let pair,words,chords,used=0,columns=[];
    function row(){
      pair=document.createElement('span');pair.className='vf-pair';
      words=document.createElement('span');words.className='vf-text-row';
      chords=document.createElement('span');chords.className='vf-chord-row';
      pair.append(words,chords);frag.append(pair);used=0;columns=[];
    }
    function finish(){
      if(!pair)return;
      const tracks=columns.join(' ');
      words.style.gridTemplateColumns=tracks;chords.style.gridTemplateColumns=tracks;
    }
    // Avoid a lone word on the next line, especially after an article.
    let remaining=groups.reduce((n,g)=>n+g.width+gap,0)-gap;
    for(const [k,g] of groups.entries()){
      const prev=groups[k-1];
      const tail=groups.slice(k,k+2).reduce((n,x)=>n+x.width+gap,0)-gap;
      const split=used&&used+gap+g.width>w;
      const orphan=used&&k===groups.length-2&&used+gap+remaining>w&&remaining<=w;
      const joinNext=used&&prev&&tail<=w&&used+gap+tail>w&&/^(il|lo|la|le|gli|un|una|e|di|per|con|a|da|che|the|of|to|in)$/i.test(a[g.cols[0].i].textContent);
      if(!pair||split||orphan||joinNext){finish();row()}
      remaining-=g.width+gap;
      if(used){columns[columns.length-1]=(parseInt(columns.at(-1))+gap)+'px';used+=gap}
      for(const {i,width} of g.cols){
        columns.push(width+'px');used+=width;words.append(a[i]);chords.append(b[i]);
      }
    }
    finish();score.replaceChildren(frag);
  }
}
function vfWatchScore(host){
  if(!host?.querySelectorAll)return;
  vfFlow(host);
  if(document.fonts?.status==='loading')document.fonts.ready.then(()=>{if(host.isConnected)vfFlow(host)});
  if(!host.vfWatch&&typeof ResizeObserver==='function'){
    let last='',frame;
    const observer=new ResizeObserver(()=>{
      if(!host.isConnected){observer.disconnect();delete host.vfWatch;return}
      const key=[host.clientWidth,getComputedStyle(host.querySelector('.vf-score')||host).fontSize,host.querySelector('.vf-score')?.getBoundingClientRect().width].join(':');
      if(last===key)return;
      last=key;cancelAnimationFrame(frame);frame=requestAnimationFrame(()=>vfFlow(host));
    });
    observer.observe(host);host.vfWatch=observer;
  }
}
function vfInstrumental(line){
  return !line.replace(/\[[^\]\n]{1,30}\]/g,'').replace(/[\s|:./%–-]/g,'');
}
function vfVerseRows(content){
  return content.split(/\r?\n/).filter(line=>!/^\s*(?:\{[^{}]*\}\s*$|#)/.test(line));
}
function vfLiveVerses(content,lines){
  const rows=vfVerseRows(content).filter(line=>line.trim());
  const plain=line=>line.replace(/\[[^\]\n]{1,30}\]/g,'').trim().replace(/\s+/g,' ');
  const voiced=rows.filter(row=>!vfInstrumental(row));
  if(!voiced.length&&rows.length)return rows.map(row=>'<div class="vf-rest">'+vfVerse(row)+'</div>').join('');
  if(!voiced.length||voiced.length!==lines.length||!voiced.every((row,i)=>plain(row)===plain(lines[i])))return null;
  let index=0;
  return rows.map(row=>!vfInstrumental(row)?'<p class="lyric-line" data-line="'+(index++)+'">'+vfVerse(row)+'</p>':
    '<div class="vf-rest">'+vfVerse(row)+'</div>').join('');
}
function renderChordPreview(){
  const preview=$('#chordpro-preview');if(!preview)return;
  const content=$('#chordpro-editor')?.value||'';
  preview.innerHTML=vfVerseRows(content).map(line=>'<div class="preview-line">'+(vfVerse(line)||'&nbsp;')+'</div>').join('')||'<div class="empty-list">'+esc(tr('Il testo comparirà qui.'))+'</div>';
  vfWatchScore(preview);
}
function hasLyricsContent(text){
  if(typeof text!=='string')return false;
  // ChordPro metadata, comments, chord tokens and invisible marks are not lyrics.
  return text.split(/\r?\n/).filter(line=>!/^\s*#/.test(line))
    .map(line=>line.replace(/\{[^{}\r\n]*\}/g,'').replace(/\[[^\]\r\n]*\]/g,''))
    .some(line=>/[\p{L}\p{N}]/u.test(line));
}
function updateMissingLyricsHint(text){
  const hint=$('#song-detail .lyrics-missing');if(!hint)return;
  hint.hidden=hasLyricsContent(text);
  const lookup=lyricsLookup.get(selectedSongId);
  const button=hint.querySelector('#lyrics-auto-retry'),status=hint.querySelector('.lyrics-auto-status');
  if(button)button.disabled=lookup?.running===true||!!(typeof vfIdeas!=='undefined'&&vfIdeas.get(selectedSongId)?.words?.running);
  if(status)status.textContent=lookup?.message?tr(lookup.message):'';
}
async function retryLyrics(){
  const id=selectedSongId,draft=docDrafts[id];
  if(!id||draft===undefined||hasLyricsContent(draft)||lyricsLookup.get(id)?.running)return;
  const state={running:true,message:'Cerco il testo…'};
  lyricsLookup.set(id,state);
  updateMissingLyricsHint(draft);
  try{
    const result=await api('/api/lyrics/retry',{method:'POST',body:JSON.stringify({songId:id})});
    if(result.status==='saved'&&docDrafts[id]===draft){
      docDrafts[id]=result.chordProText;
      savedLyricsText.set(id,result.chordProText);
      if(view==='songs'&&selectedSongId===id){
        $('#chordpro-editor').value=result.chordProText;
        $('#doc-save-state').textContent=tr('Salvato');
        renderChordPreview();
      }
    }
    if(result.status==='saved' && result.synced===false && docDrafts[id]===result.chordProText) scheduleLyricsAlign(id);
    state.message=({missing:'Nessun testo trovato per questa versione.',instrumental:'La registrazione risulta strumentale.',
      existing:'Il testo del brano è già presente.'})[result.status]||'';
    if(result.status==='existing'&&docDrafts[id]===draft){
      const current=await api(`/api/song?id=${encodeURIComponent(id)}`);
      if(hasLyricsContent(current.chordProText||'')&&docDrafts[id]===draft){
        docDrafts[id]=current.chordProText;
        savedLyricsText.set(id,current.chordProText);
        if(!parseLrc(current.lrc||'').length)scheduleLyricsAlign(id);
        if(view==='songs'&&selectedSongId===id){
          $('#chordpro-editor').value=current.chordProText;
          renderChordPreview();
        }
      }
    }
  }catch(error){state.message=error.message}
  finally{
    state.running=false;
    if(view==='songs'&&selectedSongId===id)updateMissingLyricsHint(docDrafts[id]);
  }
}
async function loadSongDocument(id,imported=false){
  const savedBeforeRead=savedLyricsText.get(id);
  const song=await api(`/api/song?id=${encodeURIComponent(id)}`);
  const untouched=docDrafts[id]===undefined;
  if(savedLyricsText.get(id)===savedBeforeRead)savedLyricsText.set(id,song.chordProText||'');
  if(untouched){docDrafts[id]=(song.chordProText||'').replace(/\r\n?/g,'\n');savedLyricsText.set(id,docDrafts[id])}
  if(untouched&&song.automaticChords){
    const text=docDrafts[id];
    vfCharts.set(id,{text,base:vfBare(text),bars:text.includes('|'),estimated:true,meter:4,phase:0,bpm:song.bpm||120});
  }
  const timed=untouched && parseLrc(song.lrc||song.lrcText||'').some(row=>row.text?.trim());
  if(timed){
    // Opening an already timed document should never trigger a new pass over the voice.
    lyricsAlignState.set(id,{status:'existing',message:'Testo già sincronizzato',text:docDrafts[id],fromLibrary:true});
    paintLyricsAlign(id);
  }else if(imported || (view==='songs' && selectedSongId===id))scheduleLyricsAlign(id);
  if(view==='songs'&&selectedSongId===id){if(untouched){$('#chordpro-editor').value=docDrafts[id];$('#doc-save-state').textContent=tr('Salvato')}updateMissingLyricsHint(docDrafts[id]);renderChordPreview();$('.vfIdeas')?.vfRun()}
}
async function saveChordpro(id){
  if(docDrafts[id]===undefined)return;
  const content=docDrafts[id];
  // Each song has one writer. A delayed earlier save cannot overwrite a more recent edit.
  const writers=saveChordpro.pending??=new Map();
  const prior=writers.get(id);
  const item=typeof vfCharts==='undefined'?null:vfCharts.get(id);
  const timing=typeof vfLookupTimings==='undefined'?null:vfLookupTimings.get(id);
  const body={songId:id,text:content};
  if(item?.text===content&&item.base!==content)body.automaticChords=true;
  if(timing?.text===content){body.lookupLrc=timing.lrc;if(timing.starts)body.draftStartsMs=timing.starts}
  const post=()=>api('/api/chordpro',{method:'POST',body:JSON.stringify(body)});
  const pending=prior?prior.then(post,post):post();
  writers.set(id,pending);
  let response;
  try{response=await pending}finally{if(writers.get(id)===pending)writers.delete(id)}
  if(selectedSongId===id&&$('#doc-save-state')&&docDrafts[id]===content)$('#doc-save-state').textContent=tr('Salvato');
  if(docDrafts[id]===content){savedLyricsText.set(id,content);
    if(timing)vfLookupTimings.delete(id);
    scheduleLyricsAlign(id);
    if(item?.pending)vfQueuePosition(id);
  }
  return response;
}
function lyricProfile(){
  const profiles=globalThis.VFModelSetup?.lyricProfiles?.() || [];
  const find=id=>profiles.find(p=>p.id===id);
  const base=find('whisper-base-q5');
  return find(selectedLyricsProfile)?.id || base?.id || 'whisper-tiny';
}
function lyricsProfileMenu(){
  const profiles=globalThis.VFModelSetup?.lyricProfiles?.() || [];
  if(!profiles.some(p=>p.id==='whisper-base-q5')) return '';
  const chosen=lyricProfile();
  return `<select id="lyrics-sync-profile" aria-label="${esc(tr('Modello di sincronizzazione'))}">${profiles.map(p=>`<option value="${esc(p.id)}"${p.id===chosen?' selected':''}>${p.id==='whisper-base-q5'?'Whisper Base':'Whisper Tiny'}</option>`).join('')}</select>`;
}
document.addEventListener('change',event=>{
  if(event.target.id!=='lyrics-sync-profile')return;
  selectedLyricsProfile=event.target.value;
  try {localStorage.setItem('vf-lyrics-model',selectedLyricsProfile)} catch {}
  scheduleLyricsAlign(selectedSongId);
});
function vfJoined(text){
  return vfVerseRows(text||'').some(row=>!vfInstrumental(row)&&/\[[A-G][^\]]*\]/.test(row)&&hasLyricsContent(row));
}
function vfSongStep(id){
  const step=document.querySelector?.('#vfSongStep');
  if(!step||selectedSongId!==id||view!=='songs')return;
  const btn=step.querySelector('button'),status=step.querySelector('span'),txt=docDrafts[id];
  const state=lyricsAlignState.get(id),item=vfIdeas.get(id)?.words;
  const ready=['done','existing'].includes(state?.status),words=hasLyricsContent(txt);
  btn.hidden=false;btn.disabled=txt===undefined;
  if(!words){
    btn.textContent='Trova testo';
    btn.hidden=!!document.querySelector('#lyrics-auto-retry')||!!item?.text;
    status.textContent=item?.text?'Verifica le parole e conferma la versione qui sotto.':item?.running?'Cerco il testo…':'Cerca il testo oppure incollalo. Gli accordi seguiranno il canto.';
  }else if(state?.running||vfAnalyzing.has(id)){
    btn.disabled=true;btn.textContent=state?.running?'Ascolto la voce…':'Posiziono gli accordi…';
    status.textContent='Puoi continuare a lavorare. Il risultato si salva in automatico.';
  }else if(ready&&vfJoined(txt)){
    btn.hidden=true;status.textContent='Testo sincronizzato con accordi · Controlla il risultato in LIVE.';
  }else{
    btn.textContent='Sincronizza voce e accordi';
    status.textContent=ready?'Controlla la traccia e gli accordi rilevati.':state?.message||'Uso la voce di questa registrazione per posizionare le parole e gli accordi.';
  }
}
async function vfJoinSong(id){
  const before=docDrafts[id];
  if(view!=='songs'||selectedSongId!==id||vfGate||sourceTab||!hasLyricsContent(before)||savedLyricsText.get(id)!==before||vfJoined(before)||vfAnalyzing.has(id))return;
  if(!['done','existing'].includes(lyricsAlignState.get(id)?.status))return;
  const base=vfBare(before);
  const old=before.match(/\[[A-G][^\]\n]*\]/g)||[];
  let chords=chordDocs[id];
  if(!chords)chords=await api('/api/chords?id='+encodeURIComponent(id));
  if(old.length){
    const labels=(chords?.events||[]).map(e=>'['+e.label+']');
    const count=a=>a.slice().sort().join('');
    if(count(old)!==count(labels)){
      const step=document.querySelector('#vfSongStep span');
      if(selectedSongId===id&&step)step.textContent='Accordi personalizzati conservati. Controlla la griglia prima di ricalcolare.';
      return;
    }
  }
  const done=vfPlace(id,before,chords,{base,undo:before,aligned:true},true);
  vfSongStep(id);
  try{await done}finally{vfSongStep(id)}
}
function paintLyricsAlign(id){
  vfSongStep(id);
  if(view!=='songs'||selectedSongId!==id)return;
  const state=lyricsAlignState.get(id);
  const label=$('#lyrics-sync-status'),offer=$('#lyrics-model-offer'),model=$('#lyrics-sync-model');
  const profile=lyricProfile(),info=globalThis.VFModelSetup?.lyricProfiles?.().find(p=>p.id===profile);
  const download=info?.download,downloading=download?.status==='downloading';
  const retry=$('#vfRetryTiming');
  if(retry)retry.disabled=!!state?.running||!!downloading||!hasLyricsContent(docDrafts[id])||!canAlignLyrics(id);
  if(label)label.textContent=downloading?tr('Download in corso')+' · '+Math.floor(100*download.downloadedBytes/download.totalBytes)+'%':state?.message?tr(state.message):'';
  if($('#lyrics-sync-profile'))$('#lyrics-sync-profile').disabled=Boolean(state?.running)||downloading;
  const show=state?.status==='missing-model' && Boolean(download) && !info.available;
  if(offer)offer.hidden=!show;
  if(show && model){
    model.textContent=tr('Scarica il modello')+' · '+(profile==='whisper-base-q5'?'Whisper Base':'Whisper Tiny')+' ('+Math.round(download.totalBytes/1e6)+' MB)';
    model.disabled=downloading||!info.diskReady||!info.memoryReady;
    for(const [selector,link] of [['#lyrics-model-source',download.sourceUrl],['#lyrics-model-terms',download.authorTermsUrl]]){
      const a=$(selector); if(a){if(/^https:\/\//.test(link||'')){a.href=link;a.hidden=false}else a.hidden=true}
    }
  }
}
function canAlignLyrics(id){
  return data.capabilities?.lyricsAlign===true && /^[a-f0-9]{16}$/.test(id);
}
function scheduleLyricsAlign(id,retry=0){
  const known=lyricsAlignState.get(id);
  if(known?.fromLibrary && known.text===docDrafts[id])return;
  if(known?.fromLibrary)lyricsAlignState.delete(id);
  if(!canAlignLyrics(id) || !hasLyricsContent(docDrafts[id]) || savedLyricsText.get(id)!==docDrafts[id])return;
  const profile=lyricProfile(), info=globalThis.VFModelSetup?.lyricProfiles?.().find(p=>p.id===profile);
  if(!info){
    awaitingLyricsCatalog.add(id);
    lyricsAlignState.set(id,{message:'Testo salvato · in attesa del motore vocale'});
    paintLyricsAlign(id);return;
  }
  awaitingLyricsCatalog.delete(id);
  const text=docDrafts[id],old=lyricRequests.get(id);
  if(old?.text===text && old.profile===profile && old.installed===info.installed)return;
  lyricRequests.set(id,{text,profile,installed:info.installed,retry});
  if(!lyricsAlignState.get(id)?.running){
    lyricsAlignState.set(id,{message:retry?'Motore occupato · nuovo tentativo in coda':
      view==='live'||vfGate?'Testo salvato · sincronizzazione dopo LIVE':'Testo salvato · sincronizzazione in coda'});
    paintLyricsAlign(id);
  }
  clearTimeout(lyricsAlignTimers.get(id));
  lyricsAlignTimers.set(id,setTimeout(()=>{
    lyricsAlignTimers.delete(id);
    if(docDrafts[id]!==text||savedLyricsText.get(id)!==text){
      if(lyricRequests.get(id)?.text===text)lyricRequests.delete(id);
      return;
    }
    lyricsQueue.add(id);void drainLyricsQueue();
  },retry?1500*retry:900));
}
async function drainLyricsQueue(){
  if(vfGate||lyricsWorkerBusy||view==='live')return;
  lyricsWorkerBusy=true;
  try{
    while(!vfGate&&lyricsQueue.size && view!=='live'){
      const id=lyricsQueue.values().next().value;
      lyricsQueue.delete(id);
      await runLyricsAlign(id);
    }
  }finally{lyricsWorkerBusy=false;}
}
async function runLyricsAlign(id){
  const text=docDrafts[id];
  if(!hasLyricsContent(text)||savedLyricsText.get(id)!==text)return;
  const profile=lyricProfile();
  const request=lyricRequests.get(id);
  const state={running:true,started:Date.now(),text,profile,message:'Sincronizzazione del testo in corso…'};
  lyricsAlignState.set(id,state);
  paintLyricsAlign(id);
  try{
    const detected=globalThis.VFTextLanguage?.detect(text)?.language;
    const chosen=typeof vfDraftLanguages==='undefined'?null:vfDraftLanguages.get(id);
    const language=chosen||(detected==='en-us'?'en':detected==='it'?'it':undefined);
    const setup=globalThis.VFModelSetup;
    if(setup?.can?.(profile)&&!setup.lyricProfiles().find(p=>p.id===profile)?.available){
      if(profile==='whisper-base-q5'&&!language)throw Error('Whisper Base richiede un testo italiano o inglese. Seleziona Whisper Tiny per altre lingue.');
      state.message='Scarica il modello';vfWorkStatus();
      await setup.ensure(profile);
      state.message='Sincronizzazione del testo in corso…';vfWorkStatus();
      if(text!==docDrafts[id]||view==='live'||vfGate)return;
    }
    const result=await api('/api/lyrics/align',{method:'POST',body:JSON.stringify({songId:id,language,profile,replaceGenerated:true})});
    state.status=result.status;
    state.message=({
      done:'Testo sincronizzato',existing:'Testo già sincronizzato',
      'missing-model':'Scarica il modello vocale per sincronizzare il testo.',
      'missing-tool':'Il motore vocale manca in questa versione.',
      'missing-vocals':'Audio originale e traccia vocale non disponibili.',
      'low-confidence':'La voce e il testo coincidono troppo poco per sincronizzarli.',
      stale:'Il brano o il testo sono cambiati. Riprova.',
      busy:'Altra sincronizzazione in corso. Riprova tra poco.',
      'empty-text':'Inserisci il testo da sincronizzare.'
    })[result.status]||'Sincronizzazione non riuscita.';
    if(['done','existing'].includes(result.status)){
      if(typeof vfVerseRows==='function'&&!vfJoined(text)&&docDrafts[id]===text)await vfJoinSong(id);
      else if(typeof vfRefineChart==='function'&&typeof vfCharts!=='undefined'&&vfCharts.get(id)?.pending)vfRefineChart(id);
    }
    if(result.status==='done'){setlistFacts.delete(id);if(view==='scalette')void loadSetlistFacts();}
    if(['done','existing'].includes(result.status)&&liveSong?.id===id&&view==='live'){
      const updated=await api(`/api/song?id=${encodeURIComponent(id)}`);
      if(liveSong?.id===id && view==='live' && liveSettings[liveIndex]?.base!==false && updated.lrc){
        liveSong.lrc=updated.lrc;
        lrcLines=parseLrc(updated.lrc);
        trackingLines=lrcLines.map(line=>line.text);
        activeLyric=-1;
        renderLyricsPanel();
        updateLyrics(mixer?.engine?.currentPosition()||0,mixer);
      }
    }
  }catch(error){state.message=error.message||'Sincronizzazione non riuscita.'}
  finally{
    state.running=false;
    delete state.text;
    paintLyricsAlign(id);
    if(request&&request===lyricRequests.get(id)&&text===docDrafts[id]&&text===savedLyricsText.get(id)
       &&['busy','stale'].includes(state.status)&&request.retry<2){
      lyricRequests.delete(id);
      scheduleLyricsAlign(id,request.retry+1);
    }
    if(state.changed && text!==docDrafts[id])scheduleLyricsAlign(id);
  }
}
async function loadChordSuggestions(id){
  chordDocs[id]=await api(`/api/chords?id=${encodeURIComponent(id)}`);
  if(view==='songs'&&selectedSongId===id){renderChordSuggestions();$('.vfIdeas')?.vfRun()}
}
// Chord placement always uses source seconds, independent of LIVE speed.
function vfChart(source,events,song,grid,meter=4,phase=0){
  const valid=events.filter(e=>Number.isFinite(e.start)&&e.start>=0&&e.start<86400&&
    typeof e.label==='string'&&/^[A-G][a-zA-Z0-9#+°ø♭♯()/-]{0,29}$/.test(e.label))
    .sort((a,b)=>a.start-b.start);
  if(!valid.length)return {text:source,reason:'Nessun accordo riconosciuto.'};
  const rows=source?source.split(/\r?\n/):[],verses=[];
  const clean=s=>s.normalize('NFC').toLowerCase().replace(/[^\p{L}\p{N}]+/gu,'');
  for(const [index,row] of rows.entries()){
    if(/^\s*(?:#|\{.*\}\s*$)/.test(row))continue;
    if(/\[[^\]\n]{1,30}\]/.test(row))return {text:source,reason:'Accordi già presenti. Conservo le tue modifiche.'};
    const words=Array.from(row.matchAll(/\S+/gu)).filter(m=>clean(m[0]));
    if(words.length)verses.push({index,row,words});
  }
  const lines=parseLrc(song.lrc||'').filter(line=>clean(line.text));
  const synced=verses.length&&verses.length===lines.length&&
    verses.every((v,i)=>clean(v.row)===clean(lines[i].text)&&(i===0||lines[i].time>lines[i-1].time));
  if(verses.length&&!synced)return {text:source,reason:'In attesa della sincronizzazione del canto. Gli accordi verranno inseriti sotto le parole.',estimated:true,waiting:true};
  const beats=Array.isArray(grid?.beats)&&grid.beats.length>=2&&grid.beats.every((x,i,a)=>
    Number.isFinite(x)&&x>=0&&(!i||x>a[i-1]))?grid.beats:[];
  const bpm=Number(grid?.bpm||song.bpm);
  const step=bpm>=30&&bpm<=300?60/bpm:beats.length?(beats.at(-1)-beats[0])/(beats.length-1):.5;
  const last=valid.at(-1),end=Math.max(Number(song.duration)||0,last.end||last.start+step);
  const width=[2,3,4,5,6,7].includes(meter)?meter:4;
  const notes=[],breaks=new Map(),placed=new Map();
  let measured=0,estimated=0;
  if(synced)verses.forEach(({index,words},i)=>{
    const start=lines[i].time,next=lines[i+1]?.time??end;
    const anchors=song.wordStartsMs?.[i],len=words.length;
    const exact=Array.isArray(anchors)&&anchors.length===len?anchors:[];
    // Short connective words take less of an unmeasured gap. Never use a
    // long instrumental pause to distribute the last few words of a phrase.
    const weight=[0];
    for(const m of words){
      const size=clean(m[0]).length,syllables=(m[0].match(/[aeiouàèéìòùáíóúü]+/gi)||[]).length;
      weight.push(weight.at(-1)+Math.max(.75,syllables*.6+size*.12));
    }
    const gaps=[];
    for(const line of (song.wordStartsMs||[]).slice(Math.max(0,i-3),i+4)){
      if(!Array.isArray(line))continue;
      for(let k=1;k<line.length;k++)if(Number.isFinite(line[k-1])&&Number.isFinite(line[k])){
        const gap=(line[k]-line[k-1])/1000;
        if(gap>.09&&gap<1.6)gaps.push(gap);
      }
    }
    gaps.sort((a,b)=>a-b);
    const pace=gaps.length>=3?gaps[Math.floor(gaps.length/2)]:step;
    let left=-1,t=start;
    for(let j=0;j<=len;j++){
      const mark=exact[j],sec=mark/1000;
      if(j<len&&(!Number.isFinite(mark)||sec<start-.35||sec<t-.15||sec>=next))continue;
      const stop=j<len?Math.max(t,sec):Math.min(next,t+Math.max(1.25,(len-Math.max(left,0))*pace*1.65));
      const from=Math.max(0,left);
      for(let k=left+1;k<j;k++){
        notes.push({index,pos:words[k].index,time:t+(stop-t)*(weight[k]-weight[from])/(weight[j]-weight[from]),real:false});
      }
      if(j<len){notes.push({index,pos:words[j].index,time:stop,real:true});t=stop;left=j}
    }
  });
  // Keep introductions, long rests and endings outside the vocal line indices.
  let cursor=0;
  for(const event of valid){
    const t=event.start;
    while(cursor+1<notes.length&&notes[cursor+1].time<=t)cursor++;
    const a=notes[cursor],b=notes[cursor+1];
    // A held note still belongs to the word being sung. Only snap a nearby
    // anticipatory chord forward, never half-way across a long syllable.
    const ahead=b?b.time-t:Infinity;
    const lead=b&&a.index!==b.index ? .38:Math.max(.12,Math.min(.26,step*.42));
    const word=b&&ahead<=lead&&ahead<Math.abs(t-a.time)?b:a;
    if(!a||t<notes[0].time-.38||(t-a.time>Math.max(2,step*4)&&(!b||b.time-t>.38)&&(!b||b.index!==a.index))){
      const at=!a?rows.length:t<notes[0].time?notes[0].index:b?.index??rows.length;
      if(!breaks.has(at))breaks.set(at,[]);
      breaks.get(at).push(event);continue;
    }
    const key=word.index;
    if(!placed.has(key))placed.set(key,new Map());
    const changes=placed.get(key);
    changes.set(word.pos,(changes.get(word.pos)||'')+'['+event.label+']');
    word.real?measured++:estimated++;
  }
  for(const [i,changes] of placed){
    let out='',prev=0;
    for(const [pos,label] of changes){out+=rows[i].slice(prev,pos)+label;prev=pos}
    rows[i]=out+rows[i].slice(prev);
  }
  function beatAt(t){
    if(!beats.length)return Math.round((t-(grid?.offset||0))/step);
    if(t<=beats[0])return Math.round((t-beats[0])/step);
    if(t>=beats.at(-1))return beats.length-1+Math.round((t-beats.at(-1))/step);
    let lo=0,hi=beats.length-1;
    while(hi-lo>1){const mid=(lo+hi)>>1;if(beats[mid]<=t)lo=mid;else hi=mid}
    return t-beats[lo]<beats[hi]-t?lo:hi;
  }
  function bars(items){
    const changes=new Map();
    for(const e of items){
      const beat=beatAt(e.start)-phase;
      changes.set(beat,(changes.get(beat)||'')+'['+e.label+']');
    }
    const first=Math.floor((beatAt(items[0].start)-phase)/width);
    const final=items.at(-1);
    const last=Math.max(Math.floor((beatAt(final.start)-phase)/width),
      Math.floor((beatAt(final.end||final.start+step)-phase-1)/width));
    if(last-first>2000)throw Error('Brano troppo lungo per la griglia.');
    const out=[];
    for(let i=first;i<=last;i++){
      const cells=Array.from({length:width},(_,j)=>changes.get(i*width+j)||'/');
      if((i-first)%4===0)out.push('|');
      out[out.length-1]+=' '+cells.join(' ')+' |';
    }
    return out.join('\n');
  }
  for(const [i,items] of [...breaks].reverse())rows.splice(i,0,bars(items));
  const info=[];
  if(measured)info.push('Accordi sulle parole riconosciute');
  if(estimated)info.push('Posizioni stimate nella riga');
  if(breaks.size)info.push('Battute da '+width+' movimenti'+(!beats.length?' · tempo stimato':' · controlla il primo movimento'));
  return {text:rows.join('\n'),reason:info.join(' · '),bars:!!breaks.size,estimated:estimated>0||!!verses.length&&!synced};
}
const vfCharts=new Map(),vfAnalyzing=new Set(),vfLookupTimings=new Map(),vfDeferred=new Set(),vfDraftLanguages=new Map();
function vfBare(text){
  return text.split('\n').filter(row=>!(row.includes('|')&&vfInstrumental(row)))
    .map(row=>/^\s*[#{]/.test(row)?row:row.replace(/\[[A-G][^\]\n]{0,29}\]/g,'')).join('\n');
}
function vfEdits(id,old,text){
  const prev=vfCharts.get(id);
  if(prev?.text===text||old===text)return;
  const labels=t=>(t||'').match(/\[[A-G][^\]\n]{0,29}\]/g)?.join('')||'';
  const base=vfBare(text),tags=labels(text);
  // Never move manually inserted or corrected chords.
  if(tags&&(!prev||prev.text!==old||labels(old)!==tags||vfBare(old)===base)){
    vfCharts.delete(id);return;
  }
  if(!hasLyricsContent(base)){vfDraftLanguages.delete(id);vfCharts.delete(id);return}
  vfCharts.set(id,{...prev,text,base,undo:base,pending:true,estimated:true,bars:false,reason:'Ricalcolo dopo il salvataggio'});
}
function vfQueuePosition(id){
  const item=vfCharts.get(id);
  if(!item||docDrafts[id]!==item.text||savedLyricsText.get(id)!==item.text)return;
  if(vfAnalyzing.has(id)){vfDeferred.add(id);return}
  const allowed=()=>!!document.querySelector('.vfIdeas [data-idea="notes"]')?.checked;
  if(!allowed()||view!=='songs'||selectedSongId!==id||vfGate)return;
  vfPlace(id,item.text,chordDocs[id],{...item,allowed,force:!!item.pending},true).catch(e=>showToast(e.message));
}
function renderChordSuggestions(){
  const id=selectedSongId,panel=$('#chord-suggestions');if(!panel)return;
  const item=vfCharts.get(id),valid=item?.text!==undefined&&item.text===docDrafts[id];
  const undo=$('#vf-undo-chords'),opts=$('#vf-bar-options');
  undo.hidden=!valid||item.pending||item.waiting||typeof item.undo!=='string'||item.undo===item.text;opts.hidden=!(valid&&item.bars);
  $('#analyze-chords').disabled=vfAnalyzing.has(id);
  if(valid&&item.bars){
    $('#vf-meter').value=String(item.meter);
    $('#vf-phase').max=item.meter;$('#vf-phase').value=String(item.phase+1);
    $('#vf-bpm').value=String(item.bpm);$('#vf-bpm').disabled=!!item.grid?.beats?.length;
  }
  panel.textContent=vfAnalyzing.has(id)?tr('Cerco gli accordi.'):valid?item.reason:'';
}
async function vfPlace(id,before,doc,settings={},refresh=false){
  if(vfAnalyzing.has(id)||before===undefined)return;
  const current=()=>view==='songs'&&selectedSongId===id&&docDrafts[id]===before&&(!settings.allowed||settings.allowed())&&
    $('#chordpro-editor')?.value===before&&!vfGate;
  if(!current())return;
  vfAnalyzing.add(id);renderChordSuggestions();
  try{
    const force=!!settings.force||(!settings.aligned&&doc?.analyzer==='VoiceFollowing chroma v1');
    if(force||!doc?.events?.length)doc=await api('/api/chords',{method:'POST',body:JSON.stringify({songId:id,action:'analyze',force})});
    chordDocs[id]=doc;
    if(!current())return;
    if(!doc.events?.length){showToast(tr('Nessun accordo riconosciuto.'));return}
    const song=await api('/api/song?id='+encodeURIComponent(id));
    let grid=settings.grid;
    if(!grid&&data.capabilities?.beatMap){
      try{
        let r=await api(beatMapUrl(id));
        if(r.status==='missing'&&current())r=await api('/api/beat-map',{method:'POST',body:JSON.stringify({songId:id})});
        for(let i=0;r.status==='pending'&&current()&&i<12;i++){
          await new Promise(resolve=>setTimeout(resolve,300));r=await api(beatMapUrl(id));
        }
        if(r.status==='ready')grid=r.map;
      }catch{ /* Meter and tempo remain editable. */ }
    }
    if(!current())return;
    const base=settings.base??before,meter=settings.meter||4,phase=settings.phase||0;
    const bpm=settings.bpm||Math.round(grid?.bpm||song.bpm||120);
    const chart=vfChart(base,doc.events,song,{...grid,bpm},meter,phase);
    if(settings.aligned&&!vfJoined(chart.text))return;
    if(chart.waiting){
      vfCharts.set(id,{...chart,text:before,base,meter,phase,bpm,grid});
      scheduleLyricsAlign(id);return;
    }
    if(chart.text===base){if(!refresh)showToast(chart.reason);return}
    if(chart.text===before){
      vfCharts.set(id,{...chart,base,undo:settings.undo??base,meter,phase,bpm,grid});return;
    }
    if(chart.text.length>80000||new TextEncoder().encode(chart.text).length>100000)throw Error('Testo troppo lungo per inserire gli accordi.');
    vfCharts.set(id,{...chart,base,undo:settings.undo??base,meter,phase,bpm,grid});
    if(vfCharts.size>32)vfCharts.delete(vfCharts.keys().next().value);
    const editor=$('#chordpro-editor');
    editor.value=chart.text;editor.dispatchEvent(new Event('input',{bubbles:true}));
    clearTimeout(docSaveTimers[id]);
    try{await saveChordpro(id)}
    catch(e){if(docDrafts[id]===chart.text&&selectedSongId===id&&$('#doc-save-state'))$('#doc-save-state').textContent=tr('Da salvare');throw e}
  }finally{
    vfAnalyzing.delete(id);
    if(view==='songs'&&selectedSongId===id)renderChordSuggestions();
    if(vfDeferred.delete(id))vfRefineChart(id);
  }
}
function vfRefineChart(id){
  const item=vfCharts.get(id);
  if(item?.estimated)vfQueuePosition(id);
}
document.addEventListener('change',event=>{
  if(!['vf-meter','vf-phase','vf-bpm'].includes(event.target.id))return;
  const id=selectedSongId,item=vfCharts.get(id);
  if(!item?.bars||docDrafts[id]!==item.text)return;
  const meter=Number($('#vf-meter').value),phase=Math.max(0,Math.min(meter-1,Number($('#vf-phase').value)-1));
  const bpm=Number($('#vf-bpm').value);
  if(bpm<30||bpm>300)return renderChordSuggestions();
  vfPlace(id,item.text,chordDocs[id],{...item,meter,phase,bpm},true).catch(e=>showToast(e.message));
});
function mp3PreparationAvailable(state){
  if(vfLazyAudio(state))return true;
  if(state?.experimental===true)return state?.capabilities?.mp3Prepare===true||state?.capabilities?.originalImport===true||state?.capabilities?.mediaPrepare===true;
  if(state?.capabilities&&Object.hasOwn(state.capabilities,'mp3Prepare'))return state.capabilities.mp3Prepare===true;
  return true; // Existing Python server predates capability flags.
}
function vfCanPrepare(m){
 return m.available===true||(!m.installed&&m.engineReady!==false&&m.memoryReady!==false&&m.diskReady!==false&&globalThis.VFModelSetup?.can?.(m.id)===true)
}
function vfModelReady(m){
  if(vfCanPrepare(m))return true;
  return !!globalThis.VFModelSetup?.offer?.(m.id);
}
function vfLazyAudio(state){return (state?.separationProfiles||[]).some(m=>!m.available&&vfCanPrepare(m))}
async function vfRequireModel(id){
 const selected=(id.startsWith('studio-')?data.studioProfiles:data.separationProfiles)?.find(p=>p.id===id);
 if(selected?.available)return;
 if(selected&&!vfModelReady(selected)&&globalThis.VFModelSetup?.problem){
   throw Error(selected.memoryReady===false?'Memoria insufficiente. Chiudi altre applicazioni e riprova.':globalThis.VFModelSetup.problem(id)||vfProfileIssue(selected));
 }
 if(!selected||!vfModelReady(selected))throw Error(tr('Scegli un modello disponibile'));
 const setup=globalThis.VFModelSetup;
 await (setup.request?setup.request(id):setup.ensure(id));
 const latest=await api('/api/state',{cache:'no-store'});
 const ready=(id.startsWith('studio-')?latest.studioProfiles:latest.separationProfiles)?.find(m=>m.id===id);
 if(!ready?.available)throw Error(ready?.reason||'Modello non pronto. Apri Modelli e controlla i requisiti.');
 data.separationProfiles=latest.separationProfiles;
 data.studioProfiles=latest.studioProfiles;
}
function mp3OriginalImportAvailable(state){return state?.experimental===true&&state?.capabilities?.originalImport===true}
function mp3ImportOriginalOnly(state){
  return mp3OriginalImportAvailable(state)
    && ($('#mp3-model')?.value==='original' || (state.capabilities.mp3Prepare!==true&&!vfLazyAudio(state)));
}
function vfProfileIssue(model){return model.engineReady===false?'motore assente':model.memoryReady===false?'RAM insufficiente':model.diskReady===false?'spazio insufficiente':model.installed?'verifica in Modelli':model.id==='scnet_int8'?'controlla Modelli':'da installare'}
// Completa adds a pass to an accepted job. The separation engine still gets a real profile.
function vfPreparationModelId(value){
  if(value!=='complete')return value;
  return data.capabilities?.completeScan===true?'cpu5':'';
}
function renderPreparationModel(id,hidden=false,allowOriginal=false){
  const picker=$(`#${id}`),label=$(`#${id}-choice`);
  const known=data.separationProfiles||[];
  const profiles=known.filter(vfCanPrepare);
  const options=known;
  if(picker){
    const previous=picker.dataset.selectedProfile;
    picker.innerHTML=options.map(model=>{
      const extended=model.id==='cpu5'&&data.capabilities?.completeScan===true;
      const name=extended?tr('Classica · 5 tracce'):({cpu6:'Demucs · 6 tracce',cpu5:'Specialisti · 5 tracce',scnet_int8:'SCNet · 4 tracce'})[model.id]||model.id;
      const ready=vfCanPrepare(model);
      const suffix=model.available?'':' · '+(ready?'scarica al primo uso':vfProfileIssue(model));
      const option=(value,title)=>`<option value="${esc(value)}"${ready?'':' disabled'}>${esc(title+suffix)}</option>`;
      return option(model.id,name)+(extended?option('complete',tr('Completa · 5 tracce + strumenti')):'');
    }).join('');
    if(allowOriginal)picker.innerHTML+='<option value="original">'+esc(tr('Originale'))+'</option>';
    if(allowOriginal && (previous==='original'||(!profiles.length&&previous!=='complete')))picker.value='original';
    else if(previous&&previous!=='original')picker.value=profiles.some(profile=>profile.id===vfPreparationModelId(previous))?previous:'';
    else if(data.capabilities?.completeScan===true&&profiles.some(profile=>profile.id==='cpu5'))picker.value='cpu5';
    else if(profiles.some(profile=>profile.id==='scnet_int8'))picker.value='scnet_int8';
    picker.disabled=!profiles.length&&!allowOriginal;
  }
  if(label)label.hidden=hidden||!options.length||(id==='youtube-direct-model'&&!profiles.length);
  if(label?.parentElement){
    const helpId=id+'-help';
    let hint=$('#'+helpId);
    if(!hint){hint=document.createElement('small');hint.id=helpId;hint.className='vfProfileHint';label.after(hint)}
    const selected=known.find(p=>p.id===vfPreparationModelId(picker?.value));
    hint.hidden=hidden||!selected;
    hint.textContent=!selected?'':selected.available?tr('Modello pronto'):
      vfCanPrepare(selected)?tr('Scarica al primo uso'):tr(vfProfileIssue(selected));
    if(picker)picker.setAttribute?.('aria-describedby',helpId);
    if(label.firstChild?.nodeType===3)label.firstChild.textContent=tr('Modello di separazione');
  }
  return profiles.length;
}
function vfVideoChoice(){
  try{return localStorage.getItem('vf-video-action-v2')==='1'}catch{return false}
}
function renderYoutubeDirect(){
  const form=$('#youtube-direct');
  if(!form)return;
  form.hidden=data.capabilities?.youtubeDirect!==true;
  if(form.hidden)return;
  const ready=renderPreparationModel('youtube-direct-model');
  const consent=vfVideoChoice(),run=$('#youtube-direct-prepare');
  $('#web-consent').hidden=consent&&!!ready;
  $('#web-consent').textContent=consent?'Apri Modelli':'Autorizza in Modelli';
  const chosen=[...form.querySelectorAll('.youtube-result')].filter(row=>youtubeChoices.get(row)).length;
  run.textContent=chosen>1?'Separa ('+chosen+')':'Separa';
  $('#youtube-direct-submit').disabled=Boolean(youtubeSearch)||youtubeSubmitting;
  run.disabled=!ready||!consent||!chosen||youtubeSubmitting||Boolean(youtubeSearch);
  $('#youtube-direct-input').readOnly=youtubeSubmitting;
  const status=$('#youtube-direct-prepare-status');
  if(!ready&&!status.textContent)status.textContent=tr('Nessun modello disponibile');
  else if(ready&&status.textContent===tr('Nessun modello disponibile'))status.textContent='';
}

function youtubeSongNames(video, input){
  const split=value=>value.match(/^(.+?)\s+[-–—]\s+(.+)$/)?.slice(1)||[];
  const [inputArtist,inputTitle]=split(input);
  const [videoArtist,videoTitle]=split(video.title||'');
  const artist=inputArtist||videoArtist||(video.author||'').replace(/\s+-\s+Topic$/i,'');
  const title=inputTitle||videoTitle||video.title||input;
  return [artist,title].map((value,index)=>Array.from(value.replace(/[<>/\\|]/g,' ').replace(/\s+/g,' ').trim())
    .slice(0,index===0?100:150).join(''));
}

function addYoutubeChoice(group,videos,{input='',select=false}={}){
  const row=document.createElement('div');
  row.className='youtube-result';
  const name=`youtube-version-${++youtubeChoiceSequence}`;
  const options=videos.map((video,index)=>{
    const id=String(video.videoId||video.youtubeUrl?.match(/^https:\/\/www\.youtube\.com\/watch\?v=([\w-]{11})$/)?.[1]||'');
    const playable=/^[a-zA-Z0-9_-]{11}$/.test(id);
    const label=video.title||id||video.youtubeUrl;
    const time=video.durationSeconds?duration(video.durationSeconds):'';
    const details=[video.author,time].filter(Boolean).join(' · ');
    const thumbnail=playable?`<button type="button" class="source-thumb" data-preview-source="${id}" aria-expanded="false" aria-label="${esc(tr('Anteprima video'))}: ${esc(label)}"><img src="https://i.ytimg.com/vi/${id}/mqdefault.jpg" alt="" loading="lazy"><span aria-hidden="true">▶</span></button>`:'';
    const open=playable?`<a href="https://www.youtube.com/watch?v=${id}" target="_blank" rel="noopener noreferrer">${esc(tr('Apri su YouTube'))}</a>`:'';
    return `<div class="source-option youtube-option">${thumbnail}
      <label class="source-info"><input type="radio" name="${name}" value="${index}"${select&&index===0?' checked':''}>
        <span><strong>${esc(label)}</strong>${details?`<small>${esc(details)}</small>`:''}</span>
      </label>${open}<div class="source-video" hidden></div></div>`;
  }).join('');
  row.innerHTML=`<fieldset class="youtube-result-source"><legend>${esc(tr('Versione YouTube'))}</legend>
    ${options}<label class="youtube-skip"><input type="radio" name="${name}" value=""${select?'':' checked'}> ${esc(tr('Salta il brano'))}</label></fieldset>
    <label class="youtube-result-artist" hidden>${esc(tr('Artista'))}<input type="text" class="youtube-artist" maxlength="100"></label>
    <label class="youtube-result-title" hidden>${esc(tr('Titolo'))}<input type="text" class="youtube-title" maxlength="150"></label>`;
  const artist=row.querySelector('.youtube-artist'),title=row.querySelector('.youtube-title');
  function choose(){
    const choice=row.querySelector('input[type="radio"]:checked').value;
    const video=choice===''?null:videos[Number(choice)];
    artist.parentElement.hidden=title.parentElement.hidden=!video;
    if(video){[artist.value,title.value]=youtubeSongNames(video,input)}
    for(const option of row.querySelectorAll('.youtube-option'))option.classList.toggle('picked',option.querySelector('input').checked);
    youtubeChoices.set(row,video||null);
    if(row.isConnected)$('#youtube-direct-prepare-status').textContent='';
  }
  for(const image of row.querySelectorAll('img'))image.onerror=()=>{image.hidden=true};
  row.querySelector('fieldset').addEventListener('change',()=>{choose();renderYoutubeDirect()});
  choose();
  group.append(row);
}

function clearYoutubePreview(){
  youtubeSearch?.abort();
  youtubeSearch=null;
  $('#youtube-direct-results').replaceChildren();
  $('#youtube-direct-status').textContent='';
  $('#youtube-direct-prepare-status').textContent='';
  $('#youtube-direct-actions').hidden=true;

}

async function previewYoutubeDirect(event){
  event.preventDefault();
  if(youtubeSearch||youtubeSubmitting||data.capabilities?.youtubeDirect!==true)return;
  clearYoutubePreview();
  const lines=$('#youtube-direct-input').value.split(/\r?\n/).map(line=>line.trim()).filter(Boolean);
  const status=$('#youtube-direct-status');
  if(!lines.length||lines.length>50){status.textContent=tr('Inserisci da 1 a 50 righe.');return}
  const results=$('#youtube-direct-results');
  const controller=new AbortController();
  youtubeSearch=controller;
  renderYoutubeDirect();
  status.textContent=tr('Cerco su YouTube…');
  const groups=lines.map(line=>{
    const group=document.createElement('section'), heading=document.createElement('h4');
    group.className='youtube-result-group';
    heading.textContent=line;
    group.append(heading);
    results.append(group);
    return {group,heading,line};
  });
  let next=0;
  async function find(){
    while(!controller.signal.aborted&&next<groups.length){
      const {group,heading,line}=groups[next++];
      try{
        const result=await api('/api/youtube/preview',{method:'POST',
          body:JSON.stringify({input:line}),signal:controller.signal});
        if(controller.signal.aborted)return;
        const playlist=result.playlist,videos=playlist?.videos||result.videos||[];
        if(playlist?.title)heading.textContent=playlist.title;
        if(!videos.length||playlist?.truncated){
          const notice=document.createElement('p');
          notice.textContent=tr(!videos.length?'Nessun video trovato.':'La playlist è più lunga dei risultati mostrati.');
          group.append(notice);
        }
        if(playlist)for(const video of videos)addYoutubeChoice(group,[video],{select:true});
        else if(videos.length)addYoutubeChoice(group,videos,{input:result.label||'',select:result.kind==='video'});
      }catch(error){
        if(controller.signal.aborted)return;
        const notice=document.createElement('p');
        notice.textContent=tr(error.message);
        group.append(notice);
      }
    }
  }
  await Promise.all([find(),find()]);
  if(controller.signal.aborted)return;
  youtubeSearch=null;
  status.textContent='';
  $('#youtube-direct-actions').hidden=!results.querySelector('.youtube-result');
  results.scrollTop=0;
  renderYoutubeDirect();
}

async function submitYoutubeDirect(){
  if(youtubeSubmitting||youtubeSearch||data.capabilities?.youtubeDirect!==true)return;
  const authorizedSource=vfVideoChoice();
  if(!authorizedSource){renderYoutubeDirect();return}
  const requested=$('#youtube-direct-model').value;
  const modelId=vfPreparationModelId(requested);
  if(!(data.separationProfiles||[]).some(profile=>profile.id===modelId&&vfCanPrepare(profile)))return;
  const status=$('#youtube-direct-prepare-status');
  const items=[];
  for(const row of $('#youtube-direct-results').querySelectorAll('.youtube-result')){
    const video=youtubeChoices.get(row);
    if(!video)continue;
    const artist=row.querySelector('.youtube-artist'),title=row.querySelector('.youtube-title');
    const missing=[artist,title].find(field=>!field.value.trim());
    if(missing){status.textContent=tr('Completa artista e titolo per i brani selezionati.');missing.focus();return}
    items.push({url:video.youtubeUrl,artist:artist.value.trim(),title:title.value.trim()});
  }
  if(!items.length||items.length>50){status.textContent=tr('Scegli da 1 a 50 brani da preparare');return}
  youtubeSubmitting=true;renderYoutubeDirect();status.textContent=tr('Caricamento…');
  try{
    await vfRequireModel(modelId);
    const result=await api('/api/jobs/youtube',{method:'POST',body:JSON.stringify({items,
      modelId,authorizedSource})});
    if(requested==='complete'&&result.jobs.length)vfQueueCompleteImports(result.jobs.map(job=>job.id));
    $('#youtube-direct-input').value='';
    clearYoutubePreview();
    $('#youtube-direct-status').textContent=[
      `${tr('In coda')}: ${result.jobs.length}`,
      result.skipped?`${tr('Già in preparazione o ripetuti')}: ${result.skipped}`:''
    ].filter(Boolean).join(' · ');
    try{await refresh()}catch{}
  }catch(error){status.textContent=tr(error.message)}
  finally{youtubeSubmitting=false;renderYoutubeDirect()}
}
const localMediaTypes={mp4:'video/mp4',m4a:'audio/mp4',webm:'video/webm'};
function renderMp3Availability(){
  const button=$('#upload-mp3'),status=$('#mp3-status');if(!button||!status)return;
  const available=mp3PreparationAvailable(data);

  const file=$('#mp3-file'),supportsMedia=(data.capabilities?.mediaPrepare===true||vfLazyAudio(data));
  const selectedFormat=file?.files?.[0]?.name.split('.').at(-1).toLowerCase();
  const selectedMedia=supportsMedia&&Object.hasOwn(localMediaTypes,selectedFormat);
  if(file)file.accept=supportsMedia?'.mp3,.mp4,.m4a,.webm':'.mp3,audio/mpeg';
  const caption=$('#local-media-label');
  if(caption)caption.textContent=tr(supportsMedia?'File audio o video':'File audio');
  const label=$('#local-media-formats');
  if(label)label.textContent=supportsMedia?'MP3, MP4, M4A, WebM':'MP3';
  renderPreparationModel('mp3-model',false,!selectedMedia&&mp3OriginalImportAvailable(data));
  button.disabled=mp3UploadInFlight||!available;
  button.textContent=mp3UploadInFlight?(selectedMedia?tr('Caricamento…'):tr('Carico il MP3…')):
    !selectedMedia&&mp3ImportOriginalOnly(data)?tr('Aggiungi alla libreria'):tr('Separa in tracce e salva');
  const help=$('#mp3-import-help');
  if(help)help.textContent=!selectedMedia&&mp3ImportOriginalOnly(data)?
    tr('Il brano entra nella libreria con l’audio originale. Potrai separare le tracce quando un modello sarà disponibile.'):
    tr('Il brano comparirà qui dopo la separazione. Puoi continuare a usare l’app.');
  status.textContent=available?mp3UploadMessage:tr('Preparazione MP3 non disponibile in questa versione.');
}
// Keep outstanding field errors visible while the user corrects a different field.
function checkLocalSongFields(focusFirst=false){
  const alert=$('#mp3-status');
  const input=$('#mp3-file'),file=input?.files?.[0];
  const format=file?.name.split('.').at(-1).toLowerCase();
  const valid=file?.name.includes('.')&&(format==='mp3'||
    ((data.capabilities?.mediaPrepare===true||vfLazyAudio(data))&&Object.hasOwn(localMediaTypes,format)));
  const fields=[
    [input,valid,!file?tr('Scegli un file'):tr('Formato non supportato')],
    [$('#mp3-artist'),$('#mp3-artist')?.value.trim(),tr('Artista')],
    [$('#mp3-title'),$('#mp3-title')?.value.trim(),tr('Titolo')]
  ];
  const missing=fields.filter(([,ok])=>!ok);
  if(!missing.length&&!alert?.classList?.contains('invalid-input'))return true;
  for(const [el,ok] of fields){
    if(!el)continue;
    if(ok){
      el.removeAttribute('aria-invalid');
      el.removeAttribute('aria-describedby');
    }else{
      el.setAttribute('aria-invalid','true');
      el.setAttribute('aria-describedby','mp3-status');
    }
    el.oninput=missing.length?()=>checkLocalSongFields():null;
  }
  if(missing.length){
    const labels=missing.map(([,ok,name])=>name);
    mp3UploadMessage=tr('Controlla i campi')+' · '+labels.join(', ');
    alert.classList.add('invalid-input');
    if(focusFirst)missing[0][0]?.focus();
  }else{
    alert.classList.remove('invalid-input');
    mp3UploadMessage='';
  }
  alert.textContent=mp3UploadMessage;
  return !missing.length;
}
function chooseLocalSong(){
  const input=$('#mp3-file'),file=input.files?.[0], title=$('#mp3-title');
  if(file&&title&&(!title.value.trim()||title.value===title.dataset.suggested)){
    const name=file.name.replace(/\.(mp3|mp4|m4a|webm)$/i,'').replace(/_+/g,' ').trim();
    if(name&&name!==file.name)title.value=title.dataset.suggested=name.slice(0,150);
  }
  if($('#mp3-status').classList.contains('invalid-input'))checkLocalSongFields();
  else mp3UploadMessage='';
  renderMp3Availability();
}
async function uploadMp3(){
  if(mp3UploadInFlight||!mp3PreparationAvailable(data)){renderMp3Availability();return}
  const file=$('#mp3-file')?.files?.[0],artist=$('#mp3-artist')?.value.trim(),title=$('#mp3-title')?.value.trim();
  const format=file?.name.split('.').at(-1).toLowerCase();
  const media=(data.capabilities?.mediaPrepare===true||vfLazyAudio(data))&&Object.hasOwn(localMediaTypes,format);
  if(!checkLocalSongFields(true))return;
  mp3UploadInFlight=true;mp3UploadMessage='';renderMp3Availability();
  try{
    const originalImport=!media&&mp3ImportOriginalOnly(data);
    const endpoint=media?'/api/local-media':originalImport?'/api/portable-original':'/api/mp3';
    const picker=$('#mp3-model'),requested=picker?.value;
    if(picker?.dataset.selectedProfile==='complete'&&(requested!=='complete'||originalImport))throw Error(tr('Scegli un modello disponibile'));
    const model=vfPreparationModelId(requested);
    if(!originalImport&&data.separationProfiles?.length)await vfRequireModel(model);
    const url=`${endpoint}?artist=${encodeURIComponent(artist)}&title=${encodeURIComponent(title)}${media?`&format=${format}`:''}${!originalImport&&model?`&model=${encodeURIComponent(model)}`:''}`;
    const response=await fetch(url,{method:'POST',headers:{'Content-Type':media?localMediaTypes[format]:'audio/mpeg'},body:file});
    const body=await response.json(),failure=tr(media?'Operazione non riuscita':'MP3 non caricato');
    if(!response.ok||typeof body?.id!=='string'||!body.id)throw Error(body?.error||failure);
    if(!originalImport&&requested==='complete')vfQueueCompleteImports([body.id]);
    mp3UploadMessage=originalImport?tr('Brano aggiunto alla libreria. Audio originale, tracce non separate.'):
      tr(media?'Preparazione audio avviata. Puoi continuare a comporre la scaletta.':'MP3 ricevuto. Controlla lo stato di preparazione.');
    // Upload was accepted even if the later refresh fails; do not invite a duplicate upload.
    try{await refresh();if(originalImport)queueBeatPreparation([body.id])}catch{}showToast(mp3UploadMessage);
  }catch(error){mp3UploadMessage=error?.message||tr('MP3 non caricato');throw error}
  finally{mp3UploadInFlight=false;renderMp3Availability()}
}
const setlistFacts=new Map();
let loadingSetlistFacts=false;
function setlistLyricsState(song){
  if(!song)return 'Stato testo sconosciuto';
  if(parseLrc(song.lrc||song.lrcText||'').length)return 'Testo sincronizzato';
  if(hasLyricsContent(song.chordProText)||hasLyricsContent(song.lyrics))return 'Solo testo';
  return 'Testo assente';
}
function showSetlistFacts(element,id){
  const song=songById(id),info=setlistFacts.get(id);
  const text=info?.text||(id.startsWith('p_')?setlistLyricsState(song):null);
  const length=Number.isFinite(song?.duration)&&song.duration>0?duration(song.duration):'—:—';
  const tempo=Number.isFinite(info?.bpm)?Intl.NumberFormat(document.documentElement.lang,{maximumFractionDigits:1}).format(info.bpm):'—';
  element.textContent=[length,tempo==='—'?null:tempo+' BPM',text?tr(text):null].filter(Boolean).join(' · ');
}
function updateSetlistFacts(id){
  document.querySelectorAll('#setlist-items [data-song-id]').forEach(row=>{
    if(row.dataset.songId===id)showSetlistFacts(row.querySelector('.setlist-facts'),id);
  });
}
async function loadSetlistFacts(){
  if(loadingSetlistFacts||view!=='scalette')return;
  loadingSetlistFacts=true;
  try{
    while(view==='scalette'){
      const id=currentSetlist()?.songIds.find(id=>!id.startsWith('p_')&&!setlistFacts.has(id));
      if(!id)break;
      const info={text:'Stato testo sconosciuto',bpm:null};
      setlistFacts.set(id,info);
      const [song,beat]=await Promise.allSettled([
        api('/api/song?id='+encodeURIComponent(id)),
        Object.hasOwn(data.capabilities||{},'beatMap')?api(beatMapUrl(id)):null
      ]);
      if(song.status==='fulfilled')info.text=setlistLyricsState(song.value);
      if(beat.status==='fulfilled'&&beat.value?.status==='ready')info.bpm=beat.value.map?.bpm;
      if(view==='scalette'&&setlistFacts.get(id)===info)updateSetlistFacts(id);
    }
  }finally{loadingSetlistFacts=false}
}
function renderSetlists(){
  const list=currentSetlist();
  $('#saved-setlist-count').textContent=`(${data.setlists.length})`;
  $('#saved-setlist-list').innerHTML=data.setlists.map(item=>`<button type="button" class="saved-setlist ${item.id===selectedId?'selected':''}" data-select-setlist="${esc(item.id)}" aria-pressed="${item.id===selectedId}"><strong>${esc(item.title)}</strong><small>${item.songIds.length} ${esc(tr(item.songIds.length===1?'brano':'brani'))}</small></button>`).join('');
  $('#setlist-picker').innerHTML=data.setlists.map(item=>`<option value="${esc(item.id)}" ${item.id===selectedId?'selected':''}>${esc(item.title)}</option>`).join('')+`<option value="__delete__">${esc(tr('Elimina questa scaletta…'))}</option>`;
  if(!$('#setlist-sheet')?.open)$('#setlist-name').value=list?.title||'';
  $('#setlist-edit').disabled=!list;
  const missing=pendingIds(list);
  $('#setlist-prepare-missing').hidden=!missing.length;
  const total=list?.songIds.length||0, ready=list?.songIds.filter(id=>!setlistAudioIssue(id)).length||0;
  const stats=listAudioFacts((list?.songIds||[]).map(id=>songById(id)));
  const summary=$('#setlist-properties');
  summary.hidden=!list;
  summary.querySelector('[data-prop="count"]').textContent=String(total);
  summary.querySelector('[data-prop="ready"]').textContent=ready+'/'+total;
  summary.querySelector('[data-prop="duration"]').textContent=stats.measured?duration(stats.totalSeconds):'—';
  $('#setlist-total').textContent=tr('salvataggio automatico');
  $('#open-live').disabled=!list?.songIds.length;
  $('#setlist-items').innerHTML=list?.songIds.length?list.songIds.map((id,index)=>{const song=songById(id),pending=id.startsWith('p_'),base=settingsFor(list,index).base;return `<div class="setlist-item"><span class="index">${String(index+1).padStart(2,'0')}</span><div class="name"><strong>${esc(song?.title||'Brano assente')}</strong><small>${esc(song?.artist||'')}${pending?' · Da preparare':''}</small></div><div class="item-actions"><button type="button" class="base-pill ${base?'':'off'}" aria-label="Base ${base?'attiva':'spenta'} per ${esc(song?.title)}" data-base="${index}">Base ${base?'on':'off'}</button><button type="button" title="Sposta su" aria-label="Sposta ${esc(song?.title)} su" data-move="${index}:up" ${index===0?'disabled':''}>↑</button><button type="button" title="Sposta giù" aria-label="Sposta ${esc(song?.title)} giù" data-move="${index}:down" ${index===list.songIds.length-1?'disabled':''}>↓</button><button type="button" title="Rimuovi" aria-label="Rimuovi ${esc(song?.title)}" data-remove="${index}">×</button></div></div>`}).join(''):'<div class="empty-list">La scaletta è vuota.<br>Aggiungi un brano dalla Libreria.</div>';
  if(list?.songIds.length){
    document.querySelectorAll('#setlist-items .setlist-item').forEach((row,index)=>{
      const id=list.songIds[index],song=songById(id),base=settingsFor(list,index).base;
      const issue=setlistAudioIssue(id);
      row.dataset.songId=id;
      row.classList.toggle('missing-audio',Boolean(issue));
      row.querySelector('.name small').textContent=[song?.artist,issue?tr(issue):''].filter(Boolean).join(' · ');
      const facts=document.createElement('small');
      facts.className='setlist-facts';
      row.querySelector('.name').append(facts);
      const name=row.querySelector('.name');
      name.tabIndex=0;name.setAttribute('role','button');name.setAttribute('aria-haspopup','dialog');
      name.title=[song?.title,song?.artist].filter(Boolean).join(' · ');
      const info=document.createElement('button');
      info.type='button';info.textContent='⋯';info.setAttribute('aria-label',tr('Opzioni')+' · '+name.title);
      row.querySelector('.item-actions').append(info);
      info.onclick=name.onclick=()=>{
        const dlg=document.createElement('dialog');dlg.id='vfSongInfo';
        dlg.setAttribute('aria-label',name.title||tr('Opzioni'));
        for(const field of name.children){
          if(!field.textContent)continue;
          const line=document.createElement(field.tagName==='STRONG'?'h3':'p');
          line.textContent=field.textContent;dlg.append(line);
        }
        const bar=document.createElement('footer');dlg.append(bar);
        for(const action of row.querySelectorAll('[data-move],[data-remove]')){
          const item=document.createElement('button');item.type='button';item.disabled=action.disabled;
          item.textContent=action.title;item.onclick=()=>{dlg.close();action.click()};bar.append(item);
        }
        const done=document.createElement('button');done.textContent=tr('Chiudi');
        done.onclick=()=>dlg.close();bar.append(done);dlg.onclose=()=>dlg.remove();
        document.body.append(dlg);dlg.showModal();done.focus();
      };
      name.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();name.click()}};

      showSetlistFacts(facts,id);
      const enabled=settingsFor(list,index).click.enabled;
      const metronome=document.createElement('button');
      metronome.type='button';metronome.className='base-pill'+(enabled?'':' off');
      metronome.dataset.metronome=String(index);metronome.textContent='Click '+(enabled?'on':'off');
      metronome.setAttribute('aria-pressed',String(enabled));
      metronome.setAttribute('aria-label','Metronomo per '+(song?.title||'brano'));
      const baseButton=row.querySelector('[data-base]');
      baseButton.after(metronome);baseButton.setAttribute('aria-pressed',String(base));baseButton.textContent=`${tr('Base')} ${base?'on':'off'}`;
      baseButton.setAttribute('aria-label',`${tr('Base')} ${tr(base?'attiva':'spenta')} ${tr('per')} ${song?.title||''}`);
      for(const [selector,key,direction] of [['[data-move$=":up"]','Sposta su','su'],['[data-move$=":down"]','Sposta giù','giù'],['[data-remove]','Rimuovi','']]){
        const button=row.querySelector(selector);button.title=tr(key);button.setAttribute('aria-label',`${tr(key)} ${song?.title||''}`);
      }
    });
  }else{
    const empty=$('#setlist-items .empty-list');empty.firstChild.nodeValue=tr('La scaletta è vuota.');empty.lastChild.nodeValue=tr('Aggiungi un brano dalla Libreria.');
  }
  void loadSetlistFacts();
  document.querySelectorAll('#setlist-items .setlist-item').forEach((row,index)=>{const setting=settingsFor(list,index);if(!setting.base||setting.speed!==1||setting.key||setting.click.enabled){const note=document.createElement('small');note.className='setlist-setting';note.textContent=[!setting.base?tr('Senza base'):null,setting.speed!==1?`${Math.round(setting.speed*100)}%`:null,setting.key?`${setting.key>0?'+':''}${setting.key} ${tr('semitoni')}`:null,setting.click.enabled?`Click ${setting.click.bpm} BPM`:null].filter(Boolean).join(' · ');row.querySelector('.name').append(note)}});
  $('#add-search').value=addFilter;
  const filtered=data.library.filter(song=>`${song.title} ${song.artist}`.toLocaleLowerCase().includes(addFilter.toLocaleLowerCase()));
  const occurrences=new Map();
  for(const sid of list?.songIds||[])occurrences.set(sid,(occurrences.get(sid)||0)+1);
  $('#add-list').innerHTML=filtered.map(song=>`<div class="add-row"><div><strong>${esc(song.title)}</strong><small>${esc(song.artist)}${song.available===false?' · '+esc(tr('File audio mancante')):''}</small>${occurrences.has(song.id)?'<small class="listed">'+esc(tr('In scaletta'))+' × '+occurrences.get(song.id)+'</small>':''}</div><button type="button" data-add="${song.id}" aria-label="${esc(tr('Aggiungi'))} ${esc(song.title)}" ${song.available===false?'disabled':''}>${esc(tr('Aggiungi +'))}</button></div>`).join('')||`<p class="empty-list">${esc(tr('Nessun brano trovato.'))}</p>`;
}
async function saveSetlist(list,report=false){
  if(list?.livePreview||(list?.songs instanceof Map&&list.id==='vf-file'))return list;
  clearTimeout(saveTimer);
  saveTimer=null;
  $('#save-state').textContent=tr('Salvataggio…');
  $('#save-state').dataset.state='saving';
  try{
    const body=JSON.stringify({id:list.id,title:list.title,songIds:list.songIds,settings:allSettings(list)});
    saveQueue=saveQueue.catch(()=>{}).then(()=>api('/api/setlists',{method:'POST',body}));
    const saved=await saveQueue;
    const index=data.setlists.findIndex(item=>item.id===saved.id);
    if(index>=0)data.setlists[index]=saved;else data.setlists.push(saved);
    if(!list.id)selectedId=saved.id;
    $('#save-state').textContent=tr('Salvata');
    $('#save-state').dataset.state='saved';
    return saved;
  }catch(error){
    $('#save-state').textContent=tr('Da salvare');
    $('#save-state').dataset.state='unsaved';
    if(report)throw error;
    showToast(error.message)
  }
}
function scheduleLiveMixSave(){
  if(vfOpenFile||livePreviewList)return;
  const list=currentSetlist(),settings=liveSettings;
  if(!list)return;
  clearTimeout(mixTimer);
  mixTimer=setTimeout(()=>{
    mixTimer=null;
    void saveSetlist({...list,settings});
  },350);
}
async function flushLiveMix(){
  if(mixTimer!==null){
    clearTimeout(mixTimer);mixTimer=null;
    const list=currentSetlist();
    if(list)await saveSetlist({...list,settings:liveSettings});
  }
  await saveQueue.catch(()=>{});
}
async function addSong(id,destination=selectedId,name=''){
  if(saveTimer&&currentSetlist())await saveSetlist(currentSetlist(),true);
  await saveQueue.catch(()=>{});
  const found=data.setlists.find(x=>x.id===destination);
  if(destination&&!found)throw Error(tr('Seleziona di nuovo la scaletta'));
  let list=found||{id:null,title:name||tr('Nuova scaletta'),songIds:[]};
  list={...list,settings:[...allSettings(list),{base:true,speed:1,key:0,levels:defaultLevels(id),click:{enabled:false,volume:35,bpm:120,offset:0,auto:true}}],songIds:[...list.songIds,id]};
  const saved=await saveSetlist(list,true);
  selectedId=data.selectedSetlist=saved.id;
  showToast(tr('Brano aggiunto alla scaletta')+' · '+saved.title);
  if(view==='scalette')renderSetlists();
  if(view==='prepara')renderPrepareSidebar();
  return saved;
}
function changeSetlist(order,settings){const list=currentSetlist();if(!list)return;const next={...list,songIds:order,settings};saveSetlist(next);data.setlists=data.setlists.map(item=>item.id===list.id?next:item);renderSetlists()}
async function openLiveForSong(songId,mode='a',bpm=null,position=0,options={}){
  const song=songById(songId);
  if(!song||song.available===false||song.textOnly)return showToast(tr('File audio mancante'));
  const current=currentSetlist();
  const index=current?.songIds.indexOf(songId)??-1;
  const source=index>=0?current:{songIds:[songId],title:song.title};
  const list={...source,id:'live-preview',livePreview:true,title:tr('Prova')+' · '+source.title};
  await navigate('live',{list,index:Math.max(index,0),mode,bpm,position,withoutBass:options.withoutBass===true,ready:options.ready===true});
  return livePreviewList===list?list:null;
}

async function openLive(list,request=null){
  cancelLiveTransition();
  cancelLiveTempo();
  $('#live-transition-status').textContent='';
  liveTempoBySlot.clear();
  liveBassLevels.clear();
  livePreviewList=list.livePreview?list:null;
  liveEntries=[...list.songIds];
  liveSettings=allSettings(list);
  liveIndex=request?.index??0;
  if(request && !request.selectionOnly){
    const setting=liveSettings[liveIndex];
    setting.base=true;
    setting.speed=1;
    if(request.withoutBass && setting.levels.bass>0){
      liveBassLevels.set(liveIndex,setting.levels.bass);
      setting.levels.bass=0;
    }
    setting.click={...setting.click,enabled:request.mode!=='original',continuous:true,auto:true,doubleTime:false,
      volume:request.mode==='original'?setting.click.volume:setting.click.volume||35};
  }
  await loadLiveSong(request);
  if(request?.mode==='b'&&view==='live'&&livePreviewList===list&&liveIndex===request.index&&!liveTempoBySlot.has(liveIndex)){
    await switchLiveTempo('b',request.bpm);
  }
  if(request?.position>.05 && view==='live' && livePreviewList===list && liveIndex===request.index &&
     mixer?.engine && !mixer.playing && !mixer.loading && !liveTempoPending){
    const time=liveClockPosition(request.position,null,mixer.fixed);
    if(time < mixer.engine.duration-.25 && Math.abs(mixer.engine.currentPosition()-time)>.005)await mixer.seek(time/mixer.speed);
  }
}

// B is a different set of WAV files. Its beat clock is local to this rehearsal.
function fixedLiveClick(click,fixed){
  if(!fixed)return click;
  return {...click,auto:true,detected:true,bpm:fixed.bpm,offset:fixed.beats[0],doubleTime:false};
}
function liveClockPosition(seconds,from,to){
  const original=from?mapTempoPosition(seconds,from.outputTimes,from.inputTimes):seconds;
  return to?mapTempoPosition(original,to.inputTimes,to.outputTimes):original;
}
function validateTempoStems(result,bpm,song){
  const increasing=series=>Array.isArray(series)&&series.length>=2&&series.length<=100004&&
    series.every((value,i)=>Number.isFinite(value)&&value>=0&&(!i||value>series[i-1]));
  if(result?.status!=='ready'||result.bpm!==bpm||
    !Number.isInteger(result.frames)||result.frames<=0||!Number.isInteger(result.sampleRate)||result.sampleRate<=0||
    !Number.isFinite(result.duration)||Math.abs(result.duration-result.frames/result.sampleRate)>.001||
    !increasing(result.inputTimes)||!increasing(result.outputTimes)||!increasing(result.beats)||
    result.inputTimes.length!==result.outputTimes.length||
    Math.abs(result.inputTimes.at(-1)-song.duration)>1||
    Math.abs(result.outputTimes.at(-1)-result.duration)>.15||
    result.beats.at(-1)>result.duration+.001||
    result.beats.some((value,i)=>Math.abs(value-result.beats[0]-i*60/bpm)>2/result.sampleRate)||
    !song.tracks.every(track=>typeof result.tracks?.[track.id]==='string'&&/^\/[^\/\\]/.test(result.tracks[track.id]))||
    new Set(song.tracks.map(track=>result.tracks[track.id])).size!==song.tracks.length)
    throw Error(tr('Tracce LIVE non disponibili'));
  return result;
}
async function requestTempoStems(song,bpm,signal){
  let map=await api(beatMapUrl(song.id),{signal});
  for(let n=0;n<150&&['missing','pending'].includes(map.status);n++){
    if(signal.aborted)throw signal.reason;
    if(map.status==='missing'||map.busy){
      if(n>0)await new Promise(resolve=>setTimeout(resolve,400));
      map=await api('/api/beat-map',{method:'POST',body:JSON.stringify({songId:song.id}),signal});
    }
    else{
      await new Promise(resolve=>setTimeout(resolve,300));
      map=await api(beatMapUrl(song.id),{signal});
    }
  }
  // Library metadata can report whole seconds while the beat map uses exact samples.
  const beatMap=validatePreparedBeatMap(map,Number(song.duration)+(Number.isInteger(song.duration) ? .999 : 0));
  if(!beatMap)throw Error(tr('Click non disponibile'));
  const target=bpm??Math.round(beatMap.bpm);
  if(!Number.isInteger(target)||target<40||target>240)throw Error(tr('BPM non valido'));
  const progress=new AbortController();
  const report=async()=>{
    if(signal.aborted||progress.signal.aborted)return;
    try{
      const path='/api/tempo-live/status?songId='+encodeURIComponent(song.id)+'&bpm='+target;
      const state=await api(path,{signal:progress.signal});
      if(!signal.aborted&&!progress.signal.aborted&&state.status==='preparing'&&state.total>0){
        const track=song.tracks.find(track=>track.id===state.track);
        const label=track?.label?' · '+track.label:'';
        $('#live-tempo-status').textContent=tr('Preparo le tracce…')+' '+state.completed+' / '+state.total+label;
      }
    }catch{/* The POST reports preparation errors. Older servers have no progress endpoint. */}
    if(!progress.signal.aborted&&!signal.aborted)timer=setTimeout(report,1800);
  };
  if(signal.aborted)throw signal.reason;
  // The native renderer finishes a started cache entry even if we stop waiting.
  $('#live-tempo-cancel').textContent=tr('Lascia in background');
  let timer=setTimeout(report,1800);
  let response;
  try{
    response=await api('/api/tempo-live',{method:'POST',body:JSON.stringify({songId:song.id,bpm:target}),signal});
  }finally{
    clearTimeout(timer);
    progress.abort();
  }
  return validateTempoStems(response,target,song);
}
function cancelLiveTempo(){
  if(!liveTempoPending)return;
  liveTempoPending.abort();
  liveTempoPending=null;
  $('#live-tempo-status').textContent='';
}
async function switchLiveTempo(mode,bpm){
  const song=liveSong,slot=liveIndex,setting=liveSettings[slot];
  const before=liveTempoBySlot.get(slot);
  const old=mixer;
  if(!song||!setting?.base||view!=='live'||liveTransition||old?.loading||song.id!==liveEntries[slot])return;
  if(mode==='b'&&song.tracks.length>12){
    $('#live-tempo-status').textContent=tr('Questo lettore supporta fino a 12 tracce. Il brano resta disponibile in libreria.');
    return;
  }
  if(mode==='b'&&(!data.capabilities?.tempoLive||song.tracks.length<2)){
    $('#live-tempo-status').textContent=tr('Tracce LIVE non disponibili');
    return;
  }
  cancelLiveTempo();
  if((mode==='a'&&!before)||(mode==='b'&&before&&(bpm==null||before.bpm===bpm))){
    const click=setting.click;
    if(!click.enabled||!click.volume||!click.continuous||!click.auto||(!before&&!old?.beatMap)){
      setting.click={...click,enabled:true,volume:click.volume||35,auto:true,continuous:true,
        detected:!!old?.beatMap||!!before};
      old?.setClick(setting.click);
      renderLive();
      if(old&&!before&&!old.beatMap)await loadPreparedLiveBeatMap(old,true);
    }
    updateLiveTools();
    return;
  }
  const request=new AbortController();
  liveTempoPending=request;
  const alive=()=>liveTempoPending===request&&view==='live'&&liveSong===song&&slot===liveIndex;
  const status=$('#live-tempo-status');
  try{
    status.textContent=tr('Preparo le tracce…');
    $('#live-tempo-cancel').textContent=tr('Annulla');
    updateLiveTools();
    const fixed=mode==='b'?await requestTempoStems(song,bpm,request.signal):null;
    if(!alive()||old!==mixer)return;
    // Read the replacement WAV headers while the current transport still runs.
    const warm=old?.prepareWaves ? await old.prepareWaves(song,fixed,request.signal) : null;
    if(!alive()||old!==mixer)return;
    const resume=Boolean(old?.playing);
    const position=liveClockPosition(old?.engine?.currentPosition()??0,before,fixed);
    if(fixed){
      liveTempoBySlot.set(slot,fixed);
      const active=liveSettings[slot];
      active.click={...active.click,enabled:true,volume:active.click.volume||35,continuous:true};
    }else{
      liveTempoBySlot.delete(slot);
      const active=liveSettings[slot];
      active.click={...active.click,enabled:true,volume:active.click.volume||35,continuous:true,auto:true,detected:false,doubleTime:false};
    }
    // During the hand-off, a second click must not interrupt a seek or start another player.
    request.committing=true;
    status.textContent='';
    $('#live-tempo-cancel').hidden=true;
    playButton(false,true);
    await stopMixer();
    if(!alive())return;
    renderLive();
    await primeLiveAudio(position,warm);
    if(!alive()||!mixer?.engine)return;
    const current=mixer;
    if(position>.01 && !current.startedAtSource)await current.seek(position/current.speed);
    else current.tick();
    if(!alive()||mixer!==current)return;
    if(resume)await playLiveMixer();
    if(alive())status.textContent='';
  }catch(error){
    if(alive())status.textContent=error.message||tr('Tracce LIVE non disponibili');
  }finally{
    if(liveTempoPending===request){
      if(status.textContent.startsWith(tr('Preparo le tracce…')))status.textContent='';
      liveTempoPending=null;
      if(request.committing)playButton(Boolean(mixer?.playing),Boolean(mixer?.loading));
      updateLiveTools();
    }
  }
}
function setLiveTempoBusy(loading){
  const disabled=Boolean(liveTempoPending||liveTransition||loading);
  $('#live-mode-a').disabled=disabled;
  $('#live-mode-b').disabled=disabled;
  $('#live-fixed-bpm').disabled=disabled;
  $('#seek').disabled=Boolean(loading||liveTransition||!liveSettings[liveIndex]?.base);
}
function updateLiveTools(){
  const setting=liveSettings[liveIndex];
  const tools=$('#live-tools');
  if(!tools)return;
  tools.hidden=!setting?.base||!liveSong||liveSong.available===false||liveSong.textOnly;
  if(tools.hidden)return;
  const fixed=liveTempoBySlot.get(liveIndex);
  const tempo=$('#live-tempo-switch');
  tempo.hidden=!data.capabilities?.tempoLive||!data.capabilities?.beatMap||Boolean(vfOpenFile)||liveSong.tracks.length<2;
  $('#live-mode-a').setAttribute('aria-pressed',String(!fixed));
  $('#live-mode-b').setAttribute('aria-pressed',String(Boolean(fixed)));
  setLiveTempoBusy(mixer?.loading||liveTempoPending?.committing);
  $('#live-tempo-cancel').hidden=!liveTempoPending||liveTempoPending.committing;
  const input=$('#live-fixed-bpm');
  if(liveTempoPending?.committing)delete input.dataset.edited;
  if(fixed&&!input.dataset.edited&&(!liveTempoPending||liveTempoPending.committing))input.value=String(fixed.bpm);
  paintLiveTempoTarget();
  const active=setting.click.enabled&&setting.click.volume>0;
  $('#quick-click').setAttribute('aria-pressed',String(active));
  $('#quick-click').textContent=tr('Click')+' · '+(active?'ON':'OFF');
  const bass=$('#quick-bass');
  bass.hidden=!liveSong.tracks.some(track=>track.id==='bass');
  if(!bass.hidden){
    const audible=levelsFor(liveSong.id).bass>0;
    bass.setAttribute('aria-pressed',String(audible));
    bass.textContent=tr('Basso')+' · '+(audible?'ON':'OFF');
    bass.title=tr(audible?'Togli il basso':'Riattiva il basso');
  }
  $('#click-controls')?.classList.toggle('is-fixed',Boolean(fixed));
  $('.live-playback-menu .speed-control').hidden=Boolean(fixed);
  if(fixed)$('#click-beat-status').textContent=fixed.bpm+' BPM';
}
function toggleLiveBass(){
  const slider=$('#mix-bass');
  if(!slider||liveSong?.id!==liveEntries[liveIndex])return;
  const previous=Number(slider.value);
  if(previous>0)liveBassLevels.set(liveIndex,previous);
  slider.value=String(previous>0?0:liveBassLevels.get(liveIndex)||80);
  slider.dispatchEvent(new Event('input',{bubbles:true}));
}
let voicePlan=null,voiceInput=null;
function vocalRows(lines){
  const indices=[],phrases=[];
  lines.forEach((value,i)=>{
    const text=value.replace(/\[[^\]\n]{1,60}\]/g,'').trim();
    if(!/[\p{L}\p{N}]/u.test(text)||/^(?:\{[^{}]*\}|#.*)$/.test(text))return;
    indices.push(i);phrases.push(text);
  });
  return {indices,text:phrases.join('\n')};
}
function followVoice(status){
  const index=voicePlan?.indices[status.lineIndex];
  if(!Number.isInteger(index)||!Number.isInteger(status.lineIndex))return;
  highlightLyricLine(index);
  const position=lrcLines[index]?.time;
  if(Number.isFinite(position)&&liveSong?.duration>0)
    $('#seek').value=Math.min(1000,Math.round(1000*position/liveSong.duration));
  else $('#seek').value=Math.round(1000*index/Math.max(1,trackingLines.length-1));
}
async function releaseVoiceInput(input){
  if(!input||input.done)return;
  input.done=true;
  if(voiceInput===input)voiceInput=null;
  clearInterval(input.watch);
  input.abort.abort();
  if(input.node){input.node.port.onmessage=null;input.node.port.close();input.node.disconnect()}
  input.source?.disconnect();
  input.stream?.getTracks().forEach(track=>{track.onended=null;track.stop()});
  if(input.token)await api('/api/voice/command',{method:'POST',body:JSON.stringify({command:'hold',token:input.token})}).catch(()=>{});
}
async function startVoiceInput(context,current){
  if(!navigator.mediaDevices?.getUserMedia||!context.audioWorklet)throw Error('Microfono non disponibile');
  const plan=voicePlan;
  const input={abort:new AbortController(),done:false,queue:[],sequence:0};
  voiceInput=input;
  const valid=()=>!input.done&&voiceInput===input&&current()&&voicePlan===plan;
  const fail=()=>{
    if(!valid())return;
    voicePlaying=false;voiceReady=false;
    void releaseVoiceInput(input);
    mixer?.pause();playButton(false);micHint('Microfono disconnesso');
    $('#audio-prep-status').textContent=tr('Microfono in pausa.');
  };
  try{
    await context.audioWorklet.addModule('/vf-mic-worklet.js');
    if(!valid())return false;
    const stream=await navigator.mediaDevices.getUserMedia({video:false,audio:{channelCount:1,echoCancellation:false,noiseSuppression:false,autoGainControl:false}});
    if(!valid()){stream.getTracks().forEach(t=>t.stop());return false}
    input.stream=stream;
    const track=stream.getAudioTracks()[0];
    track.onended=fail;
    const lineIndex=Math.max(0,plan.indices.indexOf(activeLyric));
    const reply=await api('/api/voice/command',{method:'POST',body:JSON.stringify({command:'start',language:plan.language,text:plan.text,lineIndex})});
    if(!valid()){
      await api('/api/voice/command',{method:'POST',body:JSON.stringify({command:'hold',token:reply.token})}).catch(()=>{});
      return false;
    }
    if(!/^[a-f0-9]{32}$/.test(reply.token))throw Error('Motore vocale non disponibile');
    input.token=reply.token;
    const token=new TextEncoder().encode(input.token);
    input.source=context.createMediaStreamSource(stream);
    input.node=new AudioWorkletNode(context,'vf-voice-input',{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[1]});
    input.node.onprocessorerror=fail;
    let busy=false;
    async function pump(){
      if(busy)return;
      busy=true;
      try{
        while(valid()&&input.queue.length){
          // Catch up after a slow decoder frame without dropping samples.
          const blocks=input.queue.splice(0,2);
          const packet=new Uint8Array(36+blocks.reduce((bytes,b)=>bytes+b.byteLength,0));
          packet.set(token);new DataView(packet.buffer).setUint32(32,input.sequence++,true);
          let offset=36;
          for(const block of blocks){packet.set(new Uint8Array(block),offset);offset+=block.byteLength}
          const response=await fetch('/api/voice/pcm',{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:packet,signal:input.abort.signal});
          if(!response.ok)throw Error('PCM');
          const status=await response.json();
          if(!valid())return;
          input.last=performance.now();
          if(status.confidence>0)followVoice(status);
        }
      }catch{fail()}finally{busy=false}
    }
    input.node.port.onmessage=({data})=>{
      if(!valid())return;
      if(input.queue.length>=12){fail();return}
      input.queue.push(data);void pump();
    };
    input.last=performance.now();
    input.watch=setInterval(()=>{if(track.readyState!=='live'||performance.now()-input.last>3000)fail()},750);
    input.source.connect(input.node);input.node.connect(context.destination);
    return true;
  }catch(error){await releaseVoiceInput(input);throw error}
}
async function stopVoice(pause=false){
  const wasPlaying=voicePlaying;
  const local=voicePlan?.browserStream;
  voicePlaying=false;
  if(!pause){voiceReady=false;voicePlan=null}
  if(voiceInput)await releaseVoiceInput(voiceInput);
  if(voicePollTimer){clearInterval(voicePollTimer);voicePollTimer=null}
  if(wasPlaying&&!local)await api('/api/voice/command',{method:'POST',body:JSON.stringify({command:'hold'})}).catch(()=>showToast('Verifica che il microfono sia in pausa.'));
}
let voicePolling=false;
async function pollVoice(){
  if(!voicePlaying||voicePolling||view!=='live')return;
  const generation=voiceGeneration;
  voicePolling=true;
  try{
    const status=await api('/api/voice/status');
    if(generation!==voiceGeneration||!voicePlaying)return;
    if(!status.audioCapture){voiceReady=false;micHint(status.error||'Microfono disconnesso');voicePlaying=false;clearInterval(voicePollTimer);voicePollTimer=null;mixer?.pause();playButton(false);$('#audio-prep-status').textContent=status.error||tr('Microfono in pausa.');return}
    followVoice(status);
  }catch(error){if(generation!==voiceGeneration||!voicePlaying)return;voiceReady=false;micHint(error.message);void api('/api/voice/command',{method:'POST',body:JSON.stringify({command:'hold'})}).catch(()=>{});voicePlaying=false;clearInterval(voicePollTimer);voicePollTimer=null;mixer?.pause();playButton(false);$('#audio-prep-status').textContent=`${tr('Microfono fermato:')} ${error.message}`}
  finally{voicePolling=false}
}
function highlightLyricLine(index,pause=null){
  // Negative indices below -1 describe the gap following the given sung line.
  // This keeps blank LRC markers out of chord alignment and the microphone plan.
  const key=pause===null?index:-2-index;
  if(key===activeLyric||index<0||index>=trackingLines.length)return;
  activeLyric=key;
  $('#live-instrumental')?.remove();
  document.querySelectorAll('#lyrics-panel .lyric-line[data-line]').forEach(line=>{
    const i=Number(line.dataset.line);
    line.classList.toggle('active',i===key);
    line.classList.toggle('past',i<index||(i===index&&pause!==null));
    if(i===index&&pause){
      const cue=document.createElement('p');
      cue.id='live-instrumental';
      cue.className='lyric-line active';
      cue.dataset.line=String(key);
      cue.textContent='♫ '+tr(pause);
      line.after(cue);
    }
  });
  centerStageLine(true);
}
async function loadLiveSong(opening=null){
  cancelLiveTempo();
  $('#live-tempo-status').textContent='';
  $('#live-fixed-bpm').value='';
  delete $('#live-fixed-bpm').dataset.edited;
  $('.live-playback-menu').open=false;
  const generation=++liveLoadGeneration,id=liveEntries[liveIndex];
  ++voiceGeneration;
  // Show the requested row and clear stale text before waiting for local media.
  renderLiveSetlistWidget();
  if(liveSong?.id!==id){
    const picked=songById(id);
    $('#live-song-title').textContent=picked?.title||'';
    $('#live-artist').textContent=picked?.artist||'';
    $('#live-position').textContent=tr('Brano')+' '+(liveIndex+1)+' '+tr('di')+' '+liveEntries.length;
    $('#live-tools').hidden=true;
    $('#lyrics-panel').replaceChildren();
    const loadingStatus=$('#audio-prep-status');
    if(loadingStatus)loadingStatus.textContent=tr('Carico la base');
  }
  if(!liveTransition)playButton(false,true);
  await Promise.all([stopVoice(),stopMixer()]);
  if(generation!==liveLoadGeneration||view!=='live')return;
  let song=null;
  if(id?.startsWith('p_')){
    const pending=songById(id);
    const text=pending?.chordProText||'';
    const lyrics=text.split(/\r?\n/).filter(line=>!/^\s*(?:\{[^{}]*\}\s*$|#)/.test(line)).map(line=>line.replace(/\[[^\]\n]{1,30}\]/g,'')).join('\n');
    song=pending?{...pending,tracks:[],available:false,lyrics,lrc:pending.lrcText||''}:null;
  }else if(id){
    try{song=vfOpenFile?await vfOpenFile.songs.get(id).loadText():await api(`/api/song?id=${encodeURIComponent(id)}`)}
    catch(error){
      if(generation!==liveLoadGeneration||view!=='live')return;
      liveSong=null;playButton(false);$('#live-play').disabled=true;
      $('#audio-prep-status').textContent=error.message;
      throw error;
    }
  }
  if(generation!==liveLoadGeneration||view!=='live')return;
  liveSong=song;
  // A separation can finish after the setlist was opened.
  if(song&&!vfOpenFile&&liveSettings[liveIndex]){
    const levels=liveSettings[liveIndex].levels??={};
    for(const track of song.tracks||[])if(!Object.hasOwn(levels,track.id))levels[track.id]=0;
  }
  lrcLines=parseLrc(liveSong?.lrc||'');activeLyric=-1;
  trackingLines=lrcLines.length?lrcLines.map(line=>line.text):(liveSong?.lyrics||'').split(/\r?\n/).map(line=>line.trim()).filter(Boolean);
  $('#seek').value=0;$('#time-now').textContent='0:00';
  renderLive();
  let start=opening?.position||0;
  if(opening?.mode==='b' && song && song.tracks?.length>=2 && song.tracks.length<=12 &&
     Number.isInteger(opening.bpm) && data.capabilities?.tempoLive){
    const request=new AbortController();
    liveTempoPending=request;
    const valid=()=>liveTempoPending===request && generation===liveLoadGeneration && view==='live' && liveSong===song;
    try{
      const cached=opening.ready|| (await api('/api/tempo-live/ready?songId='+encodeURIComponent(id)+'&bpm='+opening.bpm,{signal:request.signal})).ready;
      if(!valid())return;
      if(cached){
        const fixed=await requestTempoStems(song,opening.bpm,request.signal);
        if(!valid())return;
        liveTempoBySlot.set(liveIndex,fixed);
        start=liveClockPosition(start,null,fixed);
      }
    }catch(error){if(!valid())return}
    finally{if(liveTempoPending===request)liveTempoPending=null}
    if(generation!==liveLoadGeneration||view!=='live')return;
    renderLive();
  }
  await primeLiveAudio(start);
}
function cancelLiveTransition(){
  const pending=liveTransition;
  if(!pending)return;
  liveTransition=null;
  clearTimeout(pending.timer);
  pending.resolve();
  $('#live-transition-status').textContent='';
}
async function playLiveMixer(){
  const current=mixer;
  if(!current)return;
  playButton(false,true);
  try{
    if(current.click?.enabled&&current.click.auto&&!current.beatMap&&data.capabilities?.beatMap){
      // A slow map must never silently discard the requested count-in.
      const preparation=(async()=>{
        await loadPreparedLiveBeatMap(current,true);
        if(current.mapPreparation)await current.mapPreparation;
      })();
      await Promise.race([preparation,new Promise(resolve=>setTimeout(resolve,2500))]);
      if(mixer!==current||current.destroyed)return;
      if(!current.beatMap&&current.click.enabled&&current.click.auto&&current.engine?.currentPosition()<.01){
        $('#audio-prep-status').textContent=tr(current.mapPreparation||current.beatDetection?'Preparazione click':'Click non disponibile')+' · '+tr('Riprova');
        return;
      }
    }
    if(mixer===current&&!current.destroyed){
      await current.play();
      if(mixer===current&&current.playing)$('#audio-prep-status').textContent='';
    }
  }catch(error){
    if(mixer===current){
      mixer=null;current.stop();playButton(false);
      $('#audio-prep-status').textContent=stageFailure(error);
      console.warn('VF LIVE',error.message);
    }
    throw error;
  }
  finally{if(mixer===current)playButton(current.playing)}
}
async function advanceLiveSetlist(current){
  if(view!=='live'||mixer!==current||current.destroyed||liveTransition)return;
  if(liveIndex>=liveEntries.length-1){
    playButton(false);
    $('#live-transition-status').textContent=tr('Fine scaletta');
    return;
  }
  const pending={};
  liveTransition=pending;
  $('#live-transition-status').textContent=tr('Pausa prima del prossimo brano');
  playButton(true);
  try{
    const gap=new Promise(resolve=>{
      pending.resolve=resolve;
      pending.timer=setTimeout(resolve,liveWidgetLayout.transitionSeconds*1000);
    });
    do{
      ++liveIndex;
      let loaded=false;
      try{await loadLiveSong();loaded=Boolean(liveSong)}catch{}
      if(liveTransition!==pending)return;
      if(loaded&&(liveSettings[liveIndex]?.base===false||mixer)){
        await gap;
        if(liveTransition!==pending)return;
        try{
          if(liveSettings[liveIndex]?.base!==false)await playLiveMixer();
          if(liveTransition===pending){
            cancelLiveTransition();
            playButton(Boolean(mixer?.playing));
          }
          return;
        }catch(error){
          if(liveTransition!==pending)return;
          showToast(error.message);
        }
      }else showToast(tr(!loaded||liveSong.available===false?'Brano saltato: file audio mancante':'Preparazione non riuscita'));
    }while(liveIndex<liveEntries.length-1);
    await gap;
    if(liveTransition!==pending)return;
    cancelLiveTransition();
    playButton(false);
    if(!mixer){
      $('#live-play').disabled=true;
    }
    $('#live-transition-status').textContent=tr('Fine scaletta');
  }catch(error){
    if(liveTransition===pending){
      cancelLiveTransition();playButton(false);
      if(!liveSong)$('#live-play').disabled=true;
      showToast(error.message);
    }
  }
}
function parseLrc(value){
  const lines=[];
  for(const row of value.split(/\r?\n/)){
    const match=row.match(/^\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\](.*)$/);
    if(match)lines.push({time:Number(match[1])*60+Number(match[2])+Number(`0.${match[3]||0}`),text:match[4].trim()});
  }
  lines.sort((a,b)=>a.time-b.time);
  const vocals=[];
  for(const entry of lines){
    const previous=vocals.at(-1);
    if(entry.text)vocals.push(entry);
    else if(previous&&entry.time>previous.time)previous.until??=entry.time;
  }
  return vocals;
}
function renderLyricsPanel(){
  const lyrics=trackingLines.length?trackingLines.map((line,index)=>`<p class="lyric-line" data-line="${index}">${esc(line)}</p>`).join(''):`<p class="instrumental">${esc(tr('Testo da aggiungere'))}</p>`;
  const chart=liveSong?.chordProText||'';
  $('#lyrics-panel').innerHTML=chart.includes('[')?(vfLiveVerses(chart,trackingLines)||lyrics):lyrics;
  vfWatchScore($('#lyrics-panel'));
  if(activeLyric>=0){const saved=activeLyric;activeLyric=-1;highlightLyricLine(saved)}
  else{
    activeLyric=-1;
    $('#lyrics-panel').scrollTop=0;
  }
}
function renderLive(){
  const list=currentSetlist();
  $('#live-setlist-picker').disabled=!!vfOpenFile;
  const choices=vfOpenFile?[vfOpenFile]:livePreviewList?[livePreviewList,...data.setlists]:data.setlists;
  $('#live-setlist-picker').innerHTML=choices.map(item=>`<option value="${esc(item.id)}" ${item.id===list?.id?'selected':''}>${esc(item.title)}</option>`).join('');
  $('#live-context').textContent=`${list?.title||tr('Scaletta')} · ${liveEntries.length} ${tr(liveEntries.length===1?'brano':'brani')}`;
  if(!liveSong){$('#live-song-title').textContent=tr('Apri una scaletta');if($('#live-provenance-warning'))$('#live-provenance-warning').hidden=true;return}
  $('#live-song-title').textContent=liveSong.title;
  if(!$('#live-provenance-warning'))$('#live-artist').insertAdjacentHTML('afterend','<p id="live-provenance-warning" class="audio-prep-status" role="status" hidden></p>');
  const provenance=provenanceWarning(liveSong),provenanceNode=$('#live-provenance-warning');provenanceNode.textContent=provenance;provenanceNode.hidden=!provenance;
  const setting=liveSettings[liveIndex]||{base:true,speed:1,key:0,levels:defaultLevels(liveSong.id),click:{enabled:false,volume:35,bpm:120,offset:0}};
  $('#live-speed').value=String(Math.round((setting.speed-1)*100));
  $('#live-speed-value').textContent=`${setting.speed>1?'+':''}${Math.round((setting.speed-1)*100)}%`;
  $('#live-key').value=String(setting.key);
  if(!$('#base-control'))$('.playback-settings').insertAdjacentHTML('beforebegin',`<label class="base-control" id="base-control"><span><strong>${esc(tr('Base'))}</strong><small>${esc(tr('Audio separato del brano'))}</small></span><input id="base-enabled" type="checkbox" aria-label="${esc(tr('Base attiva'))}"></label>`);
  if(!$('#voice-language-control'))$('#base-control').insertAdjacentHTML('afterend',`<label class="base-control" id="voice-language-control"><span><strong>${esc(tr('Lingua del canto'))}</strong><small>${esc(tr('Automatica dal testo; scegli se non è chiara'))}</small></span><select id="voice-language" aria-label="${esc(tr('Lingua del canto'))}"><option value="auto">${esc(tr('Automatica'))}</option><option value="it">Italiano</option><option value="en-us">English</option></select></label>`);
  $('#base-control strong').textContent=tr('Base');
  $('#base-control small').textContent=tr('Audio separato del brano');
  $('#base-enabled').setAttribute('aria-label',tr('Base attiva'));
  $('#voice-language-control strong').textContent=tr('Lingua del canto');
  $('#voice-language-control small').textContent=tr('Automatica dal testo; scegli se non è chiara');
  $('#voice-language').setAttribute('aria-label',tr('Lingua del canto'));
  $('#voice-language option[value="auto"]').textContent=tr('Automatica');
  $('#base-enabled').checked=setting.base;
  $('#voice-language-control').hidden=setting.base;
  $('#voice-language').value=setting.voiceLanguage||'auto';
  $('#live-speed').disabled=!setting.base;$('#live-key').disabled=!setting.base;
  $('#seek').disabled=!setting.base;
  if(!$('#audio-prep-status'))$('.timeline').insertAdjacentHTML('afterend','<p id="audio-prep-status" class="audio-prep-status" role="status"></p>');
  const tracksPanel=$('#mixer-tracks');
  if(!$('#click-controls'))tracksPanel.insertAdjacentHTML('beforebegin','<div class="click-controls" id="click-controls"><div class="click-head"><strong>Click</strong><label class="click-toggle"><input id="click-enabled" type="checkbox"><span>On</span></label></div><label class="click-volume-label">Volume <input id="click-volume" type="range" min="0" max="100" aria-label="Volume click"><output id="click-volume-value"></output></label><p class="click-beat-status" id="click-beat-status" role="status">— BPM</p><details><summary>Allinea al brano</summary><div class="click-timing"><label>Tempo (BPM)<input id="click-bpm" type="number" min="40" max="240" step="0.01"></label><label>Primo colpo (s)<input id="click-offset" type="number" min="0" max="10" step="0.01"></label></div></details></div>');
  const clickPanel=$('#click-controls');
  if(data.capabilities?.beatMap&&!$('#click-use-map')){
    clickPanel.querySelector('details').insertAdjacentHTML('beforeend','<button type="button" class="button secondary" id="click-use-map"></button>');
  }
  if($('#click-use-map')){
    $('#click-use-map').textContent=tr('Usa la mappa del brano');
    $('#click-use-map').hidden=setting.click.auto;
  }
  if(data.capabilities?.beatMap&&!$('#click-double')){
    const b=document.createElement('button');b.type='button';b.id='click-double';
    b.className='button secondary';b.hidden=true;
    clickPanel.querySelector('details').prepend(b);
    b.onclick=async()=>{
      const active=liveSettings[liveIndex],current=mixer;
      if(!current||current.loading||current.beatDetection||!active?.click.auto||current.countInUntil>current.context.currentTime)return;
      const previous=active.click;
      b.disabled=true;
      try{
        const result=await api(beatMapUrl(current.id),{signal:current.abort.signal});
        if(mixer!==current||current.destroyed||active.click!==previous||view!=='live'||liveSettings[liveIndex]!==active)return;
        const raw=validatePreparedBeatMap(result,current.sourceDuration);
        if(!raw)return showToast(tr('Click non disponibile'));
        const map=vfClickSubdivision(raw,!previous.doubleTime);
        active.click={...previous,bpm:map.bpm,offset:map.offset,doubleTime:map.doubleTime,detected:true};
        current.beatMap=map.beats;current.setClick(active.click);
        $('#click-bpm').value=String(map.bpm);
        updateLiveBeatStatus(active.click,active.speed);
        await saveSetlist({...currentSetlist(),settings:liveSettings});
      }catch(e){if(!current.destroyed)showToast(e.message)}finally{b.disabled=false}
    };
  }
  if(!$('#click-phase')){
    const meter=document.createElement('div');
    meter.id='click-phase';
    meter.innerHTML='<button type="button" data-trim="-10">−10 ms</button><output aria-live="polite"></output><button type="button" data-trim="10">+10 ms</button><button type="button" data-trim="0">0 ms</button>';
    clickPanel.querySelector('details').append(meter);
    meter.addEventListener('click',e=>{
      const delta=e.target.dataset.trim;
      if(delta===undefined||!mixer||mixer.countInUntil>mixer.context.currentTime)return;
      const active=liveSettings[liveIndex];
      if(!active?.click)return;
      const previous=active.click.phaseTrimMs||0;
      const value=delta==='0'?0:Math.min(250,Math.max(-250,previous+Number(delta)));
      if(value===previous)return;
      active.click={...active.click,phaseTrimMs:value};
      mixer.setClick(active.click);
      meter.querySelector('output').textContent=value+' ms';
      scheduleLiveMixSave();
    });
  }
  $('#click-phase output').textContent=(setting.click.phaseTrimMs||0)+' ms';
  if(!$('#click-continuous'))clickPanel.querySelector('.click-head').insertAdjacentHTML('afterend','<label class="click-toggle"><input id="click-continuous" type="checkbox"><span>Continua durante il brano</span></label>');
  $('#click-continuous').nextElementSibling.textContent=tr('Continua durante il brano');
  $('#click-continuous').checked=setting.click.continuous===true;
  for(const [selector,key] of [['.click-head strong','Click'],['.click-head span','On'],['.click-volume-label','Volume'],['summary','Allinea al brano'],['.click-timing label:first-child','Tempo (BPM)'],['.click-timing label:last-child','Primo colpo (s)']])setUiText(clickPanel,selector,key);
  $('#click-volume').setAttribute('aria-label',tr('Volume click'));
  $('#click-enabled').checked=setting.click.enabled;
  $('#click-volume').value=String(setting.click.volume);$('#click-volume-value').textContent=String(setting.click.volume);
  $('#click-bpm').value=String(setting.click.bpm);$('#click-offset').value=String(setting.click.offset);
  updateLiveBeatStatus(setting.click,setting.speed);
  $('#live-artist').textContent=liveSong.artist;
  $('#live-position').textContent=`${tr('Brano')} ${liveIndex+1} ${tr('di')} ${liveEntries.length}`;
  renderLiveSetlistWidget();
  const seconds=setting.base?(liveTempoBySlot.get(liveIndex)?.duration??liveSong.duration/setting.speed):liveSong.duration;
  $('#live-duration').textContent=duration(seconds);
  $('#time-total').textContent=duration(seconds);
  const next=songById(liveEntries[liveIndex+1]);
  $('#next-title').textContent=next?.title||tr('Fine scaletta');
  $('#next-artist').textContent=next?.artist||'';
  $('#stage-next').textContent=next?tr('Dopo')+'   ·   '+next.title:tr('Fine scaletta');
  $('#stage-next').title=$('#stage-next').textContent;
  $('#stage-mix').textContent=tr('Mixer');
  $('#stage-smaller').setAttribute('aria-label',tr('Testo')+' −');
  $('#stage-larger').setAttribute('aria-label',tr('Testo')+' +');
  $('#live-prev').disabled=liveIndex===0;
  $('#live-next').disabled=liveIndex>=liveEntries.length-1;
  renderLyricsPanel();
  $('.live-note').textContent=tr(setting.base?'Il testo segue i tempi LRC quando disponibili.':'Senza base, il microfono segue le parole. Pausa interrompe l’ascolto.');
  const levels=levelsFor(liveSong.id);
  $('#mixer-tracks').innerHTML=liveSong.tracks.map(track=>`<div class="mix-row"><label for="mix-${track.id}">${esc(track.label)} <span class="mix-muted-indicator" data-muted="${esc(track.id)}" role="status" aria-live="polite" ${Number(levels[track.id])===0?'':'hidden'}>OFF</span></label><input id="mix-${track.id}" data-gain="${track.id}" type="range" min="0" max="100" value="${levels[track.id]}" aria-label="Volume ${esc(track.label)}"><span id="mix-value-${track.id}">${levels[track.id]}</span></div>`).join('');
  $('#mixer-tracks').hidden=!setting.base;
  updateLiveTools();
  $('.mix-ready').textContent=setting.base?`${liveSong.tracks.length} ${tr('tracce')}`:tr('Senza base');
  playButton(Boolean(voicePlaying||mixer?.playing),Boolean(mixer?.loading));
  const missingAudio=liveSong.available===false||liveSong.id.startsWith('p_');
  if(missingAudio&&setting.base){$('#audio-prep-status').textContent=tr(liveSong.textOnly?'Testo e accordi':'File audio mancante');$('#live-play').disabled=true}
  if(!$('#live-prepare-one'))$('#audio-prep-status').insertAdjacentHTML('afterend','<button type="button" class="button secondary live-prepare-one" id="live-prepare-one" hidden></button>');
  const prepareOne=$('#live-prepare-one'),latest=data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(liveSong.id));
  prepareOne.hidden=!liveSong.id.startsWith('p_');prepareOne.textContent=tr(latest?.status==='needs_review'?'Da scegliere':'Prepara');
  prepareOne.disabled=data.jobs.some(job=>job.status==='running'&&job.pendingIds?.includes(liveSong.id));
}
function stageFailure(error){
  if(/PCM|Audio worklet|not aligned|audio frame/i.test(error.message)){
    if(document.documentElement.lang?.startsWith('it'))return 'Audio interrotto. Premi Avvia per ripartire da capo.';
    return tr('Preparazione non riuscita')+' · '+tr('Avvia');
  }
  return error.message;
}
// The native engine owns capture. WebView never requests a second input.
let startingMic=false;
function micHint(reason){
  let box=$('#vfMicHint');
  if(!reason){box?.remove();return}
  if(view!=='live'||liveSettings[liveIndex]?.base!==false)return;
  if(!box){
    box=document.createElement('div');box.id='vfMicHint';box.setAttribute('role','status');
    $('#view-live').append(box)
  }
  box.replaceChildren();
  const missing=/pacchetto Windows|VoiceEngine|motore vocale o modelli mancanti/i.test(reason);
  const msg=document.createElement('span');
  msg.textContent=missing?'Il motore vocale non è disponibile su questo dispositivo. Puoi usare la base e il leggio.':
    /motore del microfono|modello vocale/i.test(reason)?reason:'Microfono non disponibile. Verifica il supporto vocale e i permessi di ingresso audio.';
  box.append(msg);
  function add(text,fn){
    const b=document.createElement('button');b.type='button';b.textContent=text;b.onclick=fn;box.append(b)
  }
  if(!missing){
    if(window.chrome?.webview?.postMessage)add('Impostazioni microfono',()=>window.chrome.webview.postMessage('vf-open-mic-settings'));
    add('Attiva microfono',()=>{micHint();$('#live-play').click()})
  }
  if(liveSong?.available!==false&&!liveSong?.id?.startsWith('p_'))add('Usa la base',()=>{micHint();const b=$('#base-enabled');if(!b.checked)b.click()});
  add('×',()=>micHint());
}
async function toggleVoiceLive(setting){
  if(startingMic)return;
  startingMic=true;micHint();
  const generation=voiceGeneration;
  const current=()=>view==='live'&&generation===voiceGeneration&&liveSettings[liveIndex]?.base===false;
  const send=command=>api('/api/voice/command',{method:'POST',body:JSON.stringify({command})});
  let requested=false;
  try{
    if(voicePlaying){
      mixer?.pause();playButton(false,true,tr('Microfono in pausa.'));
      await stopVoice(true);if(!current())return;
      playButton(false);$('#audio-prep-status').textContent=tr('Microfono in pausa.');return
    }
    if(!voiceReady){await primeLiveAudio();if(!current()||!voiceReady)return}
    if(!mixer)mixer=new StemMixer(liveSong.id,1,0,setting.click,false);
    await mixer.context.resume();if(!current())return;
    if(voicePlan?.browserStream){
      playButton(false,true,tr('Carico il modello vocale'));
      if(!await startVoiceInput(mixer.context,current)||!current())return;
      await mixer.play();
      if(!current()||!voiceInput){if(current())mixer?.pause();return}
      voicePlaying=true;playButton(true);
      $('#audio-prep-status').textContent=tr('Microfono in ascolto · il testo segue il canto.');
      return;
    }
    requested=true;await send('start');
    for(let n=0;n<6;n++){
      if(!current())return;
      const status=await api('/api/voice/status');
      if(!current())return;
      if(status.audioCapture){
        await mixer.play();if(!current())return;
        voicePlaying=true;requested=false;
        clearInterval(voicePollTimer);voicePollTimer=setInterval(()=>pollVoice().catch(()=>{}),120);
        playButton(true);$('#audio-prep-status').textContent=tr('Microfono in ascolto · il testo segue il canto.');return
      }
      if(status.error)throw Error(status.error);
      await new Promise(resolve=>setTimeout(resolve,140))
    }
    throw Error('Ingresso non attivo')
  }catch(error){
    if(current()){
      voiceReady=false;voicePlaying=false;clearInterval(voicePollTimer);voicePollTimer=null;
      mixer?.pause();playButton(false);micHint(error.message);
      $('#audio-prep-status').textContent='Microfono non attivo.'
    }
  }finally{
    if(!voicePlaying&&current()&&voiceInput)await releaseVoiceInput(voiceInput);
    if(requested)await send('hold').catch(()=>{});
    startingMic=false
  }
}

async function primeLiveAudio(initialPosition=0,prepared=null){
  micHint();
  if(!liveSong||view!=='live')return;
  if(liveSong.textOnly&&liveSettings[liveIndex]?.base!==false){
    $('#audio-prep-status').textContent=tr('Testo e accordi');playButton(false);$('#live-play').disabled=true;return;
  }
  if(liveSettings[liveIndex]?.base!==false&&(liveSong.available===false||liveSong.id.startsWith('p_'))){$('#audio-prep-status').textContent=tr('File audio mancante');$('#live-play').disabled=true;return}
  const setting=liveSettings[liveIndex];
  if(!setting.base){
    const generation=voiceGeneration,{text,indices}=vocalRows(trackingLines);
    const detected=window.VFTextLanguage?.detect(text);
    const language=setting.voiceLanguage==='auto'?detected?.language:setting.voiceLanguage;
    if(!text||!language){voiceReady=false;$('#audio-prep-status').textContent=tr('Lingua del testo non chiara. Scegli Italiano o English per usare il microfono.');playButton(false);return}
    $('#audio-prep-status').textContent=`${tr('Preparo il microfono:')} ${language==='it'?'Italiano':'English'}…`;
    playButton(false,true,tr('Carico il modello vocale'));
    try{
      const info=await api('/api/voice/song',{method:'POST',body:JSON.stringify({text,language})});
      if(info.audioDeviceAvailable===false)throw Error('Ingresso non disponibile');
      if(generation!==voiceGeneration||view!=='live')return;
      voicePlan={indices,text,language,browserStream:info.browserStream===true};
      voiceReady=true;$('#audio-prep-status').textContent=tr('Microfono pronto · {{language}}. La base non viene caricata.',{language:language==='it'?'Italiano':'English'});playButton(false);
    }catch(error){if(generation===voiceGeneration&&view==='live'){
      voiceReady=false;$('#audio-prep-status').textContent='Voce non disponibile.';playButton(false);micHint(error.message)
    }}
    return;
  }
  if(data.capabilities?.beatMap&&setting.click.auto)setting.click={...setting.click,detected:false};
  const current=new StreamingStemMixer(liveSong.id,setting.speed,setting.key,setting.click);
  if($('#click-phase output'))$('#click-phase output').textContent=(setting.click.phaseTrimMs||0)+' ms';
  mixer=current;
  $('#audio-prep-status').textContent=`${tr('Carico')} ${tr('tracce')}`;
  try{
    await current.load(initialPosition,prepared);
    if(mixer===current){
      const active=liveSettings[liveIndex];
      if(!current.fixed&&active.click.auto){
        if(data.capabilities?.beatMap)void loadPreparedLiveBeatMap(current,true).catch(()=>{});
        else if(!current.activePlayer||active.click.enabled)await detectAutomaticLiveClick(current);
      }
      if(mixer!==current||current.destroyed)return;
      $('#audio-prep-status').textContent=liveSong.light?'Mix originale · include la voce':tr('Base pronta.');playButton(false);
      if(!current.fixed)refineLiveBeatMap(current);
      if(initialPosition>0&&current.startedAtSource)current.tick();
    }
  }catch(error){if(mixer===current){$('#audio-prep-status').textContent=stageFailure(error);playButton(false);mixer=null;current.stop();console.warn('VF LIVE',error.message)}}
}
async function detectAutomaticLiveClick(current){
  if(current.beatDetection)return current.beatDetection;
  const active=liveSettings[liveIndex];
  current.beatDetection=(async()=>{
    const beat=await current.detectBeat().catch(()=>null);
    if(mixer!==current||current.destroyed||liveSettings[liveIndex]!==active||!active.click.auto)return;
    if(beat){
      active.click={...active.click,bpm:beat.bpm,offset:beat.offset,detected:true};
      current.setClick(active.click);
      $('#click-bpm').value=String(beat.bpm);$('#click-offset').value=String(beat.offset);
      $('#click-beat-status').textContent=`≈ ${Math.round(beat.bpm*current.speed)} BPM`;
    }else{
      active.click={...active.click,enabled:false,detected:false};
      current.setClick(active.click);$('#click-enabled').checked=false;$('#click-beat-status').textContent=tr('Click non disponibile');
    }
    saveSetlist({...currentSetlist(),settings:liveSettings}).catch(error=>showToast(error.message));
  })();
  try{await current.beatDetection}finally{current.beatDetection=null}
}
function refineLiveBeatMap(current){
  if(data.capabilities?.beatMap&&!current?.id?.startsWith('file_'))return;
  if(!current?.click.enabled||!current.click.auto||!current.click.detected||!current.click.continuous
    ||current.beatMap||current.pendingBeatMap||current.beatMapRequest)return;
  current.beatMapRequest=current.detectBeatMap().then(beats=>{
    if(!beats||mixer!==current||current.destroyed||!current.click.auto)return;
    // Keep a stable grid through the count-in and never restart at a stale position.
    if(current.countInUntil&&current.context.currentTime<current.countInUntil)current.pendingBeatMap=beats;
    else{current.beatMap=beats;current.scheduleClicks()}
  }).catch(()=>{}).finally(()=>{current.beatMapRequest=null});
}
// Keep measured anchors. Continue the pulse across missing beats and during the fade.
function vfContinuousClickGrid(beats,duration,bpm){
  if(!Array.isArray(beats)||beats.length<2||!Number.isFinite(duration)||duration<=0)return beats;
  const maxBeats=100000;
  const nominal=60/bpm;
  const intervals=[];
  const grid=[beats[0]];
  function localPeriod(){
    if(!intervals.length)return nominal;
    const ordered=intervals.slice().sort((a,b)=>a-b);
    const middle=Math.floor(ordered.length/2);
    return ordered.length%2?ordered[middle]:(ordered[middle-1]+ordered[middle])/2;
  }
  for(let i=1;i<beats.length;i++){
    const gap=beats[i]-beats[i-1];
    const period=localPeriod();
    const steps=Math.round(gap/period);
    const missing=steps>=2&&Math.abs(gap/steps-period)<=period*.15;
    if(missing){
      // Reserve enough slots to retain all the original anchors.
      if(grid.length+steps+beats.length-i-1>maxBeats)return beats;
      for(let j=1;j<steps;j++)grid.push(beats[i-1]+j*gap/steps);
    }
    grid.push(beats[i]);
    if(!missing&&gap>=.25&&gap<=1.5){
      intervals.push(gap);
      if(intervals.length>7)intervals.shift();
    }
  }
  const tailPeriod=localPeriod();
  if(Number.isFinite(tailPeriod)&&tailPeriod>=.25&&tailPeriod<=1.5){
    for(let beat=beats[beats.length-1]+tailPeriod;beat<duration&&grid.length<maxBeats;beat+=tailPeriod)grid.push(beat);
  }
  return grid;
}
function validatePreparedBeatMap(result,sourceDuration){
  if(result?.status!=='ready')return null;
  const map=result.map;
  if(!map||!Number.isFinite(map.bpm)||map.bpm<40||map.bpm>240||
      !Number.isFinite(map.offset)||map.offset<0||map.offset>sourceDuration+.1||
      !Array.isArray(map.beats)||map.beats.length<8||map.beats.length>100000)return null;
  if(!map.beats.every((time,index)=>Number.isFinite(time)&&time>=0&&
      time<=sourceDuration+.1&&(index===0||time>map.beats[index-1])))return null;
  if(sourceDuration<15){
    const step=60/map.bpm;
    const irregular=map.beats.slice(1).filter((t,i)=>{
      const gap=(t-map.beats[i])/step;
      return Math.abs(gap-Math.max(1,Math.round(gap)))>.10;
    });
    if(irregular.length>(map.beats.length-1)*.20)return null;
  }
  return map.offset>10?{...map,offset:map.offset%(60/map.bpm)}:map;
}
// Preserve measured tempo changes. Reject isolated double triggers and
// bridge a silent introduction only when the first pulses agree.
function liveAnchors(map){
  const b=map.beats,period=60/map.bpm;
  let out=b;
  for(let i=1;i<b.length-1;i++){
    const prev=b[i-1],next=b[i+1],left=b[i]-prev,right=next-b[i];
    if(Math.min(left,right)<period*.36&&Math.abs(next-prev-period)<period*.1){
      if(out===b)out=b.slice();
      out[i]=null;
    }
  }
  if(out!==b)out=out.filter(t=>t!==null);
  const gaps=out.slice(1,9).map((t,i)=>t-out[i]).sort((a,b)=>a-b);
  const step=gaps[Math.floor(gaps.length/2)];
  if(step>=.25&&step<=1.5&&out[0]>=step&&gaps.length>=5&&gaps.filter(d=>Math.abs(d-step)<.06*step).length>=5){
    const count=Math.floor(out[0]/step);
    if(count+out.length<=100000)return Array.from({length:count},(_,i)=>Math.max(0,out[0]-(count-i)*step)).concat(out);
  }
  return out;
}
function vfClickSubdivision(map,doubleTime){
  const anchors=liveAnchors(map);
  if(!doubleTime||map.bpm>120||anchors.length<2)return {...map,beats:anchors,doubleTime:false};
  const beats=[],step=60/map.bpm;
  for(let i=0;i<anchors.length;i++){
    const t=anchors[i],next=anchors[i+1];
    beats.push(t);
    if(next>t+.55*step && next<t+1.55*step)beats.push((t+next)/2);
  }
  return {beats,bpm:Math.round(map.bpm*200)/100,offset:map.offset,doubleTime:true};
}
// The input belongs to B. In A, display the measured local pulse above
// the song title without changing that draft, the map or any saved BPM.
function livePulseAt(map,time,rate){
  if(!map?.length||map.length<2||!(rate>0))return null;
  let lo=0,hi=map.length;
  while(lo<hi){const i=(lo+hi)>>1;if(map[i]<=time)lo=i+1;else hi=i}
  const end=Math.min(map.length-1,Math.max(lo-1,Math.min(4,map.length-1)));
  const start=Math.max(0,end-4);
  const seconds=map[end]-map[start];
  return seconds>0?Math.round(60*(end-start)*rate/seconds):null;
}
function showLivePulse(current,time){
  if(!current||mixer!==current||view!=='live'||liveSong?.id!==liveEntries[liveIndex])return;
  const label=$('#live-position');
  if(!label)return;
  let value='';
  if(current.click?.enabled&&current.click.volume>0){
    if(current.fixed)value=current.fixed.bpm+' BPM';
    else if(current.click.auto){
      const bpm=livePulseAt(current.clickGrid?.beats||current.beatMap,time,current.speed);
      if(bpm)value='≈'+bpm+' BPM';
    }
  }
  const text=tr('Brano')+' '+(liveIndex+1)+' '+tr('di')+' '+liveEntries.length+(value?' · '+value:'');
  if(label.textContent!==text)label.textContent=text;
}
function updateLiveBeatStatus(click,speed){
  const twice=$('#click-double');
  if(twice){
    twice.hidden=!click.auto||!click.detected||(!click.doubleTime&&click.bpm>120)||!!liveSong?.id?.startsWith('file_');
    twice.setAttribute('aria-pressed',String(!!click.doubleTime));
    twice.textContent=click.doubleTime?'×1 · '+(click.bpm/2).toFixed(2)+' BPM':'×2 · '+(click.bpm*2).toFixed(2)+' BPM';
  }
  const status=$('#click-beat-status');
  if(!status)return;
  status.textContent=click.auto&&!click.detected?
    (click.enabled&&data.capabilities?.beatMap?tr('Preparazione click'):'— BPM'):
    `${click.auto?'≈ ':''}${Math.round(click.bpm*speed*100)/100} BPM`;
}
// A missing map on an older song is prepared in the background on first use.
function prepareLiveClick(current,active){
  if(current.mapPreparation)return;
  const stillNeeded=()=>mixer===current && !current.destroyed && liveSettings[liveIndex]?.click.auto && liveSettings[liveIndex].click.enabled;
  current.mapPreparation=(async()=>{
    let start=true;
    for(let attempt=0;attempt<48&&stillNeeded();attempt++){
      const response=await api(start?'/api/beat-map':beatMapUrl(current.id),start?
        {method:'POST',body:JSON.stringify({songId:current.id}),signal:current.abort.signal}:
        {signal:current.abort.signal});
      if(!stillNeeded())return;
      if(response.status==='ready'){
        await loadPreparedLiveBeatMap(current);
        return;
      }
      if(response.status!=='pending' && response.status!=='missing')break;
      start=response.status==='missing'||response.busy===true;
      await new Promise(resolve=>setTimeout(resolve,response.busy?550:180));
    }
    if(stillNeeded())$('#click-beat-status').textContent=tr('Click non disponibile');
  })().catch(()=>{if(stillNeeded())$('#click-beat-status').textContent=tr('Click non disponibile')})
    .finally(()=>{current.mapPreparation=null});
}
async function loadPreparedLiveBeatMap(current,allowPreparation=false){
  if(current.fixed)return;
  if(current.id?.startsWith("file_")){
    if(!current.click.auto||!current.click.enabled||current.click.detected)return;
    if(current.beatDetection)return current.beatDetection;
    await detectAutomaticLiveClick(current);
    if(mixer===current)refineLiveBeatMap(current);
    return;
  }
  if(current.beatDetection)return current.beatDetection;
  let active=liveSettings[liveIndex];
  if(!active?.click.auto)return;
  current.beatDetection=(async()=>{
    const result=await api(beatMapUrl(current.id),{signal:current.abort.signal}).catch(()=>null);
    active=liveSettings[liveIndex];
    if(mixer!==current||current.destroyed||!active?.click.auto)return;
    const raw=validatePreparedBeatMap(result,current.sourceDuration);
    const map=raw?vfClickSubdivision(raw,active.click.doubleTime):null;
    active.click=map?{...active.click,bpm:map.bpm,offset:map.offset,detected:true,doubleTime:map.doubleTime}:{...active.click,detected:false};
    current.beatMap=map?map.beats:null;
    current.setClick(active.click);
    $('#click-bpm').value=String(active.click.bpm);
    $('#click-offset').value=String(active.click.offset);
    updateLiveBeatStatus(active.click,current.speed);
    if(!map && active.click.enabled && allowPreparation){
      if(result?.status==='missing'||result?.status==='pending')prepareLiveClick(current,active);
      else $('#click-beat-status').textContent=tr('Click non disponibile');
    }
  })();
  try{await current.beatDetection}finally{current.beatDetection=null}
}
function stopMixer(){
  if(mixer){
    const current=mixer;
    mixer=null;
    liveMixerClosing=Promise.all([liveMixerClosing,current.stop()]).then(()=>{});
  }
  return liveMixerClosing;
}
class StemMixer{
  constructor(id,speed=1,key=0,click={enabled:false,volume:35,bpm:120,offset:0},baseEnabled=true){
    this.id=id;this.baseEnabled=baseEnabled;this.speed=baseEnabled?speed:1;this.key=key;this.duration=liveSong.duration/this.speed;this.context=new (window.AudioContext||window.webkitAudioContext)();
    this.roles=baseEnabled?liveSong.tracks.map(track=>track.id):[];
    this.buffers=[];this.sources=[];this.playing=false;this.loading=false;this.destroyed=false;
    this.pausedAt=0;this.startedAt=0;this.abort=new AbortController();
    this.click={...click};this.clickSources=new Set();
    this.initClickAudio();
    const levels=levelsFor(id);
    this.gains=this.roles.map(role=>{const gain=this.context.createGain();gain.gain.value=levels[role]/100;gain.connect(this.context.destination);return gain});
    this.timer=setInterval(()=>this.tick(),220);
  }
  initClickAudio(){
    const ctx=this.context;
    this.clickGain=ctx.createGain();
    this.clickGain.gain.value=clickOutputGain(this.click);
    this.clickGain.connect(ctx.destination);
    this.clickBuffer=ctx.createBuffer(1,Math.ceil(ctx.sampleRate*.05),ctx.sampleRate);
    const samples=this.clickBuffer.getChannelData(0);
    for(let i=0;i<samples.length;i++){
      const t=i/ctx.sampleRate;
      const body=Math.sin(2*Math.PI*1650*t)+.25*Math.sin(2*Math.PI*2800*t);
      samples[i]=.75*body*Math.min(1,t/.001)*Math.exp(-t/.009);
    }
    // Both click frequencies complete a whole number of cycles in 20 ms.
    // The looping carrier is gated on the audio thread, with one envelope per beat.
    this.clickCarrier=ctx.createBuffer(1,Math.round(ctx.sampleRate*.02),ctx.sampleRate);
    const tone=this.clickCarrier.getChannelData(0);
    for(let i=0;i<tone.length;i++){
      const phase=2*Math.PI*i/tone.length;
      tone[i]=.75*(Math.sin(33*phase)+.25*Math.sin(56*phase));
    }
    this.clickEnvelope=Float32Array.from({length:51},(_,i)=>
      i===50?0:Math.min(1,i)*Math.exp(-i/9));
  }
  async load(){
    if(!this.baseEnabled)return;
    if(this.roles.length>12)throw Error(tr('Questo lettore supporta fino a 12 tracce. Il brano resta disponibile in libreria.'));
    if(this.buffers.length===this.roles.length)return;
    this.loading=true;
    const verb=tr(this.speed!==1||this.key?'Preparo':'Carico');
    playButton(false,true,`${verb} ${tr('tracce')} 0/${this.roles.length}`);
    try{
      this.buffers=[];
      for(const role of this.roles){
        const response=await fetch(`/media/${this.id}/${role}?speed=${this.speed}&key=${this.key}`,{signal:this.abort.signal});
        if(!response.ok)throw Error(`${tr('Traccia')} ${role} ${tr('non disponibile')}`);
        const pcm=await this.context.decodeAudioData(await response.arrayBuffer());
        if(this.destroyed)return;
        if(this.buffers.length&&(pcm.length!==this.buffers[0].length||pcm.sampleRate!==this.buffers[0].sampleRate))throw Error(tr('Le tracce hanno durate diverse: riproduzione fermata'));
        this.buffers.push(pcm);
        if(this.buffers.length===1)this.duration=pcm.duration;
        if(!this.destroyed)playButton(false,true,`${verb} ${tr('tracce')} ${this.buffers.length}/${this.roles.length}`);
      }
    }catch(error){this.buffers=[];throw error
    }finally{this.loading=false;if(!this.destroyed)playButton(false)}
  }
  detectBeat(){
    const index=this.roles.indexOf('drums');
    return index<0?null:window.VFBeatDetector?.detect(this.buffers[index])||null;
  }
  startAt(offset,countIn=false){
    const trim=(this.click.phaseTrimMs||0)/1000;
    const now=this.context.currentTime+.08+(countIn?Math.max(0,-trim):0);
    const step=60/(this.click.bpm*this.speed),phase=((this.click.offset/this.speed)%step+step)%step;
    const when=now+(countIn?4*step-phase:0);
    for(const source of this.sources){try{source.stop(when)}catch{}}
    this.stopClickSources();
    if(countIn)for(let beat=0;beat<4;beat++)this.scheduleClickAt(now+beat*step+trim);
    this.sources=this.buffers.map((buffer,index)=>{const source=this.context.createBufferSource();source.buffer=buffer;source.connect(this.gains[index]);source.start(when,offset);return source});
    this.startedAt=when-offset;this.pausedAt=offset;this.playing=true;
    this.scheduleClicks();
  }
  stopClickTrain(){
    if(!this.clickTrain)return;
    this.clickTrain.source.stop();this.clickTrain.source.disconnect();this.clickTrain.gate.disconnect();
    this.clickTrain=null;
  }
  stopClickSources(){this.stopClickTrain();for(const source of this.clickSources){try{source.stop()}catch{}}this.clickSources.clear()}
  scheduleClickAt(when){const source=this.context.createBufferSource();source.buffer=this.clickBuffer;source.connect(this.clickGain);this.clickSources.add(source);source.onended=()=>this.clickSources.delete(source);source.start(when)}
  scheduleClicks(){
    const clock={anchorTime:this.startedAt,anchorPosition:0,rate:this.speed};
    const position=Math.max(this.pausedAt,this.context.currentTime-this.startedAt)*this.speed;
    this.scheduleClickTrain(clock,position,this.duration*this.speed);
  }
  scheduleClickTrain(clock,position,end){
    this.stopClickTrain();
    this.plannedBeatMap=this.beatMap;
    const click=this.click,now=this.context.currentTime;
    if(!this.playing||!click.enabled||!click.continuous||!click.volume||
       (click.auto&&click.detected===false)||!(clock.rate>0)||!(end>position)||!(click.bpm>0))return;
    const period=60/click.bpm;
    let map;
    // Fixed-tempo B uses the exact period from the first mapped tick through the
    // tail. Only A needs gap filling and a local estimate for unmeasured bars.
    if(!this.fixed&&click.auto&&this.beatMap?.length){
      const old=this.clickGrid;
      if(!old||old.source!==this.beatMap||old.end!==end||old.bpm!==click.bpm){
        this.clickGrid={source:this.beatMap,end,bpm:click.bpm,beats:vfContinuousClickGrid(this.beatMap,end,click.bpm)};
      }
      map=this.clickGrid.beats;
    }
    let index=0;
    const count=map?map.length:Math.min(100000,Math.max(0,Math.ceil((end-click.offset)/period)));
    if(map){
      let high=count;
      while(index<high){const mid=(index+high)>>>1;if(map[mid]<position-1e-7)index=mid+1;else high=mid}
    }else index=Math.max(0,Math.ceil((position-click.offset)/period-1e-7));
    const ctx=this.context,gate=ctx.createGain(),source=ctx.createBufferSource();
    gate.gain.value=0;
    let lastEnd=0;
    for(;index<count;index++){
      const beat=map?map[index]:click.offset+index*period;
      if(beat>=end)break;
      const segment=clock.previousClock&&beat<clock.anchorPosition?clock.previousClock:clock;
      const time=segment.anchorTime+(beat-segment.anchorPosition)/segment.rate+(click.phaseTrimMs||0)/1000;
      if(time<now||time<lastEnd)continue;
      gate.gain.setValueCurveAtTime(this.clickEnvelope,time,.05);
      lastEnd=time+.05;
    }
    if(!lastEnd)return;
    source.buffer=this.clickCarrier;source.loop=true;
    source.connect(gate);gate.connect(this.clickGain);source.start();source.stop(lastEnd);
    this.clickTrain={source,gate};
  }
  setClick(click){
    const before=this.click;
    if(!click.auto){this.pendingBeatMap=null;this.beatMap=null}
    this.click={...click};
    if(this.clickGain)this.clickGain.gain.value=clickOutputGain(click);
    const sameTiming=this.plannedBeatMap===this.beatMap&&
      ['auto','detected','bpm','offset','phaseTrimMs'].every(key=>before[key]===click[key]);
    if(!click.enabled||!click.volume||!sameTiming)this.stopClickSources();
    if(this.clickTrain&&sameTiming&&before.continuous===click.continuous)return;
    this.scheduleClicks();
  }
  async play(){
    await this.context.resume();
    if(this.baseEnabled&&!this.buffers.length)await this.load();
    if(this.destroyed)return;
    const countIn=this.baseEnabled&&this.pausedAt<.01&&this.click.enabled&&(!this.click.auto||this.click.detected);
    this.startAt(this.pausedAt,countIn);this.tick();
  }
  pause(){
    if(!this.playing)return;
    this.pausedAt=Math.max(0,Math.min(this.context.currentTime-this.startedAt,this.duration));
    for(const source of this.sources){try{source.stop()}catch{}}
    this.stopClickSources();this.sources=[];this.playing=false;
  }
  seek(seconds){
    const position=Math.max(0,Math.min(seconds,this.duration-.05));
    if(this.playing)this.startAt(position);else this.pausedAt=position;
    this.tick();
  }
  setGain(role,value){const index=this.roles.indexOf(role);if(index>=0)this.gains[index].gain.value=value/100}
  tick(){
    if((this.baseEnabled&&!this.buffers.length)||this.destroyed)return;
    const time=this.playing?Math.max(0,this.context.currentTime-this.startedAt):this.pausedAt;
    $('#time-now').textContent=duration(time);
    if(this.baseEnabled&&this.duration>0)$('#seek').value=Math.round(time/this.duration*1000);
    if(this.baseEnabled)updateLyrics(time*this.speed,this);
    if(this.baseEnabled&&this.playing&&time>=this.duration){this.pause();void advanceLiveSetlist(this)}
  }
  stop(){
    this.destroyed=true;this.abort.abort();clearInterval(this.timer);this.pause();
    this.sources=[];this.buffers=[];this.context.close().catch(()=>{});
  }
}
/* Streams original WAV frames through a single synchronised multichannel worklet. */
class StreamingStemMixer extends StemMixer{
  constructor(id,speed=1,key=0,click={}){
    super(id,liveTempoBySlot.has(liveIndex)?1:speed,key,click,true);
    clearInterval(this.timer);this.context.close().catch(()=>{});this.context=null;
    this.buffers=[];this.sources=[];this.gains=[];this.engine=null;this.seekPending=null;this.seekPromise=null;
    this.fixed=liveTempoBySlot.get(liveIndex);
    if(this.fixed){
      this.beatMap=this.fixed.beats;
      this.click=fixedLiveClick(this.click,this.fixed);
    }
    this.sourceDuration=this.fixed?.duration??(Number(liveSong.duration)||0);
  }
  setClick(click){
    super.setClick(this.fixed?fixedLiveClick(click,this.fixed):click);
  }
  async prepareWaves(song,fixed,signal){
    if(song.fileAudio||(!fixed&&song.tracks.some(t=>t.format==='mp3')))return null;
    const {VFWavRangeSource}=await import('/vf-wav-range.mjs');
    const lifetime=new AbortController();
    const abort=()=>lifetime.abort();
    signal.addEventListener('abort',abort,{once:true});
    try{
      if(signal.aborted)throw signal.reason;
      const sources=await Promise.all(this.roles.map(async role=>{
        const url=fixed?fixed.tracks[role]:'/media/'+this.id+'/'+role+'?speed=1&key=0';
        const source=await VFWavRangeSource.open(url,{signal:lifetime.signal,readAheadSeconds:4});
        if(fixed&&(source.length!==fixed.frames||source.sampleRate!==fixed.sampleRate))throw Error(tr('Tracce LIVE non disponibili'));
        return source;
      }));
      if(!sources.length||sources.some(s=>s.length!==sources[0].length||s.sampleRate!==sources[0].sampleRate))
        throw Error(tr('Tracce LIVE non disponibili'));
      // Fetch the first PCM block before closing the current player. Never reuse
      // an aborted signal, and let the normal reader fetch again after a seek.
      const warm=this.playing && this.engine && !this.destroyed;
      if(warm){
        const position=liveClockPosition(this.engine.currentPosition(),this.fixed,fixed);
        await Promise.all(sources.map(source=>{
          const start=Math.min(source.length-1,Math.max(0,Math.floor(position*source.sampleRate)));
          return source.read(start,start+1);
        }));
      }
      return {sources,abort,warm};
    }catch(error){abort();throw error}
    finally{signal.removeEventListener('abort',abort)}
  }
  async load(initialPosition=0,prepared=null){
    if(this.engine)return;
    this.loading=true;playButton(false,true,`${tr('Carico')} ${tr('tracce')}`);
    try{
      const {vfLivePcmCapabilities}=await import('/vf-live-pcm-client.mjs');
      const capability=this.fixed||liveSong.fileAudio?null:await vfLivePcmCapabilities(this.id,{signal:this.abort.signal,
        onProgress:(done,total)=>{if(!this.destroyed)playButton(false,true,`${tr('Carico')} ${tr('tracce')} ${done}/${total}`)}});
      if(this.destroyed)return;
      if(capability){await this.loadActive(capability);return}
      if(this.roles.length>12)throw Error(tr('Questo lettore supporta fino a 12 tracce. Il brano resta disponibile in libreria.'));
      const [{VFWavRangeSource},{VFMp3Source},{VFLiveStretch}]=await Promise.all([import('/vf-wav-range.mjs'),import('/vf-mp3-source.mjs'),import('/vf-live-stretch.mjs')]);
      const local=liveSong.fileAudio;
      if(local&&this.sourceDuration*44100*8>384*1024*1024)throw Error('Brano troppo lungo. Riapri con Solo leggio.');
      const mp3=!this.fixed&&(local||liveSong.tracks.some(track=>track.format==='mp3'));
      if(mp3)this.context=new (window.AudioContext||window.webkitAudioContext)({sampleRate:44100});
      const waves=prepared||(!mp3&&await this.prepareWaves(liveSong,this.fixed,this.abort.signal));
      if(this.destroyed){waves?.abort?.();return}
      if(waves)this.abort.signal.addEventListener('abort',waves.abort,{once:true});
      const sources=waves?waves.sources:[];
      if(!waves)for(const role of this.roles){
        const track=liveSong.tracks.find(item=>item.id===role);
        const url=`/media/${this.id}/${role}?speed=1&key=0`;
        if(local){
          const bytes=await local(role,this.abort.signal);
          if(this.destroyed)return;
          const audio=await this.context.decodeAudioData(bytes);
          if(this.destroyed)return;
          if(!audio.length||audio.numberOfChannels>2||Math.abs(audio.duration-this.sourceDuration)>.35||
            (sources.length&&Math.abs(audio.duration-sources[0].duration)>.12))throw Error('Durata o formato delle tracce non valido');
          sources.push(new VFMp3Source(audio));continue;
        }
        sources.push(track?.format==='mp3'?await VFMp3Source.open(url,{context:this.context,signal:this.abort.signal}):await VFWavRangeSource.open(url,{signal:this.abort.signal,readAheadSeconds:4}));
      }
      if(this.destroyed)return;
      this.buffers=sources;this.sourceDuration=sources[0].duration;this.duration=this.sourceDuration/this.speed;
      if(!this.context)this.context=new (window.AudioContext||window.webkitAudioContext)({sampleRate:sources[0].sampleRate});
      this.initClickAudio();
      const levels=levelsFor(this.id);
      const engine=await VFLiveStretch.create({context:this.context,stems:sources.map((source,index)=>({id:this.roles[index],source,level:(levels[this.roles[index]]??80)/100})),blockSeconds:1,aheadSeconds:waves?.warm?2:4,retainedSeconds:2,initialPosition});
      if(this.destroyed){await engine.close();return}
      this.engine=engine;this.startedAtSource=true;await engine.setPlayback(this.speed,this.key);
      engine.onError=error=>{
        if(this.destroyed)return;
        this.playing=false;
        this.stopClickSources();
        this.stop();
        if(mixer===this)mixer=null;
        playButton(false);
        const message=error?.name==='TypeError' ? tr('Trasferimento interrotto')+' · '+tr('Riprova il brano.') :
          tr('Traccia')+' '+tr('non disponibile');
        $('#audio-prep-status').textContent=message;
        showToast(message);
      };
      engine.onEnded=()=>this.finishPlayback();
      this.timer=setInterval(()=>this.tick(),220);
    }catch(error){this.buffers=[];throw error}
    finally{this.loading=false;if(!this.destroyed)playButton(false)}
  }
  async loadActive(capability){
    if(this.roles.length>53||this.roles.some(role=>!capability.tracks.includes(role)))throw Error('Tracce LIVE non disponibili');
    const [{VFLivePcmSession},{VFExperimentalActivePlayer}]=await Promise.all([
      import('/vf-live-pcm-client.mjs'),import('/vf-experimental-active-player.mjs')]);
    const session=await VFLivePcmSession.create(this.id,{signal:this.abort.signal});
    try{
      this.context=new (window.AudioContext||window.webkitAudioContext)({sampleRate:capability.sampleRate});
      if(this.context.sampleRate!==capability.sampleRate)throw Error('Frequenza audio non supportata');
      const levels=levelsFor(this.id);
      const sources=this.roles.map(role=>session.source(role,capability.frames));
      const tracks=this.roles.map((role,index)=>({id:role,gain:(levels[role]??0)/100,open:async()=>sources[index]}));
      const player=await VFExperimentalActivePlayer.create({context:this.context,tracks,
        sampleRate:capability.sampleRate,length:capability.frames});
      if(this.destroyed){await player.close();await session.close().catch(()=>{});await this.context?.close().catch(()=>{});return}
      this.pcmSession=session;this.activePlayer=player;this.engine=player.engine;this.buffers=sources;
      this.sourceDuration=capability.frames/capability.sampleRate;this.duration=this.sourceDuration/this.speed;
      this.initClickAudio();
      await player.setPlayback(this.speed,this.key);
      this.engine.onError=error=>{
        if(this.destroyed)return;
        this.playing=false;this.stop();
        if(mixer!==this)return;
        mixer=null;
        playButton(false);
        console.warn('VF LIVE',error.message);
        $('#audio-prep-status').textContent=stageFailure(error);
      };
      this.engine.onEnded=()=>this.finishPlayback();
      this.timer=setInterval(()=>this.tick(),220);
    }catch(error){await session.close().catch(()=>{});await this.context?.close().catch(()=>{});throw error}
  }
  finishPlayback(){
    if(this.destroyed||mixer!==this||!this.playing)return;
    this.playing=false;
    this.stopClickSources();
    void advanceLiveSetlist(this);
  }
  async withBeatSource(measure){
    let index=this.roles.indexOf('drums');
    if(index<0&&this.id?.startsWith('file_')){
      index=this.roles.indexOf('original');
      if(index<0&&this.roles.length===1)index=0;
    }
    if(index<0||!this.buffers[index])return null;
    const source=this.buffers[index];
    if(!this.activePlayer)return measure(source);
    // Analyze the unmuted file in a separate session, independent of the mixer.
    const {VFLivePcmSession}=await import('/vf-live-pcm-client.mjs');
    const analysis=await VFLivePcmSession.create(this.id,{signal:this.abort.signal,purpose:'beat-analysis'});
    try{return await measure(analysis.source('drums',source.length))}
    finally{await analysis.close().catch(()=>{})}
  }
  async readBeatSamples(source,buffer,start,offset=0){
    const block=Math.round(source.sampleRate*2);
    for(let written=offset;written<buffer.length;written+=block){
      if(this.destroyed)return false;
      const end=Math.min(buffer.length,written+block);
      const [left,right]=await source.read(start+written,start+end);
      if(this.destroyed)return false;
      buffer.copyToChannel(left,0,written);buffer.copyToChannel(right,1,written);
    }
    return true;
  }
  detectBeat(){
    return this.withBeatSource(async source=>{
      const frames=Math.min(source.length,Math.round(source.sampleRate*30));
      if(frames<source.sampleRate*8)return null;
      const buffer=this.context.createBuffer(2,frames,source.sampleRate);
      const detector=window.VFBeatDetector;
      if(!detector)return null;
      const windows=[];
      const stride=Math.round(source.sampleRate*15);
      for(let start=0;start+frames<=source.length&&windows.length<5;start+=stride){
        if(!await this.readBeatSamples(source,buffer,start))return null;
        windows.push({start:start/source.sampleRate,beat:detector.detect(buffer)});
        if(this.destroyed)return null;
        await new Promise(resolve=>setTimeout(resolve,0));
      }
      return detector.consensus(windows);
    });
  }
  detectBeatMap(){
    return this.withBeatSource(async source=>{
      const detector=window.VFBeatDetector;
      if(source.duration<45||!detector?.mapFromWindows)return null;
      const frames=Math.round(source.sampleRate*30),step=Math.round(source.sampleRate*15);
      const buffer=this.context.createBuffer(2,frames,source.sampleRate),windows=[];
      const last=source.length-frames;
      let start=0,shift=frames;
      for(;;){
        const overlap=frames-shift;
        if(overlap)for(let channel=0;channel<2;channel++)
          buffer.getChannelData(channel).copyWithin(0,shift);
        if(!await this.readBeatSamples(source,buffer,start,overlap))return null;
        windows.push({start:start/source.sampleRate,length:frames/source.sampleRate,beat:detector.detect(buffer,true)});
        if(start===last)break;
        shift=Math.min(step,last-start);start+=shift;
        await new Promise(resolve=>setTimeout(resolve,0));
      }
      return detector.mapFromWindows(windows,source.duration);
    });
  }
  async play(){
    if(!this.engine)await this.load();if(this.destroyed||!this.engine)return;
    await this.context.resume();
    const countIn=this.engine.currentPosition()<.01&&this.click.volume!==0&&this.click.enabled&&(!this.click.auto||this.click.detected);
    const mapped=this.click.auto&&this.beatMap?.length>1?this.beatMap:null;
    // One bad onset must not set the tempo of all four count-in ticks.
    const gaps=mapped?mapped.slice(1,10).map((t,i)=>t-mapped[i]).filter(t=>t>=.25&&t<=1.5).sort((a,b)=>a-b):[];
    const interval=gaps.length?gaps[Math.floor(gaps.length/2)]:0;
    const period=this.fixed?60/this.fixed.bpm:(interval>=.25&&interval<=1.5?interval:60/this.click.bpm);
    const step=period/this.speed;
    const phase=mapped?mapped[0]/this.speed:((this.click.offset/this.speed)%step+step)%step;
    // Schedule count-in against the actual audio anchor, after the player accepts
    // its start time. Loading or AudioWorklet scheduling may delay that anchor.
    const firstTick=this.context.currentTime+Math.max(.35,this.engine.latencySeconds+.15)+Math.max(0,-(this.click.phaseTrimMs||0)/1000);
    const when=countIn?firstTick+Math.max(0,4*step-phase):undefined;
    this.stopClickSources();
    const engine=this.activePlayer||this.engine;
    if(this.destroyed||!engine)return;
    await engine.play(when);
    if(this.destroyed)return;
    if(countIn){
      const first=this.engine.anchorTime+phase-4*step+(this.click.phaseTrimMs||0)/1000;
      if(first<this.context.currentTime+.01){await this.engine.pause();throw Error(tr('Partenza delle tracce in ritardo. Premi Avvia per ripartire in sincrono.'));}
      for(let beat=0;beat<4;beat++)this.scheduleClickAt(first+beat*step);
      this.countInUntil=this.engine.anchorTime+phase;
    }else this.countInUntil=0;
    if(!this.activePlayer && this.engine.options)this.engine.options.aheadSeconds=4;
    this.playing=true;this.scheduleClicks();this.tick();
  }
  async pause(){
    if(!this.playing||!this.engine)return;
    this.playing=false;this.stopClickSources();this.countInUntil=0;
    await (this.activePlayer||this.engine).pause();this.pausedAt=this.engine.currentPosition()/this.speed;
  }
  async seek(seconds){
    this.seekPending=Math.max(0,Math.min(Number(seconds)*this.speed,this.sourceDuration-.05));
    if(this.seekPromise)return this.seekPromise;
    this.seekPromise=(async()=>{while(this.seekPending!==null&&!this.destroyed){
      const position=this.seekPending;this.seekPending=null;this.stopClickSources();this.countInUntil=0;
      await (this.activePlayer||this.engine).seek(position);
      if(this.destroyed||!this.engine)return;
      this.playing=this.engine.playing;this.pausedAt=position/this.speed;
      if(this.seekPending===null)this.scheduleClicks();
      this.tick();
    }})();
    try{await this.seekPromise}finally{this.seekPromise=null}
  }
  async setPlayback(speed,key){
    if(!this.engine){this.speed=speed;this.key=key;return}
    if(this.countInUntil>this.context.currentTime){
      this.stopClickSources();this.countInUntil=0;
    }
    await (this.activePlayer||this.engine).setPlayback(speed,key);
    if(this.destroyed||!this.engine)return;
    this.speed=speed;this.key=key;this.duration=this.sourceDuration/speed;
    this.scheduleClicks();this.tick();
  }
  setGain(role,value){if(this.activePlayer)return this.activePlayer.setGain(role,value/100);if(this.engine)this.engine.setGain(role,value/100)}
  scheduleClicks(){
    if(this.engine)this.scheduleClickTrain(this.engine,this.engine.currentPosition(),this.sourceDuration);
  }
  tick(){
    if(!this.engine||this.destroyed)return;
    if(!this.click.auto)this.pendingBeatMap=null;
    if(this.pendingBeatMap&&(!this.countInUntil||this.context.currentTime>=this.countInUntil)){
      this.beatMap=this.pendingBeatMap;this.pendingBeatMap=null;this.countInUntil=0;
      this.stopClickTrain();this.scheduleClicks();
    }
    const source=this.engine.currentPosition(),elapsed=source/this.speed;
    showLivePulse(this,source);
    $('#time-now').textContent=duration(elapsed);$('#seek').value=Math.round(source/this.sourceDuration*1000);updateLyrics(source,this);
  }
  stop(){
    this.destroyed=true;this.abort.abort();clearInterval(this.timer);clearTimeout(this.lyricTimer);this.stopClickSources();
    const engine=this.activePlayer||this.engine,session=this.pcmSession,context=this.context;this.engine=null;this.buffers=[];
    return Promise.resolve(engine?.close()).catch(()=>{}).finally(()=>session?.close().catch(()=>{})).finally(()=>context?.close().catch(()=>{}));
  }
}
function updateLyrics(time,transport){
  if(transport)clearTimeout(transport.lyricTimer);
  if(!lrcLines.length||liveSettings[liveIndex]?.base===false)return;
  const fixed=transport?.fixed;
  const sourceTime=fixed?liveClockPosition(time,fixed,null):time;
  let lo=0,hi=lrcLines.length;
  while(lo<hi){
    const mid=(lo+hi)>>1;
    if(lrcLines[mid].time<=sourceTime)lo=mid+1;else hi=mid;
  }
  const last=lrcLines[lo-1],next=lrcLines[lo];
  const tail=last&&!next&&Number(liveSong?.duration)-last.time>=16;
  const until=last?.until;
  const gapStart=tail?Math.min(last.time+8,until??Infinity):until;
  if(!last&&activeLyric!==-1){
    activeLyric=-1;
    $('#live-instrumental')?.remove();
    document.querySelectorAll('#lyrics-panel .active,#lyrics-panel .past').forEach(line=>line.classList.remove('active','past'));
    $('#lyrics-panel').scrollTop=0;
  }else if(last){
    const gap=sourceTime>=gapStart;
    const label=tail?'Coda strumentale':next&&next.time-gapStart>=8?'Interludio':'';
    highlightLyricLine(lo-1,gap?label:null);
  }
  if(!transport?.playing)return;
  const boundary=gapStart>sourceTime?gapStart:next?.time;
  if(!Number.isFinite(boundary))return;
  const nextTime=fixed?liveClockPosition(boundary,null,fixed):boundary;
  const delay=(nextTime-time)*1000/transport.speed;
  // The transport ticks every 220 ms. Wake only for an imminent line boundary.
  if(delay>230)return;
  transport.lyricTimer=setTimeout(()=>{
    if(transport!==mixer||!transport.playing||transport.destroyed||view!=='live')return;
    const pos=transport.engine?transport.engine.currentPosition():
      Math.max(0,transport.context.currentTime-transport.startedAt)*transport.speed;
    updateLyrics(pos,transport);
  },Math.max(8,Math.ceil(delay)));
}

async function findSong(){
  singleDraft=$('#song-single').value.trim();
  if(!singleDraft)return showToast(tr('Scrivi un titolo'));
  matchResult=await api(`/api/resolve?query=${encodeURIComponent(singleDraft)}`);
  renderMatch();
}
async function createPendingAndAdd(input,force){
  const song=await api('/api/pending',{method:'POST',body:JSON.stringify({input,force})});
  data.pendingSongs[song.id]=song;
  await addSong(song.id);
  return song;
}
async function addBatch(){
  batchDraft=$('#batch-list-input').value.trim();
  if(!batchDraft)return showToast(tr('Scrivi almeno un titolo'));
  let lines=[];batchIssues=[];batchNotes=[];
  if(/^https:\/\/(?:www\.|m\.)?youtube\.com\/playlist\?/i.test(batchDraft)){
    const playlist=await api('/api/playlist-preview',{method:'POST',body:JSON.stringify({url:batchDraft})});
    lines=playlist.songs.map(song=>`${song.artist} - ${song.title}`);
    if(playlist.needsReview.length)batchNotes.push(`${playlist.needsReview.length} ${tr('voci della playlist richiedono un titolo o artista più chiaro.')}`);
  }else{
    lines=batchDraft.split(/\r?\n/).map(line=>line.trim()).filter(Boolean);
  }
  if(lines.length>100)return showToast(tr('Aggiungi fino a 100 brani per volta'));
  const ids=[];
  for(const line of lines){
    try{
      const result=await api(`/api/resolve?query=${encodeURIComponent(line)}`);
      if(result.status==='existing')ids.push(result.matchId);
      else if(result.status==='missing'){
        const song=await api('/api/pending',{method:'POST',body:JSON.stringify({input:line,force:false})});
        data.pendingSongs[song.id]=song;ids.push(song.id);
      }else batchIssues.push(result);
    }catch(error){batchNotes.push(`${line}: ${error.message}`)}
  }
  if(ids.length){let list=currentSetlist();if(!list)list={id:null,title:'La mia scaletta',songIds:[]};await saveSetlist({...list,songIds:[...list.songIds,...ids]});renderPrepareSidebar()}
  batchDraft='';$('#batch-list-input').value='';renderBatchIssues();
  showToast(`${ids.length} ${tr(ids.length===1?'brano aggiunto':'brani aggiunti')} ${tr('alla scaletta')}`);
}
async function startMissing(){
  const missing=pendingIds();
  if(!missing.length)return showToast(tr('Tutti i brani hanno già l’audio'));
  const active=new Set(data.jobs.filter(job=>job.status==='running').flatMap(job=>job.pendingIds||[]));
  const reviewing=new Set(missing.filter(id=>data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(id))?.status==='needs_review'));
  const ids=missing.filter(id=>!active.has(id)&&!reviewing.has(id));
  if(!ids.length)return showToast(tr(missing.some(id=>reviewing.has(id))?'Da scegliere':'Preparazione già in corso'));
  await api('/api/jobs',{method:'POST',body:JSON.stringify({pendingIds:ids})});
  await refresh();
  $('.progress-details').open=true;
  showToast(tr('Preparazione audio avviata. Puoi continuare a comporre la scaletta.'));
}

document.addEventListener('click',async event=>{
  const button=event.target.closest('button');if(!button)return;
  try{
    if(button.id==='lyrics-auto-retry'||button.id==='vfListen'){await $('.vfIdeas')?.vfLookup(button.id==='vfListen');return}
    if(button.dataset.dismissJob){dismissJobResult(button.dataset.dismissJob);render();return}
    if(button.dataset.rework){
      const role=button.dataset.rework;
      if(Object.hasOwn(labels,role)&&songById(selectedSongId)?.tracks.some(t=>t.id===role))
        await openTrackRecalculation(selectedSongId,role);
      return;
    }
    if(button.hasAttribute('data-track-recalc-open')){await openTrackRecalculation(selectedSongId);return}
    if(button.hasAttribute('data-track-recalc-close')){closeTrackRecalculation();return}
    if(button.hasAttribute('data-track-recalc-start')){await changeTrackRecalculation('start');return}
    if(button.hasAttribute('data-track-recalc-refresh')){
      if(activeTrackRecalculation)await pollTrackRecalculation(activeTrackRecalculation);
      return;
    }
    if(button.dataset.trackRecalcAction){if(button.dataset.trackRecalcAction==='discard'&&!vfConfirm('Scartare tutti i risultati di questo ricalcolo? Le tracce salvate restano invariate.'))return;await changeTrackRecalculation(button.dataset.trackRecalcAction);return}
    if(button.dataset.trackRecalcAudition){
      const job=activeTrackRecalculation?.job;
      const candidate=job?.status==='ready'&&trackRecalculationCandidates(job).find(item=>item.id===button.dataset.trackRecalcAudition);
      const url=trackRecalculationUrl(job,candidate);
      if(!url)return showToast(tr('Audio non disponibile'));
      $('#song-preview-player')?.pause();
      const player=$('#track-preview-player');
      $('#track-preview-name').textContent=tr(labels[candidate.id]||candidate.label||candidate.id);
      $('#track-preview-bar').hidden=false;
      cueAudition(player,job.songId||selectedSongId,url);
      await player.play();
      return;
    }
    if(button.dataset.cleanupTrack){
      resetTrackSplit();resetTrackCleanup();trackCleanup.songId=selectedSongId;trackCleanup.trackId=button.dataset.cleanupTrack;trackCleanup.busy=true;renderTrackCleanup();
      await pollTrackCleanup();return;
    }
    if(button.hasAttribute('data-cleanup-close')){resetTrackCleanup();return}
    if(button.hasAttribute('data-cleanup-submit')){
      const state=trackCleanup;if(!state.available||state.busy)return;
      const deferred=$('#track-cleanup-deferred')?.checked===true;state.busy=true;renderTrackCleanup();
      try{await api('/api/track-cleanup',{method:'POST',body:JSON.stringify({songId:state.songId,trackId:state.trackId,deferred})});await pollTrackCleanup()}
      catch(error){if(trackCleanup===state){state.busy=false;renderTrackCleanup();showToast(error.message)}}return;
    }
    if(button.dataset.cleanupAudition){
      const job=trackCleanup.jobs.find(item=>item.id===button.dataset.cleanupAudition),url=job?.candidateUrl;
      if(job?.status!=='ready'||typeof url!=='string'||!url.startsWith('/')||url.startsWith('//')||url.includes('\\'))return showToast(tr('Audio non disponibile'));
      $('#song-preview-player')?.pause();const player=$('#track-preview-player');$('#track-preview-name').textContent=tr('Risultato pulizia');$('#track-preview-bar').hidden=false;cueAudition(player,job.songId||selectedSongId,url);await player.play();return;
    }
    if(button.dataset.cleanupAction){
      const action=button.dataset.cleanupAction,id=button.dataset.cleanupId,state=trackCleanup,job=state.jobs.find(item=>item.id===id);
      if(!job||state.busy||!['start','cancel','discard','accept'].includes(action))return;
      if(action==='accept'&&!vfConfirm(tr('Sostituire la traccia originale con il risultato? Questa operazione è definitiva.')))return;
      state.busy=true;renderTrackCleanup();
      try{await api(`/api/track-cleanup/${encodeURIComponent(id)}/${action}`,{method:'POST',body:'{}'});$('#track-preview-player')?.pause();$('#track-preview-bar').hidden=true;await refresh();await pollTrackCleanup()}
      catch(error){if(trackCleanup===state){state.busy=false;renderTrackCleanup();showToast(error.message)}}return;
    }
    if(button.dataset.splitTrack){
      resetTrackCleanup();
      if(trackSplit.job&&['queued','running','pending','ready'].includes(trackSplit.job.status)){
        if(trackSplit.songId===selectedSongId&&trackSplit.trackId===button.dataset.splitTrack){renderTrackSplit();return}
        return showToast(tr('Termina o scarta la separazione in corso.'));
      }
      resetTrackSplit();trackSplit.songId=selectedSongId;trackSplit.trackId=button.dataset.splitTrack;trackSplit.busy=true;renderTrackSplit();
      const requestState=trackSplit;
      try{
        const [models,latest]=await Promise.all([
          api('/api/track-models'),
          data.experimental===true?api(`/api/track-splits?songId=${encodeURIComponent(requestState.songId)}`):null,
        ]);
        if(trackSplit===requestState){
          requestState.models=models.models||[];
          const job=latest?.job;
          if(job?.trackId===requestState.trackId&&['queued','pending','running','ready'].includes(job.status)){
            requestState.job=job;
            if(job.status!=='ready')requestState.timer=setTimeout(pollTrackSplit,2000);
          }
        }
      }
      catch(error){if(trackSplit===requestState){trackSplit.models=[];showToast(error.message)}}
      finally{if(trackSplit===requestState){trackSplit.busy=false;renderTrackSplit()}}
      return;
    }
    if(button.hasAttribute('data-split-reset')){resetTrackSplit();return}
    if(button.hasAttribute('data-split-hide')){const panel=$('#track-split-panel');if(panel)panel.hidden=true;return}
    if(button.hasAttribute('data-split-start')){
      const model=$('#track-split-model')?.value;
      const selected=trackSplit.models?.find(item=>item.id===model&&item.available===true&&
        (!item.sourceTrackId||item.sourceTrackId===trackSplit.trackId));
      if(!selected)return;
      const needsConsent=selected.consentRequired===true||selected.id==='bs-roformer-guitar';
      if(needsConsent){let ok=false;try{ok=[selected.sourceUrl,selected.termsUrl].every(value=>{const u=new URL(value);return u.protocol==='https:'&&!u.username&&!u.password})}catch{}if(!ok||trackSplit.modelId!==model||trackSplit.consent!==true)return}
      trackSplit.busy=true;renderTrackSplit();
      try{trackSplit.job=await api('/api/track-splits',{method:'POST',body:JSON.stringify({songId:trackSplit.songId,trackId:trackSplit.trackId,modelId:model,...(needsConsent?{consent:true}:{})})});trackSplit.busy=false;renderTrackSplit();if(['queued','running','pending'].includes(trackSplit.job.status))trackSplit.timer=setTimeout(pollTrackSplit,2000)}
      catch(error){trackSplit.busy=false;renderTrackSplit();showToast(error.message)}
      return;
    }
    if(button.hasAttribute('data-split-cancel')){
      const state=trackSplit,id=state.job?.id;
      if(state.busy||state.job?.canCancel!==true||!['queued','pending','running'].includes(state.job?.status)||!/^[a-f0-9]{32}$/.test(id||''))return;
      state.busy=true;renderTrackSplit();
      try{vfRelease('track-preview-player');await api(`/api/track-splits/${id}/cancel`,{method:'POST',body:'{}'});await pollTrackSplit()}
      catch(error){if(trackSplit===state){state.busy=false;renderTrackSplit();showToast(error.message)}}return;
    }
    if(button.dataset.auditionCandidate){
      const candidate=trackSplit.job?.candidates?.find(item=>item.id===button.dataset.auditionCandidate);
      if(!safeLocalCandidateUrl(candidate?.url))return showToast(tr('Audio non disponibile'));
      $('#song-preview-player')?.pause();const player=$('#track-preview-player');$('#track-preview-name').textContent=candidate.label||candidate.id;$('#track-preview-bar').hidden=false;cueAudition(player,selectedSongId,candidate.url);await player.play();return;
    }
    if(button.hasAttribute('data-split-accept')||button.hasAttribute('data-split-discard')){
      const accept=button.hasAttribute('data-split-accept'),id=trackSplit.job?.id;
      if(!accept&&!vfConfirm('Scartare entrambi i risultati della separazione? La traccia salvata resta invariata.'))return;
      if(!id||trackSplit.busy||(accept?trackSplit.job?.canAccept!==true:trackSplit.job?.canDiscard!==true))return;
      trackSplit.busy=true;renderTrackSplit();
      try{vfRelease('track-preview-player');await api(`/api/track-splits/${encodeURIComponent(id)}/${accept?'accept':'discard'}`,{method:'POST',body:'{}'});$('#track-preview-player')?.pause();$('#track-preview-bar').hidden=true;resetTrackSplit();await refresh();showToast(tr(accept?'Tracce salvate nella Libreria':'Risultati scartati'))}
      catch(error){trackSplit.busy=false;renderTrackSplit();showToast(error.message)}
      return;
    }
    if(button.dataset.deleteTrack){
      const song=songById(selectedSongId),track=song?.tracks?.find(item=>item.id===button.dataset.deleteTrack);
      if(!song||!track||button.disabled)return;
      if(!vfConfirm(`${tr('Elimina definitivamente')}?\n${song.title} · ${track.label}`))return;
      button.disabled=true;
      try{
        const player=$('#track-preview-player');if(player){player.pause();player.removeAttribute('src');player.load();$('#track-preview-bar').hidden=true}
        await api('/api/tracks/delete',{method:'POST',body:JSON.stringify({songId:song.id,trackId:track.id})});
        vfNewTracks.get(song.id)?.delete(track.id);
        setlistFacts.delete(song.id);
        await refresh();showToast(tr('Traccia eliminata'));
      }catch(error){await refresh().catch(()=>{});showToast(error.message)}finally{button.disabled=false}
      return;
    }
    if(button.dataset.auditionTrack){
      const song=songById(selectedSongId),track=song?.tracks?.find(item=>item.id===button.dataset.auditionTrack);
      if(!song||!track)return;
      const preview=$('#track-preview-player');
      const base='/media/'+encodeURIComponent(song.id)+'/'+encodeURIComponent(track.id)+'?speed=1&key=0';
      if(!preview.paused&&preview.dataset.vfRole===track.id&&preview.dataset.vfOwner===song.id&&preview.getAttribute('src')===base){
        preview.pause();return;
      }
      delete preview.dataset.trial;
      preview.dataset.vfRole=track.id;preview.dataset.vfOwner=song.id;
      $('#song-preview-player')?.pause();
      const player=$('#track-preview-player');$('#track-preview-name').textContent=`${song.title} · ${track.label}`;
      $('#track-preview-bar').hidden=false;cueAudition(player,song.id,`/media/${encodeURIComponent(song.id)}/${encodeURIComponent(track.id)}?speed=1&key=0`);
      player.vfButtons?.();
      await player.play().catch(error=>{if(error.name!=='AbortError')throw error});return;
    }
    if(button.id==='track-preview-close'){const player=$('#track-preview-player');player.pause();player.removeAttribute('src');player.load();$('#track-preview-bar').hidden=true;return}
    if(button.id==='go-home'){intake('');return navigate('songs')}
    if(button.classList.contains('live-exit') && button.dataset.view==='scalette' && livePreviewList){
      if(liveSong?.id)selectedSongId=liveSong.id;
      await navigate('songs');
      openMobileLibrary(false);
      return;
    }
    if(button.dataset.view){
      if(button.dataset.view==='songs'){openMobileLibrary(true);intake('')}
      if(button.dataset.view==='live' && view==='songs' && selectedSongId && pickedForLive===selectedSongId){
        const index=currentSetlist()?.songIds.indexOf(selectedSongId)??-1;
        const mode=songTempoPanel?.mode();
        if(index<0||mode==='a'||mode==='b'){
          return openLiveForSong(selectedSongId,mode||'original',songTempoPanel?.bpm(),songTempoPanel?.cursor()||0);
        }
        return navigate('live',{index,selectionOnly:true});
      }
      return navigate(button.dataset.view)
    }
    if(button.id==='find-song')return findSong();
    if(button.dataset.useMatch){await addSong(button.dataset.useMatch);singleDraft='';matchResult=null;$('#song-single').value='';renderMatch();return}
    if(button.dataset.createPending){await createPendingAndAdd(singleDraft,button.dataset.createPending==='force');singleDraft='';matchResult=null;$('#song-single').value='';renderMatch();return}
    if(button.id==='add-batch')return addBatch();
    if(button.id==='songs-acquire-start')return acquireSongs();
    if(button.id==='acquire-new-setlist'){
      button.disabled=true;
      try{
        const saved=await api('/api/setlists',{method:'POST',body:JSON.stringify({title:tr('Nuova scaletta +').replace(/\s*\+$/,''),songIds:[]})});
        if(data.setlists.some(item=>item.id===saved.id))data.setlists=data.setlists.map(item=>item.id===saved.id?saved:item);
        else data.setlists.push(saved);
        acquireSetlistId=saved.id;renderSongs();
        showToast(tr('Nuova scaletta pronta'));
      }finally{button.disabled=false}
      return;
    }
    if(button.id==='song-trash-delete')return changeSongTrash('delete',selectedSongId);
    if(button.dataset.trashRestore)return changeSongTrash('restore',button.dataset.trashRestore);
    if(button.dataset.trashPurge){if(!vfConfirm(tr('Eliminare definitivamente questo brano? I file eliminati non saranno recuperabili.')))return;button.disabled=true;try{await changeSongTrash('purge',button.dataset.trashPurge)}finally{button.disabled=false}return}
    if(button.id==='songs-trash-empty'){
      if(!vfConfirm(tr('Svuotare il cestino? I file saranno eliminati e non potrai recuperarli.')))return;
      return changeSongTrash('empty');
    }
    if(button.dataset.previewSource){
      const frame=button.closest('.source-option').querySelector('.source-video');
      const id=button.dataset.previewSource;
      if(!frame||!/^[a-zA-Z0-9_-]{11}$/.test(id))return;
      const open=frame.hidden;
      document.querySelectorAll('.source-video:not([hidden])').forEach(node=>{
        node.hidden=true;node.replaceChildren();
        node.closest('.source-option')?.querySelector('[data-preview-source]')?.setAttribute('aria-expanded','false');
      });
      if(open){
        frame.innerHTML=`<iframe src="https://www.youtube-nocookie.com/embed/${id}?rel=0&amp;autoplay=1" title="${esc(tr('Anteprima video'))}" allow="accelerometer; autoplay; encrypted-media; gyroscope; picture-in-picture" allowfullscreen referrerpolicy="strict-origin-when-cross-origin"></iframe>`;
        frame.hidden=false;
      }
      button.setAttribute('aria-expanded',String(open));
      return;
    }
    if(button.dataset.batchUse){const [position,id]=button.dataset.batchUse.split(':');await addSong(id);batchIssues.splice(Number(position),1);renderBatchIssues();return}
    if(button.dataset.batchNew){const position=Number(button.dataset.batchNew),issue=batchIssues[position];await createPendingAndAdd(issue.input,true);batchIssues.splice(position,1);renderBatchIssues();return}
    if(button.id==='prepare-missing')return startMissing();
    if(button.id==='setlist-prepare-missing'){await startMissing();return navigate('songs')}
    if(button.id==='click-use-map'&&liveSong?.id===liveEntries[liveIndex]){
      const active=liveSettings[liveIndex],current=mixer;
      if(!current||current.loading)return;
      const previousClick=active.click;
      active.click={...active.click,auto:true,detected:false,enabled:true};
      $('#click-enabled').checked=true;
      current?.setClick(active.click);
      button.disabled=true;
      try{
        await loadPreparedLiveBeatMap(current,true);
        if(current.mapPreparation)await current.mapPreparation;
      }finally{button.disabled=false}
      if(mixer!==current||!active.click.auto||current.destroyed)return;
      if(liveSettings[liveIndex]===active&&view==='live'&&!active.click.detected){
        active.click=previousClick;
        current.setClick(previousClick);
        $('#click-enabled').checked=previousClick.enabled;
        $('#click-bpm').value=String(previousClick.bpm);
        $('#click-offset').value=String(previousClick.offset);
        $('#click-beat-status').textContent=tr('Click non disponibile')+' · '+previousClick.bpm+' BPM';
        button.hidden=false;
        return;
      }
      if(liveSettings[liveIndex]===active&&view==='live'){
        button.hidden=true;
        updateLiveBeatStatus(active.click,active.speed);
        saveSetlist({...currentSetlist(),settings:liveSettings}).catch(error=>showToast(error.message));
      }
      return;
    }
    if(button.id==='live-prepare-one'){
      const id=liveSong?.id;if(!id?.startsWith('p_'))return;
      const latest=data.jobs.slice().reverse().find(job=>job.pendingIds?.includes(id));
      if(latest?.status==='needs_review')return navigate('songs');
      button.disabled=true;
      try{await api('/api/jobs',{method:'POST',body:JSON.stringify({pendingIds:[id]})});await refresh()}
      catch(error){button.disabled=false;throw error}
      return;
    }
    if(button.dataset.selectSong){
      selectedSongId=button.dataset.selectSong;
      pickedForLive=selectedSongId;
      openMobileLibrary(false);
      renderSongs();return
    }
    if(button.id==='upload-mp3')return uploadMp3();
    if(button.id==='live-open-song-detail'){
      if(!liveSong?.id||liveSong.id.startsWith('p_')||mixer?.playing||mixer?.loading)return;
      if(liveSong.fileAudio)return vfFileEditor(liveSong);
      selectedSongId=liveSong.id;
      await navigate('songs');
      openMobileLibrary(false);
      return;
    }
    if(button.id==='lyrics-sync-model'){
      button.disabled=true;
      try{await window.VFModelSetup.downloadLyrics(lyricProfile());}
      catch(error){showToast(error.message);}
      finally{paintLyricsAlign(selectedSongId);}
      return;
    }
    if(button.id==='save-chordpro'){clearTimeout(docSaveTimers[selectedSongId]);await saveChordpro(selectedSongId);return showToast(tr('Testo salvato'))}
    if(button.id==='analyze-chords'){
      const id=selectedSongId,item=vfCharts.get(id),before=docDrafts[id];
      if(before===undefined)return;
      let settings=item?.text===before?item:{};
      if(!settings.text&&vfBare(before)!==before){
        if(!confirm('Sostituire gli accordi già scritti con una nuova analisi audio?'))return;
        settings={base:vfBare(before),undo:before};
      }
      clearTimeout(docSaveTimers[id]);
      if(savedLyricsText.get(id)!==before)await saveChordpro(id);
      await vfPlace(id,before,chordDocs[id],{...settings,force:true});return;
    }
    if(button.id==='vf-undo-chords'){
      const id=selectedSongId,item=vfCharts.get(id),ed=$('#chordpro-editor');
      if(!item||item.text!==ed.value||docDrafts[id]!==item.text||typeof item.undo!=='string'||item.undo===item.text)return;
      vfCharts.delete(id);ed.value=item.undo;ed.dispatchEvent(new Event('input',{bubbles:true}));vfCharts.delete(id);renderChordSuggestions();
      clearTimeout(docSaveTimers[id]);await saveChordpro(id);return;
    }
    if(button.dataset.stopJob){const id=button.dataset.stopJob;if(cancellingJobs.has(id))return;const job=data.jobs.find(item=>item.id===id);cancellingJobs.add(id);button.disabled=true;try{const result=await api('/api/jobs/cancel',{method:'POST',body:JSON.stringify({id})});if(result.status==='cancelled'&&!acquireDraft.trim()&&job?.text)acquireDraft=job.text;await refresh()}finally{cancellingJobs.delete(id);button.disabled=false}return}
    if(button.dataset.retryJob){
      const job=data.jobs.find(item=>item.id===button.dataset.retryJob);if(!job)return;
      const ids=(job.pendingIds||[]).filter(id=>data.pendingSongs?.[id]);
      const youtube=job.kind==='youtube_direct';
      if(youtube&&!vfVideoChoice()){ $('#studio-models').click();return }
      const body=youtube?{url:job.youtubeUrl,artist:job.artist,title:job.title,
        modelId:job.modelId,authorizedSource:job.authorizedSource===true}:ids.length?{pendingIds:ids}:{text:job.text};
      button.disabled=true;
      try{await api(youtube?'/api/jobs/youtube':'/api/jobs',{method:'POST',body:JSON.stringify(body)});await refresh()}
      finally{button.disabled=false}
      return;
    }
    if(button.dataset.chooseSource){const [id,index]=button.dataset.chooseSource.split(':');const review=reviewForPending(id);if(review){const candidate=review.candidates[Number(index)],box=button.closest('.source-option'),selectedArtist=box?.querySelector('.candidate-artist')?.value.trim(),selectedTitle=box?.querySelector('.candidate-title')?.value.trim();return chooseSource(id,{...candidate,selectedArtist,selectedTitle})}}
    if(button.dataset.manualSource){const id=button.dataset.manualSource,box=button.closest('[data-manual]');return chooseSource(id,{artist:box.querySelector('.manual-artist').value,title:data.pendingSongs[id].title,youtube_url:box.querySelector('.manual-url').value})}
    if(button.id==='song-to-setlist'){chooseSetlistForSong(selectedSongId);return}
    if(button.id==='songs-prepare'){await navigate('prepara');$('#song-single').focus();return}
    if(button.dataset.add){
      if(!currentSetlist()){chooseSetlistForSong(button.dataset.add);return}
      button.disabled=true;
      try{await addSong(button.dataset.add)}
      catch(error){showToast(error.message)}
      finally{button.disabled=false}
      return;
    }
    if(button.id==='new-setlist')return editSetlistInfo(true);
    if(button.dataset.selectSetlist){if(saveTimer)await saveSetlist(currentSetlist());await saveQueue.catch(()=>{});selectedId=button.dataset.selectSetlist;await api('/api/select-setlist',{method:'POST',body:JSON.stringify({id:selectedId})});data.selectedSetlist=selectedId;renderSetlists();return}
    if(button.dataset.base!==undefined||button.dataset.metronome!==undefined){
      const list=currentSetlist(),index=Number(button.dataset.base??button.dataset.metronome);
      if(!list||!list.songIds[index])return;
      const controls=document.querySelectorAll('#setlist-items .item-actions button');
      controls.forEach(b=>b.disabled=true);
      try{
        const settings=allSettings(list),item=settings[index];
        if(button.dataset.base!==undefined)item.base=!item.base;
        else item.click.enabled=!item.click.enabled;
        await saveSetlist({...list,settings});
      }finally{renderSetlists()}
      return;
    }
    if(button.dataset.remove){const list=currentSetlist(),order=[...list.songIds],settings=allSettings(list);order.splice(Number(button.dataset.remove),1);settings.splice(Number(button.dataset.remove),1);return changeSetlist(order,settings)}
    if(button.dataset.move){const [from,direction]=button.dataset.move.split(':');const index=Number(from),to=index+(direction==='up'?-1:1);const list=currentSetlist(),order=[...list.songIds],settings=allSettings(list);[order[index],order[to]]=[order[to],order[index]];[settings[index],settings[to]]=[settings[to],settings[index]];return changeSetlist(order,settings)}
    if(button.id==='export-setlist'||button.id==='export-setlist-complete'){
      const list=currentSetlist(),complete=button.id==='export-setlist-complete';
      if(!list)return showToast(tr('Scegli una scaletta'));
      if(complete&&pendingIds(list).length)return showToast(tr('Prepara i brani mancanti prima di salvare con audio'));
      button.disabled=true;button.textContent=tr('Creo il file…');
      try{const saved=await vfSaveExport(complete?'setlist-complete':'setlist',()=>api(complete?'/api/setlist-export-complete':'/api/setlist-export',{method:'POST',body:JSON.stringify({id:list.id})}));if(saved){$('#export-location').textContent=saved.path;showToast(tr(complete?'Scaletta con audio salvata':'Scaletta leggera salvata'))}}
      finally{button.disabled=false;button.textContent=tr(complete?'Con audio':'Senza audio')}
      return;
    }
    if(button.id==='open-live')return navigate('live');
    if(button.id==='live-prev'||button.id==='live-next'){
      return await selectLiveSlot(liveIndex+(button.id==='live-prev'?-1:1));
    }
    if(button.id==='live-play'){
      if(liveTransition){
        cancelLiveTransition();
        playButton(false,Boolean(mixer?.loading||liveSong?.id!==liveEntries[liveIndex]));
        if(liveSong?.id===liveEntries[liveIndex]&&liveSong.available===false&&liveSettings[liveIndex]?.base!==false)button.disabled=true;
        return;
      }
      $('#live-transition-status').textContent='';
      if(!liveSong)return;
      const setting=liveSettings[liveIndex];
      // A disabled loading button loses keyboard focus. Restore only if the
      // operator hasn't moved to a different control while playback starts.
      const keyboard=button.matches(':focus-visible'),generation=liveLoadGeneration;
      try{
        if(!setting.base){await toggleVoiceLive(setting);return}
        if(!mixer)mixer=new StreamingStemMixer(liveSong.id,setting.speed,setting.key,setting.click);
        if(mixer.playing){await mixer.pause();playButton(false)}else await playLiveMixer();
      }finally{
        if(keyboard&&view==='live'&&generation===liveLoadGeneration&&document.activeElement===document.body)button.focus({preventScroll:true});
      }
      return;
    }
  }catch(error){showToast(stageFailure(error))}
});
document.addEventListener('play',event=>{if(event.target.id==='song-preview-player')$('#track-preview-player')?.pause()},true);
document.addEventListener('input',event=>{
  if(event.target.id==='live-speed'){
    const value=Number(event.target.value);
    $('#live-speed-value').textContent=`${value>0?'+':''}${value}%`;
  }
  if(event.target.id==='song-single'){singleDraft=event.target.value;matchResult=null;renderMatch()}
  if(event.target.id==='songs-acquire-input'){
    acquireDraft=event.target.value;
    if(importedMissingIds.length){importedMissingIds=[];$('#songs-acquire-start').firstChild.nodeValue=tr('Trova e prepara i brani')+' '}
  }
  if(event.target.id==='batch-list-input')batchDraft=event.target.value;
  if(event.target.id==='library-search'){libraryFilter=event.target.value;renderPrepare();$('#library-search').focus()}
  if(event.target.id==='add-search'){addFilter=event.target.value;renderSetlists();$('#add-search').focus()}
  if(event.target.id==='songs-search'){songsFilter=event.target.value;renderSongs();$('#songs-search').focus()}
  if(event.target.id==='chordpro-editor'){
    const id=selectedSongId,old=docDrafts[id];docDrafts[id]=event.target.value;
    if(vfIdeas.get(id)?.undo&&vfBare(docDrafts[id])!==vfIdeas.get(id).undo.plain){delete vfIdeas.get(id).undo;$('.vfIdeas')?.vfPaint?.()}
    vfEdits(id,old,docDrafts[id]);
    renderChordSuggestions();
    if(!lyricsAlignState.get(id)?.running)lyricsAlignState.delete(id);
    if(!hasLyricsContent(docDrafts[id])){
      clearTimeout(lyricsAlignTimers.get(id));lyricsAlignTimers.delete(id);
      lyricsQueue.delete(id);lyricRequests.delete(id);
    }
    paintLyricsAlign(id);updateMissingLyricsHint(docDrafts[id]);renderChordPreview();$('#doc-save-state').textContent=tr('Salvataggio…');
    clearTimeout(docSaveTimers[id]);docSaveTimers[id]=setTimeout(()=>saveChordpro(id).catch(error=>{if(selectedSongId===id&&$('#doc-save-state'))$('#doc-save-state').textContent=tr('Da salvare');showToast(error.message)}),750);
  }
  if(event.target.id==='setlist-name'&&!event.target.closest('dialog')){
    clearTimeout(saveTimer);$('#save-state').textContent=tr('Da salvare');$('#save-state').dataset.state='unsaved';
    const list=currentSetlist(),title=event.target.value.trim();
    if(list&&title){const next={...list,title};data.setlists=data.setlists.map(item=>item.id===list.id?next:item);saveTimer=setTimeout(()=>saveSetlist(next),500)}
  }
  if(event.target.dataset.gain&&liveSong?.id===liveEntries[liveIndex]){
    const role=event.target.dataset.gain,value=Number(event.target.value);
    const previous=levelsFor(liveSong.id);
    const levels=replacementLevels(liveSong,{...previous,[role]:value},role);
    liveSettings[liveIndex].levels=levels;
    const releases=[],activations=[],current=mixer;
    for(const [id,gain] of Object.entries(levels)){
      if(previous[id]===gain&&id!==role)continue;
      const indicator=document.querySelector(`[data-muted="${CSS.escape(id)}"]`);
      if(indicator)indicator.hidden=gain!==0;
      const output=$(`#mix-value-${CSS.escape(id)}`),slider=$(`#mix-${CSS.escape(id)}`);
      if(output)output.textContent=gain;
      if(slider)slider.value=gain;
      (gain===0?releases:activations).push([id,gain]);
    }
    if(role==='bass'&&previous.bass>0&&value===0)liveBassLevels.set(liveIndex,previous.bass);
    updateLiveTools();
    if(current)Promise.all(releases.map(([id,gain])=>current.setGain(id,gain))).then(()=>{
      if(mixer===current)return Promise.all(activations.filter(([id,gain])=>liveSettings[liveIndex].levels[id]===gain)
        .map(([id,gain])=>current.setGain(id,gain)));
    }).catch(error=>showToast(error.message));
    scheduleLiveMixSave();
  }
  if(event.target.id==='click-volume'&&liveSong?.id===liveEntries[liveIndex]){
    const volume=Number(event.target.value);$('#click-volume-value').textContent=String(volume);
    liveSettings[liveIndex].click={...liveSettings[liveIndex].click,volume};mixer?.setClick(liveSettings[liveIndex].click);
    updateLiveTools();
    scheduleLiveMixSave();
  }
  if(event.target.id==='seek'&&liveSong&&mixer)Promise.resolve(mixer.seek(Number(event.target.value)/1000*mixer.duration)).catch(error=>showToast(error.message));
});
document.addEventListener('vf-lyrics-status',()=>{
  for(const id of [...awaitingLyricsCatalog])scheduleLyricsAlign(id);
  if(view==='songs'&&selectedSongId)paintLyricsAlign(selectedSongId);
  for(const [id,request] of lyricRequests){
    const info=globalThis.VFModelSetup?.lyricProfiles?.().find(p=>p.id===request.profile);
    if(info?.available && !request.installed)scheduleLyricsAlign(id);
  }
  if(view==='songs'&&selectedSongId)scheduleLyricsAlign(selectedSongId);
});
document.addEventListener('vf-base-model-ready',()=>refresh().catch(error=>showToast(error.message)));
document.addEventListener('change',async event=>{
  if(event.target.id==='track-recalculation-model'){
    if(activeTrackRecalculation){
      const st=activeTrackRecalculation, song=songById(st.songId);
      st.modelId=event.target.value;
      vfChoiceHelp($('#track-recalculation-panel'),trackRecalculationModels(st.focusRole,song),song);
    }
    return;
  }
  if(event.target.dataset.trackRecalcRole){
    const state=activeTrackRecalculation,role=event.target.dataset.trackRecalcRole;
    if(!state||!trackRecalculationVisible(state)||state.busy||state.job?.status!=='ready'||
      !trackRecalculationCandidates(state.job).some(candidate=>candidate.id===role))return;
    if(event.target.checked)state.selected.add(role);
    else state.selected.delete(role);
    updateTrackRecalculationSave(state);
    return;
  }
  if(event.target.id==='mp3-model'||event.target.id==='youtube-direct-model'){
    event.target.dataset.selectedProfile=event.target.value;
    if(event.target.id==='mp3-model')renderMp3Availability();
    else renderPreparationModel('youtube-direct-model',false,false);
    return;
  }
  if(event.target.dataset.gain||event.target.id==='click-volume'){await flushLiveMix();return}
  if(event.target.id==='mp3-file'){chooseLocalSong();return}
  if(event.target.id==='track-split-model'){trackSplit.modelId=event.target.value;trackSplit.consent=false;renderTrackSplit();return}
  if(event.target.id==='track-split-consent'){trackSplit.consent=event.target.checked===true;renderTrackSplit();return}
  try{
  if(event.target.id==='acquire-add-setlist'){
    acquireAddToSetlist=event.target.checked;
    $('#acquire-setlist-options').hidden=!acquireAddToSetlist;
  }
  if(event.target.id==='acquire-setlist-picker')acquireSetlistId=event.target.value;
  if(event.target.id==='setlist-picker'||event.target.id==='prepare-setlist-picker'){
    if(event.target.id==='setlist-picker'&&event.target.value==='__delete__'){
      event.target.value=selectedId;
      const current=currentSetlist();if(!current)return;
      if(!vfConfirm(tr('Eliminare questa scaletta? I brani resteranno nella Libreria.')))return;
      if(saveTimer)await saveSetlist(current);
      await saveQueue.catch(()=>{});
      const result=await api('/api/setlist-delete',{method:'POST',body:JSON.stringify({id:current.id})});
      selectedId=result.selectedSetlist||null;
      await refresh();
      return;
    }
    if(saveTimer&&currentSetlist())await saveSetlist(currentSetlist());
    selectedId=event.target.value;
    await api('/api/select-setlist',{method:'POST',body:JSON.stringify({id:selectedId})});
    data.selectedSetlist=selectedId;
    if(view==='scalette')renderSetlists();else renderPrepareSidebar();
  }
  if(event.target.id==='live-setlist-picker'){
    const next=data.setlists.find(item=>item.id===event.target.value);
    if(!next?.songIds.length){event.target.value=currentSetlist()?.id||selectedId;return showToast(tr('La scaletta è vuota'))}
    setLiveQueue(false);
    cancelLiveTransition();cancelLiveTempo();++liveLoadGeneration;stopMixer();
    $('#live-transition-status').textContent='';
    await flushLiveMix();
    selectedId=next.id;
    await api('/api/select-setlist',{method:'POST',body:JSON.stringify({id:selectedId})});
    data.selectedSetlist=selectedId;
    await openLive(next);
  }
  if(event.target.id==='live-transition-seconds'&&!event.target.closest('dialog')){
    const seconds=event.target.valueAsNumber;
    if(Number.isInteger(seconds)&&seconds>=0&&seconds<=60){
      liveWidgetLayout.transitionSeconds=seconds;
      saveLiveWidgetLayout();
    }else event.target.value=liveWidgetLayout.transitionSeconds;
  }
  if(event.target.id==='base-enabled'&&liveSong){
    cancelLiveTransition();cancelLiveTempo();++liveLoadGeneration;++voiceGeneration;await Promise.all([stopVoice(),stopMixer()]);liveSettings[liveIndex]={...liveSettings[liveIndex],base:event.target.checked};
    saveSetlist({...currentSetlist(),settings:liveSettings}).catch(error=>showToast(error.message));renderLive();
    primeLiveAudio().catch(error=>showToast(error.message));
  }
  if(event.target.id==='voice-language'&&liveSong){
    cancelLiveTransition();++liveLoadGeneration;++voiceGeneration;await Promise.all([stopVoice(),stopMixer()]);liveSettings[liveIndex]={...liveSettings[liveIndex],voiceLanguage:event.target.value};
    saveSetlist({...currentSetlist(),settings:liveSettings}).catch(error=>showToast(error.message));renderLive();
    primeLiveAudio().catch(error=>showToast(error.message));
  }
  if((event.target.id==='live-speed'||event.target.id==='live-key')&&liveSong?.id===liveEntries[liveIndex]){
    if(mixer?.context && mixer.countInUntil>mixer.context.currentTime){
      renderLive();
      return;
    }
    let delta=Number($('#live-speed').value);
    if(event.target.id==='live-speed' && Math.abs(delta)<=2){delta=0;$('#live-speed').value='0';$('#live-speed-value').textContent='0%'}
    const speed=Math.round((1+delta/100)*100)/100,key=Number($('#live-key').value);
    liveSettings[liveIndex]={...liveSettings[liveIndex],speed,key};
    if(mixer instanceof StreamingStemMixer&&mixer.engine){
      await mixer.setPlayback(mixer.fixed?1:speed,key);
      $('#live-duration').textContent=duration(mixer.duration);$('#time-total').textContent=duration(mixer.duration);
      updateLiveBeatStatus(liveSettings[liveIndex].click,speed);
      updateLiveTools();
    }else if(!liveTransition){await stopMixer();renderLive();primeLiveAudio().catch(error=>showToast(error.message))}
    saveSetlist({...currentSetlist(),settings:liveSettings}).catch(error=>showToast(error.message));
  }
  if(['click-enabled','click-continuous','click-bpm','click-offset'].includes(event.target.id)&&liveSong?.id===liveEntries[liveIndex]){
    if(event.target.id==='click-enabled' && event.target.checked)$('#click-continuous').checked=true;
    const click={enabled:$('#click-enabled').checked,volume:Number($('#click-volume').value),
      bpm:Math.max(40,Math.min(240,Math.round((Number($('#click-bpm').value)||120)*100)/100)),
      offset:Math.max(0,Math.min(10,Math.round((Number($('#click-offset').value)||0)*100)/100)),
      auto:['click-bpm','click-offset'].includes(event.target.id)?false:liveSettings[liveIndex].click.auto,
      ...(!['click-bpm','click-offset'].includes(event.target.id)&&liveSettings[liveIndex].click.doubleTime?{doubleTime:true}:{}),
      ...(liveSettings[liveIndex].click.phaseTrimMs?{phaseTrimMs:liveSettings[liveIndex].click.phaseTrimMs}:{}),
      detected:liveSettings[liveIndex].click.detected,continuous:$('#click-continuous').checked};
    $('#click-bpm').value=String(click.bpm);$('#click-offset').value=String(click.offset);
    updateLiveBeatStatus(click,liveSettings[liveIndex].speed);
    if($('#click-use-map'))$('#click-use-map').hidden=click.auto;
    liveSettings[liveIndex].click=click;mixer?.setClick(click);
    updateLiveTools();
    const current=mixer;
    if(current&&!current.fixed&&!current.loading&&click.enabled&&click.auto){
      if(!click.detected){
        if(data.capabilities?.beatMap)await loadPreparedLiveBeatMap(current,true);
        else await detectAutomaticLiveClick(current);
      }
      if(mixer===current&&!data.capabilities?.beatMap)refineLiveBeatMap(current);
    }
    saveSetlist({...currentSetlist(),settings:liveSettings}).catch(error=>showToast(error.message));
  }
  }catch(error){showToast(error.message);if(view==='live')renderLive()}
});
document.addEventListener('keydown',event=>{if(event.key==='Enter'&&event.target.id==='song-single'){event.preventDefault();findSong().catch(error=>showToast(error.message))}});
// The Windows launcher owns the save dialog and the selected destination.
const vfExportRequests = new Map();
let vfExportSequence = 0;
if (window.chrome?.webview) window.chrome.webview.addEventListener('message', event => {
  const message = event.data;
  if (!message || message.type !== 'vf-export-result') return;
  const pending = vfExportRequests.get(message.id);
  if (!pending) return;
  vfExportRequests.delete(message.id);
  pending(message);
});
function vfExportMessage(action, fields = {}) {
  return new Promise(resolve => {
    const id = `vf-export-${++vfExportSequence}`;
    vfExportRequests.set(id, resolve);
    window.chrome.webview.postMessage({type:'vf-export', action, id, ...fields});
  });
}
async function vfSaveExport(kind, create) {
  if (!window.chrome?.webview) return create();
  const choice = await vfExportMessage('choose', {kind});
  if (choice.status === 'cancelled') return null;
  if (choice.status !== 'ok') throw new Error(tr('Errore'));
  try {
    const result = await create();
    const copied = await vfExportMessage('copy', {token:choice.value, source:result.path});
    if (copied.status !== 'ok') throw new Error(tr('Errore'));
    return {...result, path:copied.value};
  } catch (error) {
    await vfExportMessage('cancel', {token:choice.value});
    throw error;
  }
}
$('#export-archive').addEventListener('click',async()=>{
  const button=$('#export-archive'),status=$('#transfer-state');
  button.disabled=true;status.textContent=tr('Preparo il file con tutti i brani…');
  try{
    const result=await vfSaveExport('archive',()=>api('/api/archive-export',{method:'POST',body:'{}'}));
    if (!result) { status.textContent=''; return; }
    status.textContent=`${tr('Archivio pronto:')} ${result.path}`;
    showToast(tr('File: {{songs}} brani; {{setlists}} scalette.',{songs:result.songs,setlists:result.setlists}));
  }catch(error){status.textContent=error.message}
  finally{button.disabled=false}
});
function acceptedTransferFormats(){
  const capabilities=data.capabilities;
  return [
    ...(capabilities?.archiveImport===true?['.vfarchive']:[]),
    ...(capabilities?.setlistImport===true?['.vfset']:[]),
    ...(capabilities?.referenceSetlistImport===true?['.vflist']:[]),
  ];
}
$('#import-transfer').addEventListener('click',()=>{
  const file=$('#transfer-file');
  if(data.experimental===true){
    const formats=acceptedTransferFormats();
    if(!formats.length){
      $('#transfer-state').textContent=tr('Importazione archivio non disponibile in questa versione.');
      return;
    }
    file.accept=formats.join(',');
  }
  file.click();
});
function uploadTransfer(file,status){
  return new Promise((resolve,reject)=>{
    const request=new XMLHttpRequest();
    request.open('POST','/api/transfer-import');
    request.setRequestHeader('Content-Type','application/zip');
    request.upload.onprogress=event=>{
      if(event.lengthComputable&&event.total>0){const mb=Math.round(event.loaded/1024/1024),total=Math.round(event.total/1024/1024);status.textContent=`${tr('Trasferimento')} ${mb} / ${total} MB · ${Math.round(event.loaded/event.total*100)}%`}
    };
    request.upload.onload=()=>{status.textContent=tr('File ricevuto. Unisco brani e scalette…')};
    request.onerror=()=>reject(Error(tr('Trasferimento interrotto')));
    request.onload=()=>{let body;try{body=JSON.parse(request.responseText)}catch{return reject(Error(tr('Risposta non valida')))}request.status>=200&&request.status<300?resolve(body):reject(Error(body.error||tr('Importazione non riuscita')))};
    request.send(file);
  });
}
$('#transfer-file').addEventListener('change',async event=>{
  const file=event.target.files?.[0];if(!file)return;
  const status=$('#transfer-state'),button=$('#import-transfer');
  if(data.experimental===true&&!acceptedTransferFormats().some(format=>file.name.toLowerCase().endsWith(format))){
    const formats=acceptedTransferFormats().join(', ');
    status.textContent=formats?`${tr('Scegli un file VoiceFollowing')} (${formats}).`:tr('Importazione archivio non disponibile in questa versione.');
    event.target.value='';
    return;
  }
  button.disabled=true;status.classList.add('busy');status.textContent=tr('Importo brani e scalette…');
  try{
    const result=await uploadTransfer(file,status);
    await refresh();
    if(result.selectedSetlist){selectedId=result.selectedSetlist;data.selectedSetlist=selectedId;queueBeatPreparation(currentSetlist()?.songIds||[]);render()}
    status.textContent=result.kind==='reference'
      ?`${tr('Scaletta importata.') } ${result.missingIds?.length?`${result.missingIds.length} ${tr('brani mancanti: scegli quando scaricarli.')}`:tr('Tutti i brani sono già in Libreria.')}`
      :tr('Importazione: {{songs}} brani, {{setlists}} scalette; {{skipped}} titoli già presenti non duplicati.',{songs:result.songsAdded,setlists:result.setlistsAdded,skipped:result.songsSkipped});
    if(result.kind==='reference'&&result.missingIds?.length&&
       (data.experimental!==true||data.capabilities?.sourcePrepare===true)){
      importedMissingIds=result.missingIds.filter(id=>data.pendingSongs?.[id]);
      acquireDraft=importedMissingIds.map(id=>{const song=data.pendingSongs[id];return [song.artist,song.title].filter(Boolean).join(' - ')}).join('\n');
      await navigate('songs');
    }
    showToast(tr('Archivio aggiornato'));
  }catch(error){status.textContent=error.message}
  finally{button.disabled=false;status.classList.remove('busy');event.target.value=''}
});
window.addEventListener('beforeunload',()=>{cancelLiveTransition();++liveLoadGeneration;stopVoice().catch(()=>{});stopMixer()});
$('#youtube-direct')?.addEventListener('submit',previewYoutubeDirect);
$('#youtube-direct-prepare')?.addEventListener('click',submitYoutubeDirect);
$('#web-consent').onclick=()=>$('#studio-models').click();
$('#youtube-direct-input').addEventListener('keydown',e=>{
  if(e.key==='Enter'&&(e.ctrlKey||e.metaKey)&&!e.isComposing){e.preventDefault();if(!youtubeSearch&&!youtubeSubmitting)webPanel.requestSubmit()}
});
$('#youtube-direct-results')?.addEventListener('keydown',event=>{
  if(event.key==='Enter'&&event.target.matches('input'))event.preventDefault();
});
$('#youtube-direct-input')?.addEventListener('input',()=>{
  clearYoutubePreview();
  renderYoutubeDirect();
});
// Keep transport reachable while the musician scrolls the lyrics.
function centerStageLine(smooth=false){
  const panel=$('#lyrics-panel'),line=panel.querySelector('[data-line="'+activeLyric+'"]');
  if(!line)return;
  line.classList.add('active');
  const top=line.getBoundingClientRect().top-panel.getBoundingClientRect().top;
  panel.scrollTo({top:panel.scrollTop+top-(panel.clientHeight-line.offsetHeight)/2,
    behavior:smooth&&!matchMedia('(prefers-reduced-motion: reduce)').matches?'smooth':'auto'});
}
function setStageMix(open){
  $('#stage-side').hidden=!open;
  $('#stage-mix').setAttribute('aria-expanded',String(open));
  $('#view-live').classList.toggle('mix-open',open);
  if(open){
    if(matchMedia('(max-width: 899px)').matches)setLiveQueue(false);
    $('.live-playback-menu').open=false;
  }
  centerStageLine();
}
let stageScale=0;
try{stageScale=Math.max(-2,Math.min(5,parseInt(localStorage.getItem('vf-stage-scale'),10)||0))}catch{}
function sizeStage(delta){
  stageScale=Math.max(-2,Math.min(5,stageScale+delta));
  $('#lyrics-panel').style.setProperty('--stage-adjust',stageScale*3+'px');
  vfFlow($('#lyrics-panel'));
  $('#stage-smaller').disabled=stageScale===-2;
  $('#stage-larger').disabled=stageScale===5;
  if(delta)try{localStorage.setItem('vf-stage-scale',String(stageScale))}catch{}
  centerStageLine();
}
$('#stage-smaller').onclick=()=>sizeStage(-1);
$('#stage-larger').onclick=()=>sizeStage(1);
$('#stage-mix').onclick=event=>{
  const open=$('#stage-side').hidden;
  setStageMix(open);
  if(open&&!event.detail)$('#stage-mix-close').focus({preventScroll:true});
};
$('#stage-mix-close').onclick=()=>{setStageMix(false);$('#stage-mix').focus()};
$('#stage-queue').onclick=event=>{
  const open=!$('#view-live').classList.contains('queue-open');
  setLiveQueue(open);
  if(open&&!event.detail)$('#live-setlist-widget .current')?.focus({preventScroll:true});
};
$('#quick-bass').onclick=toggleLiveBass;
$('#quick-click').onclick=()=>{
  const level=$('#click-volume');
  if(Number(level.value)===0){
    level.value=35;
    level.dispatchEvent(new Event('input',{bubbles:true}));
    if($('#click-enabled').checked)return;
  }
  $('#click-enabled').click();
};
// Spin buttons and blur edit a draft only. A single explicit action starts the render.
function paintLiveTempoTarget(){
  const field=$('#live-fixed-bpm'),button=$('#live-mode-b'),fixed=liveTempoBySlot.get(liveIndex);
  const draft=Boolean(field.dataset.edited)&&!liveTempoPending&&field.value!==String(fixed?.bpm??'');
  button.textContent=tr(draft?'B · Applica':'B · Tempo fisso');
  button.title=tr('B · Tempo fisso')+(fixed?' · '+fixed.bpm+' BPM':'');
  button.classList.toggle('has-draft',draft);
}
function discardLiveTempoTarget(){
  if(liveTempoPending?.committing)return;
  cancelLiveTempo();
  const field=$('#live-fixed-bpm');
  field.value=String(liveTempoBySlot.get(liveIndex)?.bpm??'');
  delete field.dataset.edited;
  $('#live-tempo-status').textContent='';
  updateLiveTools();
}
$('#live-mode-a').onclick=()=>{
  if($('#live-fixed-bpm').dataset.edited)discardLiveTempoTarget();
  void switchLiveTempo('a');
};
function chooseFixedLiveTempo(){
  const field=$('#live-fixed-bpm');
  if(field.disabled||!field.reportValidity())return;
  void switchLiveTempo('b',field.value?field.valueAsNumber:null);
}
$('#live-mode-b').onclick=chooseFixedLiveTempo;
$('#live-fixed-bpm').oninput=event=>{
  event.target.dataset.edited='true';
  $('#live-tempo-status').textContent='';
  paintLiveTempoTarget();
};
$('#live-fixed-bpm').onkeydown=event=>{
  if(event.key==='Escape'){
    event.preventDefault();
    event.stopPropagation();
    discardLiveTempoTarget();
  }
  if(event.key==='Enter'){event.preventDefault();chooseFixedLiveTempo()}
};
$('#live-tempo-cancel').onclick=discardLiveTempoTarget;

document.addEventListener('keydown',e=>{
  if(view!=='live'||e.key!=='Escape')return;
  const prompt=$('#live-setlist-widget .queue-change');
  if(prompt&&!prompt.hidden)prompt.querySelector('[data-cancel-slot]').click();
  else if($('#view-live').classList.contains('queue-open')){setLiveQueue(false);$('#stage-queue').focus()}
  else if($('.live-playback-menu').open){
    $('.live-playback-menu').open=false;
    $('.live-playback-menu summary').focus();
  }
  else if(!$('#stage-side').hidden){setStageMix(false);$('#stage-mix').focus()}
  else if(liveTempoPending||$('#live-fixed-bpm').dataset.edited)discardLiveTempoTarget();
});
// Tabbing out of a floating panel should reveal the next focused control.
document.addEventListener('focusin',e=>{
  if(view!=='live'||!e.target.matches(':focus-visible'))return;
  if($('#view-live').classList.contains('queue-open')&&!e.target.closest('#live-setlist-widget,#stage-queue'))setLiveQueue(false);
  if(!$('#stage-side').hidden&&matchMedia('(max-width: 1189px)').matches&&!e.target.closest('#stage-side,#stage-mix'))setStageMix(false);
  if(!e.target.closest('.live-playback-menu'))$('.live-playback-menu').open=false;
});
document.addEventListener('pointerdown',e=>{
  if(view!=='live')return;
  if(!e.target.closest('.live-playback-menu'))$('.live-playback-menu').open=false;
  if($('#view-live').classList.contains('queue-open')&&!e.target.closest('#live-setlist-widget,#stage-queue'))setLiveQueue(false);
  if(!$('#stage-side').hidden&&matchMedia('(max-width: 899px)').matches&&!e.target.closest('#stage-side,#stage-mix'))setStageMix(false);
});
sizeStage(0);
const intakeBox=$('#studio-intake'),filePanel=$('.mp3-import'),webPanel=$('#youtube-direct');
let sourceTab='';

$('#youtube-direct-input').setAttribute('aria-keyshortcuts','Control+Enter Meta+Enter');
intakeBox.append(filePanel,webPanel);
const studioIcons=['M9 18V5l11-2v13M9 18a3 3 0 1 1-3-3h3m11 1a3 3 0 1 1-3-3h3','M9 6h12M9 12h12M9 18h8M3 6h1M3 12h1M3 18h1','M4 10v4m4-8v12m4-16v20m4-16v12m4-8v4','M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7','M3 5h7l2 3h9v12H3Z','M4 6h7m4 0h5M4 12h2m4 0h10M4 18h9m4 0h3M11 4v4M7 10v4m7 2v4'];
document.querySelectorAll('.main-nav button,.studio-menu button').forEach((b,i)=>{
  b.style.setProperty('--icon','url("data:image/svg+xml,'+encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="'+studioIcons[i]+'" stroke="white" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>')+'")');
});
$('#score').setAttribute('d',Array.from({length:105},(_,i)=>{
 const h=3+Math.pow(Math.sin(i*.065),2)*Math.abs(Math.cos(i*.32))*51+6*Math.abs(Math.cos(i));
 return 'M'+(8+6*i)+' '+(65-h)+'v'+2*h
}).join(' '));
$('#view-songs').append($('.songs-experiment'));
function studioUpdate(){
  const local=sourceTab==='file',web=sourceTab==='web';
  $('#first-song').hidden=!!data.library.length||!!sourceTab;
  intakeBox.hidden=!sourceTab;
  filePanel.hidden=!local;
  if(local)filePanel.open=true;
  webPanel.hidden=!web||data.capabilities?.youtubeDirect!==true;
  $('#new-file').setAttribute('aria-pressed',String(local));
  $('#new-web').setAttribute('aria-pressed',String(web));
  $('#intake-title').textContent=tr(web?'Cerca su YouTube':'File locale');
  $('#first-web').hidden=data.capabilities?.youtubeDirect!==true;
  for(const [sel,key] of [['#first-song h2','Quale brano vuoi provare?'],['#first-file','Scegli un file'],['#first-web','Cerca su YouTube'],['#first-archive','Importa archivio']])$(sel).textContent=tr(key);
  const msg=$('#studio-message');
  msg.textContent=web&&webPanel.hidden?'Ricerca online non disponibile in questa sessione. Puoi importare un file locale.':
    !data.capabilities?.mp3Prepare&&!vfLazyAudio(data)?'Per separare le tracce apri Modelli. Puoi importare il solo originale se disponibile.':'';
  msg.hidden=!msg.textContent;
  $('#studio-add').textContent=tr('Cestino')||'Cestino';
  $('#songs-title').textContent=tr('Brani');

}
function intake(tab){
  $('#view-songs').dispatchEvent(new Event('vf:reset'));
  sourceTab=tab;studioUpdate();if(!tab)queueMicrotask(()=>$('.vfIdeas')?.vfRun());
  if(tab!=='web')for(const preview of webPanel.querySelectorAll('[data-preview-source][aria-expanded="true"]'))preview.click();
  if(tab){
    intakeBox.scrollTop=0;
    if(tab==='web'&&!webPanel.hidden)$('#youtube-direct-input').focus();
    if(tab==='file')$('#mp3-file').focus({preventScroll:true});
  }else if(intakeBox.contains(document.activeElement)||document.activeElement===document.body){
    const target=$('#first-song').hidden?$('.songMenus details:first-child summary'):$('#first-file');
    target?.focus({preventScroll:true});
  }
}
document.addEventListener('vf-demand-changed',()=>{
  if(!data?.capabilities)return;
  renderMp3Availability();renderYoutubeDirect();renderTrackRecalculation();
});
document.addEventListener('vf-video-choice',renderYoutubeDirect);
$('#new-file').onclick=()=>intake(sourceTab==='file'?'':'file');
$('#new-web').onclick=()=>intake(sourceTab==='web'?'':'web');
$('#intake-close').onclick=()=>intake('');
$('#first-file').onclick=()=>{intake('file');$('#mp3-file').click()};
$('#first-web').onclick=()=>intake('web');
$('#first-archive').onclick=()=>$('#new-archive').click();
$('#studio-add').textContent='Cestino';
$('#studio-add').onclick=async()=>{if(view!=='songs')await navigate('songs');const trash=$('.songs-trash');trash.open=true;trash.scrollIntoView({block:'start'});trash.querySelector('summary').focus()};
$('#studio-archive').onclick=async()=>{await navigate('scalette');const m=$('.setlists-heading details');m.open=true;m.querySelector('summary').focus()};
$('#new-archive').onclick=()=>{navigate('scalette').then(()=>$('#import-transfer').click())};

initLiveSetlistWidget();
function translateMenus(){
 for(const e of document.querySelectorAll('[data-menu-label]'))e.textContent=tr(e.dataset.menuLabel)||e.dataset.menuLabel;
}
window.vfRenderLocale=()=>{
 unloadSongTempo();
  vfRefreshFileLabels();
 render();
 translateMenus();
 vfPoll();
};
window.addEventListener('hashchange',()=>{
  if(vfStarted && !vfGate && view==='songs' && !document.querySelector('dialog[open]') &&
     /^#(?:brano|prova)\//.test(location.hash))void openRehearsalBookmark();
});
window.vfBoot=Promise.resolve(window.vfI18nReady).catch(()=>{}).then(vfStartup).catch(error=>{
  document.documentElement.removeAttribute("data-vf-start");
  showToast(`${tr('VoiceFollowing non si apre:')} ${error.message}`);
});
setInterval(()=>{if(data.jobs.some(item=>item.status==='running'))refresh().catch(()=>{})},3500);
setInterval(()=>checkUpdateStatus().catch(()=>{}),60000);

// Track tools operate on a private candidate. Only an explicit save can change the song.
function vfDeskActions(song,role){
  const modes={clean:[],extract:[],mix:[]};
  if(data.capabilities?.trackRecalculate!==true)return modes;
  for(const [from,to,id] of data.capabilities.studioFilters||[]){
    if(from!==role||!Object.hasOwn(labels,to))continue;
    const profile=(id.startsWith('studio-')?data.studioProfiles:data.separationProfiles)?.find(p=>p.id===id);
    if(profile)modes[from===to?'clean':'extract'].push({...profile,from,to});
  }
  // An original-only song still needs a way to make its first stems.
  const source=['audio','original'].includes(role)?null:role;
  modes.mix=trackRecalculationModels(source,song).filter(m=>!m.to);
  // A local model is always preferred over asking for a download.
  for(const options of Object.values(modes))options.sort((a,b)=>Number(!!b.available)-Number(!!a.available));
  return modes;
}
function vfDeskReference(song,job,role){
  if(song.tracks.some(t=>t.id===role))return role;
  if(job.sourceRole&&song.tracks.some(t=>t.id===job.sourceRole))return job.sourceRole;
  return song.tracks.some(t=>t.id==='original')?'original':'audio';
}
function vfDeskPayload(song,choice){
  const payload={songId:song.id,modelId:choice.id,autoAdd:false};
  if(choice.from&&choice.to)Object.assign(payload,{sourceRole:choice.from,targetRole:choice.to});
  return payload;
}
function vfDeskModelName(choice){
  if(choice.id==='scnet_int8')return 'SCNet';
  if(choice.id==='cpu6')return 'Demucs 6';
  return 'BS-RoFormer · '+tr(labels[choice.to]||choice.to);
}
function vfDeskModelInfo(choice){
  const bytes=Number(globalThis.VFModelSetup?.offer?.(choice.id)||choice.download?.totalBytes||choice.totalBytes);
  const size=bytes>0?' · '+Math.ceil(bytes/1e6)+' MB':'';
  if(choice.available)return {enabled:true,caption:tr('Crea prova'),note:tr('Installato')+size};
  if(vfModelReady(choice))return {enabled:true,caption:tr('Scarica e prova'),note:tr('Da scaricare')+size};
  const reason=globalThis.VFModelSetup?.problem?.(choice.id)||choice.reason||vfProfileIssue(choice);
  return {enabled:false,caption:tr('Crea prova'),note:tr(reason)+size};
}
function vfDeskFamily(role){
  if(['synth','organ','piano'].includes(role))return 'Tastiere';
  if(['accordion','harmonica'].includes(role))return 'Ance libere';
  if(['brass','frenchhorn','trumpet','trombone','tuba'].includes(role))return 'Ottoni';
  if(['woodwind','flute','oboe','clarinet','saxophone','bassoon'].includes(role))return 'Legni';
  if(['strings','viola','violin','cello','doublebass'].includes(role))return 'Archi';
  if(['percussion','kick','snare','toms','hh','congas','tambourine','timpani'].includes(role))return 'Percussioni';
  if(role.endsWith('guitar'))return 'Chitarre';
  return '';
}
function vfDeskTargetList(select,choices,current){
  const groups=new Map(),seen=new Set();
  for(const {to} of choices){
    if(seen.has(to))continue;
    seen.add(to);
    const group=choices.length>7?vfDeskFamily(to):'';
    if(group&&!groups.has(group)){
      const opt=document.createElement('optgroup');
      opt.label=tr(group);groups.set(group,opt);
    }
    const option=new Option(tr(labels[to]||to),to);
    (groups.get(group)||select).append(option);
  }
  select.append(...groups.values());
  select.value=seen.has(current)?current:choices[0].to;
}
// Keep the waveform bounded. A five-minute stereo WAV is already ~53 MB.
// Read the PCM progressively instead of creating a second decoded copy in RAM.
async function vfDeskPeaks(url,signal){
  const response=await fetch(url,{signal});
  const size=Number(response.headers.get('Content-Length'));
  if(!response.ok||!size||size>200*1024*1024){
    await response.body?.cancel().catch(()=>{});
    throw Error('audio');
  }
  const peaks=new Float32Array(400);
  const reader=response.body.getReader();
  try{
    let header=new Uint8Array(),done=false;
    while(header.length<4096&&!done){
      const chunk=await reader.read();done=chunk.done;
      if(chunk.value){
        const buf=new Uint8Array(header.length+chunk.value.length);
        buf.set(header);buf.set(chunk.value,header.length);header=buf;
      }
    }
    const h=new DataView(header.buffer);
    if(header.length>=44&&h.getUint32(0)===0x52494646&&h.getUint32(8)===0x57415645){
      let start=0,length=0,stereo=false;
      for(let p=12;p+8<=header.length&&!start;){
        const id=h.getUint32(p),n=h.getUint32(p+4,true);
        if(id===0x666d7420&&n>=16)stereo=h.getUint16(p+8,true)===1&&h.getUint16(p+10,true)===2&&h.getUint16(p+22,true)===16;
        if(id===0x64617461){start=p+8;length=n}
        p+=8+n+(n&1);
      }
      if(!stereo||!length||start+length>size)throw Error('PCM');
      let offset=0;
      const sample=chunk=>{
        const values=new DataView(chunk.buffer,chunk.byteOffset,chunk.byteLength);
        for(let i=Math.max(0,Math.ceil((offset-start)/16))*16+start-offset;
            i+4<=chunk.length&&offset+i<start+length;i+=16){
          const index=Math.floor((offset+i-start)*peaks.length/length);
          peaks[index]=Math.max(peaks[index],Math.abs(values.getInt16(i,true))/32768,Math.abs(values.getInt16(i+2,true))/32768);
        }
        offset+=chunk.length;
      };
      sample(header);
      while(!done&&offset<start+length){
        const chunk=await reader.read();done=chunk.done;if(chunk.value)sample(chunk.value);
      }
      if(offset<start+length)throw Error('PCM');
    }else{
      const limit=24*1024*1024;
      if(size>limit)throw Error('audio');
      const parts=[header];let read=header.length;
      while(!done){
        const chunk=await reader.read();done=chunk.done;
        if(chunk.value){
          read+=chunk.value.length;if(read>limit)throw Error('audio');
          parts.push(chunk.value);
        }
      }
      if(signal.aborted)throw Error('audio');
      const buffer=await new OfflineAudioContext(1,1,8000).decodeAudioData(await new Blob(parts).arrayBuffer());
      const a=buffer.getChannelData(0);
      for(let i=0;i<a.length;i++){
        const index=Math.floor(i*peaks.length/a.length);
        peaks[index]=Math.max(peaks[index],Math.abs(a[i]));
      }
    }
    return peaks;
  }finally{await reader.cancel().catch(()=>{})}
}
// The engine already owns the recordings. Keep only validated references in this view.
function vfTrialRows(song,records){
  const lanes=new Map(song.tracks.map(t=>[t.id,[]])),seen=new Set();
  for(const job of records){
    if(job?.songId!==song.id||job.status!=='ready'||!trackRecalculationJobPath(job)||seen.has(job.id))continue;
    seen.add(job.id);
    for(const c of trackRecalculationCandidates(job)){
      if(job.targetRole&&job.targetRole!==c.id)continue;
      const url=trackRecalculationUrl(job,c);
      const role=lanes.has(c.id)?c.id:lanes.has(job.sourceRole)?job.sourceRole:
        lanes.has('original')?'original':lanes.has('audio')?'audio':lanes.has('other')?'other':song.tracks[0]?.id;
      if(url&&lanes.has(role)&&!lanes.get(role).some(t=>t.url===url))
        lanes.get(role).push({role,id:c.id,url,job,digest:c.contentSha256});
    }
  }
  for(const lane of lanes.values()){
    const distinct=new Map();
    lane.sort((a,b)=>a.job.id.localeCompare(b.job.id));
    for(const t of lane){
      const fingerprint=/^[0-9a-f]{64}$/.test(t.digest||'')?t.id+':'+t.digest:t.url;
      const first=distinct.get(fingerprint);
      if(first){
        t.number=first.number;t.duplicate=true;first.copies++;
      }else{
        t.number=distinct.size+1;t.copies=1;distinct.set(fingerprint,t);
      }
    }
  }
  return lanes;
}
function vfDeskBadge(songId,job){
  const enter=document.querySelector('.vfEnter');
  if(!enter||enter.dataset.songWork!==songId)return;
  enter.onTrialChange?.(job);
  const complete=document.querySelector('button[data-complete-song="'+songId+'"]');
  if(complete)complete.hidden=trackRecalculationPending(job);
  enter.hidden=!trackRecalculationPending(job);
  enter.textContent=tr('Vedi prova')+(enter.hidden||!job.progress?'':' · '+job.progress+'%');
}
function mountStudio(song,tracks,strip){
 const waits=new Map();
 const observer=new MutationObserver(()=>{
  if(!tracks.isConnected){observer.disconnect();return}
  for(const panel of tracks.querySelectorAll('.track-split-panel:not([hidden])')){
   const meter=panel.querySelector('progress'),job=panel.id==='track-split-panel'?trackSplit.job:activeTrackRecalculation?.job;
   if(!meter||!job?.id||meter.closest('.vfWork')||meter.nextElementSibling?.classList.contains('vfTime'))continue;
   const val=meter.position,now=performance.now();
   if(!waits.has(job.id)||waits.get(job.id).val>val)waits.set(job.id,{val,now});
   const sample=waits.get(job.id),elapsed=(now-sample.now)/1000;
   const left=val>sample.val&&val<1&&elapsed>4?Math.ceil((1-val)*elapsed/(val-sample.val)):0;
   const hint=document.createElement('small');hint.className='vfTime deskWaiting';hint.textContent=val<0?'In lavorazione':Math.round(val*100)+'%'+(left>0?' · circa '+(left<60?left+' s':Math.ceil(left/60)+' min')+' rimanenti':'');meter.after(hint)
  }
 });
 observer.observe(tracks,{childList:true,subtree:true});
 const enter=document.createElement('button');
 enter.className='vfEnter';enter.type='button';enter.textContent=tr('Vedi prova');
 enter.disabled=song.available===false;enter.dataset.songWork=song.id;enter.hidden=true;
 const bar=document.createElement('div');bar.className='vfBar';bar.append(strip,enter);tracks.before(bar);
 const rows=[...tracks.querySelectorAll('.track-inspector-list>div')];
 const player=$('#track-preview-player');
 let last=0,keepTrials=false;
 const trials=new Map();
 let lanes=new Map(),painted='',version=0;
 const guitarTrialName=id=>({'guitar-consensus-v1':tr('Insieme'),'guitar-strum-v1':tr('Pennata'),'guitar-eighths-v1':tr('Fraseggio')})[id];
 const modelTitle=j=>guitarTrialName(j.modelId)?guitarTrialName(j.modelId)+' · SCNet + BS-RoFormer':j.modelId==='bass-continuity-v1'?tr('Continuità del basso')+' · SCNet':j.modelId==='cpu6'?'Demucs 6':j.modelId==='scnet_int8'?'SCNet':
   j.modelId?.startsWith('studio-')?'BS-RoFormer':j.modelId||tr('Prova');
 const displayRole=id=>tr(labels[id]||song.tracks.find(t=>t.id===id)?.label||id);
 function takeName(t,i){
   if(t.id==='guitar'&&guitarTrialName(t.job.modelId))return guitarTrialName(t.job.modelId);
   return (t.id===t.role?tr('Prova'):displayRole(t.id))+' '+(t.number||i+1);
 }
 function drawTrials(){
   const key=Array.from(trials.keys()).sort().join(',');
   if(key===painted)return;
   painted=key;
   lanes=vfTrialRows(song,trials.values());
   rows.forEach((row,i)=>{
     row.querySelector('.vfTrials')?.remove();
     const takes=lanes.get(song.tracks[i].id);
     if(!takes?.length)return;
     const group=document.createElement('span');
     group.className='vfTrials';group.setAttribute('role','group');
     group.setAttribute('aria-label',name(i)+' · '+tr('Prove'));
     takes.forEach((take,n)=>{
       if(take.duplicate)return; // All jobs remain individually manageable in the editor.
       const btn=document.createElement('button');
       btn.type='button';btn.className='vfTake';btn.dataset.trial=take.url;
       btn.dataset.description=[name(i),takeName(take,n),modelTitle(take.job)].join(' · ');
       const glyph=document.createElement('span');glyph.setAttribute('aria-hidden','true');
       const caption=document.createElement('span');caption.textContent=takeName(take,n);
       btn.dataset.takeRole=take.id;
       if(take.copies>1)btn.dataset.description+=' · '+take.copies+' '+tr('risultati identici');
       btn.append(glyph,caption);
       btn.onclick=e=>{
         e.stopPropagation();
         if(view!=='songs'||song.id!==selectedSongId||!btn.isConnected)return;
         last=i;
         if(player.dataset.vfOwner===song.id&&player.getAttribute('src')===take.url&&!player.paused){
           player.pause();return;
         }
         capturePosition();
         $('#song-preview-player')?.pause();
         player.dataset.vfRole=take.role;player.dataset.vfOwner=song.id;player.dataset.trial=take.url;
         $('#track-preview-name').textContent=btn.dataset.description;
         $('#track-preview-bar').hidden=false;
         cueAudition(player,song.id,take.url);
         player.vfButtons?.();
         player.play().then(()=>player.vfButtons?.()).catch(error=>{
           if(error.name==='AbortError'||player.getAttribute('src')!==take.url)return;
           showToast(tr('Anteprima non disponibile. Riprova.'));
           $('#track-preview-close')?.click();reloadTrials();
         });
       };
       group.append(btn);
     });
     row.querySelector('.track-row-actions').append(group);
   });
   player?.vfButtons?.();
 }
 function recordTrial(job){
   if(job?.songId!==song.id||!job.id)return;
   if(job.status==='ready')trials.set(job.id,job);
   else trials.delete(job.id);
 }
 function register(answer){
   keepTrials=answer.keepTrials===true;
   trials.clear();
   for(const j of answer.trials||[])recordTrial(j);
   recordTrial(answer.job);drawTrials();
 }
 enter.onTrialChange=job=>{version++;recordTrial(job);drawTrials()};
 function reloadTrials(){
   const n=++version;
   return api(endpoint).then(answer=>{
     if(!enter.isConnected||n!==version||$('#vfDesk'))return;
     register(answer);vfDeskBadge(song.id,answer.job);vfWatchJob(answer.job);
   }).catch(()=>{});
 }
 // Capture the active transport now. timeupdate is throttled and B uses a different clock.
 function capturePosition(){
  const stereo=$('#song-preview-player');
  if(player?.dataset.vfOwner===song.id&&!player.paused&&player.readyState)
   rememberAudition(song.id,player.currentTime);
  else if(songTempoPanel?.id===song.id&&stereo&&!stereo.ended&&(!stereo.paused||!auditionPositions.has(song.id)))
   rememberAudition(song.id,songTempoPanel.cursor());
 }
 const name=i=>tr(labels[song.tracks[i].id]||song.tracks[i].label);
 rows.forEach((row,i)=>{
  const actions=row.querySelector('.track-row-actions'),audition=actions.querySelector('[data-audition-track]');
  row.querySelector('strong').firstChild.textContent=name(i);
  audition.classList.add('vfListenTrack');audition.dataset.instrument=name(i);
  audition.title=tr('Ascolta')+' · '+name(i);audition.setAttribute('aria-label',audition.title);audition.textContent='▶';
  audition.addEventListener('click',()=>{capturePosition();last=i});
  for(const extra of actions.querySelectorAll('button:not([data-audition-track])'))extra.hidden=true;
  const edit=document.createElement('button');
  edit.className='button secondary vfEditTrack';edit.type='button';edit.textContent=tr('Modifica');
  edit.dataset.trackEdit=song.tracks[i].id;edit.setAttribute('aria-label',edit.textContent+' · '+name(i));
  edit.setAttribute('aria-haspopup','dialog');edit.disabled=enter.disabled;
  edit.onclick=()=>open(i,edit);
  actions.append(edit);
  if(song.tracks[i].id==='other'&&data.capabilities?.completeScan===true&&!enter.disabled)
    vfAttachComplete(row,song);
 });
 if(typeof vfInstallWaveforms==='function')vfInstallWaveforms(song,rows);
 if(player){
  if(!player.vfButtons){
   player.vfButtons=()=>{
    for(const b of document.querySelectorAll('.vfListenTrack')){
     const row=b.closest('[data-vf-row]');
     if(!row)continue;
     const src=player.getAttribute('src');
     const same=!!src&&selectedSongId===player.dataset.vfOwner&&b.dataset.auditionTrack===player.dataset.vfRole;
     const base=same&&src==='/media/'+encodeURIComponent(selectedSongId)+'/'+encodeURIComponent(player.dataset.vfRole)+'?speed=1&key=0';
     let current=base;
     for(const btn of row.querySelectorAll('.vfTake')){
       const on=same&&btn.dataset.trial===src;
       if(on)current=true;
       const heard=on&&!player.paused;
       btn.firstElementChild.textContent=heard?'Ⅱ':'▶';
       btn.setAttribute('aria-pressed',String(heard));btn.classList.toggle('is-cued',on);
       btn.title=tr(heard?'Pausa':'Ascolta')+' · '+btn.dataset.description;
       btn.setAttribute('aria-label',btn.title);
     }
     row.classList.toggle('vfCurrent',current);
     row.classList.toggle('vfHearing',current&&!player.paused);
     const playing=base&&!player.paused;
     b.textContent=playing?'Ⅱ':'▶';b.setAttribute('aria-pressed',String(playing));
     b.title=tr(playing?'Pausa':'Ascolta')+' · '+b.dataset.instrument+(row.querySelector('.vfTake')?' · '+tr('Attuale'):'');
     b.setAttribute('aria-label',b.title);
    }
   };
   for(const event of ['loadstart','play','pause','ended','emptied'])player.addEventListener(event,player.vfButtons);
  }
  player.vfButtons();
 }
 const endpoint=trackRecalculationEndpoint+'?songId='+encodeURIComponent(song.id);
 const available=data.capabilities?.trackRecalculate===true&&song.available!==false;
 if(available&&view==='songs')reloadTrials();
 enter.onclick=()=>open(last,enter);
 function open(index,trigger){
  if($('#vfDesk')||!rows[index]||enter.disabled)return;
  const previewSrc=player?.getAttribute('src');
  capturePosition();
  $('#track-preview-close')?.click();$('#song-preview-player')?.pause();
  closeTrackRecalculation();
  const box=document.createElement('dialog');
  box.id='vfDesk';box.className='vfTrackTools';
  if(data.capabilities?.trackPeaks)box.classList.add('vfColoredEditor');box.setAttribute('aria-labelledby','deskTitle');
  const t=value=>esc(tr(value));
  box.innerHTML=
   '<div class="dtHead"><div><strong id="deskTitle">'+t('Modifica traccia')+'</strong><span></span></div>'+
   '<button type="button" class="vfStudioHelp" id="deskHelp" aria-label="'+t('Guida')+'">?</button>'+
   '<button type="button" id="leaveDesk" aria-label="'+t('Chiudi')+'">×</button></div>'+
   '<div class="dtBody"><div class="dtTransport">'+
   '<select id="deskTrack" aria-label="'+t('Traccia')+'"></select>'+
   '<button type="button" id="toZero" aria-label="'+t('Inizio')+'" title="'+t('Inizio')+'">|◀</button>'+
   '<button type="button" id="deskPlay"></button><span class="dtClock"></span>'+
   '<button type="button" id="deskLoop" aria-pressed="false">↻ '+t('Loop 8 s')+'</button></div>'+
   '<div class="dtWave"><canvas width="1200" height="144" aria-hidden="true"></canvas>'+
   '<input type="range" min="0" max="1" step="0.1" value="0" aria-label="'+t('Posizione')+'"></div>'+
   '<div id="deskActions"></div><div id="deskResult" hidden></div>'+
   '<div id="deskFeedback" role="status"></div>'+
   '<div class="dtFoot"><button type="button" id="deskManage">'+t('Modelli')+'</button>'+
   '<button type="button" id="deskRemove">'+t('Elimina traccia')+'</button></div></div>';
  const q=selector=>box.querySelector(selector);
  q('.dtHead span').textContent=song.title;
  const track=q('#deskTrack'),play=q('#deskPlay'),loop=q('#deskLoop'),seek=q('.dtWave input');
  const panel=q('#deskActions'),result=q('#deskResult'),feedback=q('#deskFeedback');
  const audio=new Audio(),canvas=q('canvas'),peaksCache=new Map();
  let remainder={};
  function forgetRemainder(){
    remainder.controller?.abort();
    if(remainder.url){peaksCache.delete(remainder.url);URL.revokeObjectURL(remainder.url)}
    remainder={};
  }
  audio.preload='metadata';
  let disposed=false,loopStart=null,raf,controller,currentUrl='',job=null,timer,request=0,working=false,drawTimer;
  let mode='',target='',modelId='',choice=null,candidateRole='',multi=null;
  const wanted=player?.dataset.vfOwner===song.id?previewSrc:'';
  function forTrack(){
    const items=lanes.get(track.value)||[];
    return items.find(item=>item.url===wanted)||items[items.length-1];
  }
  const title=id=>['audio','original'].includes(id)?tr('Originale'):tr(labels[id]||song.tracks.find(track=>track.id===id)?.label||id);
  const sourceUrl=id=>'/media/'+encodeURIComponent(song.id)+'/'+encodeURIComponent(id)+'?speed=1&key=0';
  song.tracks.forEach((item,i)=>track.add(new Option(name(i),item.id)));
  track.selectedIndex=last=index;
  function button(parent,text,fn,cls=''){
    const b=document.createElement('button');b.type='button';b.textContent=tr(text);
    if(cls)b.className=cls;b.onclick=fn;parent.append(b);return b;
  }
  function line(parent,text,cls=''){
    const p=document.createElement('div');p.textContent=text;p.className=cls;parent.append(p);return p;
  }
  const total=()=>Number.isFinite(audio.duration)&&audio.duration>0?audio.duration:Number(song.duration)||1;
  function tick(){
    cancelAnimationFrame(raf);
    const length=total();
    if(loopStart!==null&&!audio.paused&&audio.currentTime>=loopStart+8)audio.currentTime=loopStart;
    const pos=audio.currentTime||0;
    seek.max=length;seek.value=pos;seek.setAttribute('aria-valuetext',duration(pos));
    q('.dtClock').textContent=duration(pos)+' / '+duration(length);
    q('.dtWave').style.setProperty('--pos',(pos/length*100)+'%');
    const text=audio.paused?'▶ '+tr('Ascolta'):'Ⅱ '+tr('Pausa');
    if(play.textContent!==text)play.textContent=text;
    if(!audio.paused)raf=requestAnimationFrame(tick);
  }
  function move(seconds){
    const value=Math.min(total(),Math.max(0,seconds));
    rememberAudition(song.id,value);audio.currentTime=value;
    if(loopStart!==null)loopStart=Math.min(value,Math.max(0,total()-8));
    tick();
  }
  seek.oninput=()=>move(+seek.value);
  box.addEventListener('vf-seek',event=>move(event.detail));
  const listen=()=>audio.play().catch(error=>{
    if(!disposed&&error.name!=='AbortError')feedback.textContent=tr('Audio non disponibile per questa traccia.');
  });
  play.onclick=()=>audio.paused?listen():audio.pause();
  loop.onclick=()=>{
    loopStart=loopStart===null?Math.min(audio.currentTime,Math.max(0,total()-8)):null;
    loop.setAttribute('aria-pressed',String(loopStart!==null));
  };
  q('#toZero').onclick=()=>move(0);
  audio.onloadedmetadata=audio.onplay=audio.onpause=tick;
  audio.addEventListener('ended',()=>{
    if(loopStart!==null){move(loopStart);listen()}else tick();
  });
  async function waveform(url,signal){
    canvas.hidden=true;
    if(total()>480)return;
    try{
      const peaks=peaksCache.get(url)||await vfDeskPeaks(url,signal);
      if(disposed||signal.aborted)return;
      peaksCache.set(url,peaks);
      const ctx=canvas.getContext('2d');
      ctx.clearRect(0,0,1200,144);
      const ink=typeof vfInstrumentColor==='function'?vfInstrumentColor(url.includes('/audio/')?candidateRole:track.value):'#49637f';
      ctx.fillStyle=data.capabilities?.trackPeaks?ink:'#49637f';
      const scale=68/Math.max(.12,...peaks);
      peaks.forEach((peak,i)=>{const h=Math.max(1,Math.round(scale*peak));ctx.fillRect(3*i,72-h,2,h*2)});
      canvas.hidden=false;
    }catch{/* The same keyboard-accessible seek slider works without a waveform. */}
  }
  function release(){
    clearTimeout(drawTimer);controller?.abort();currentUrl='';
    if(audio.readyState&&!audio.ended)rememberAudition(song.id,audio.currentTime);
    audio.pause();audio.removeAttribute('src');audio.load();cancelAnimationFrame(raf);
  }
  function cue(url,autoplay=false){
    if(currentUrl!==url){
      release();
      currentUrl=url;controller=new AbortController();
      cueAudition(audio,song.id,url);tick();
      canvas.hidden=true;
      // Do not read an entire WAV if a second selection is already in flight.
      drawTimer=setTimeout(()=>waveform(url,controller.signal),peaksCache.has(url)?0:150);
    }
    if(autoplay)listen();
  }
  function finish(){
    if(disposed)return;
    disposed=true;clearTimeout(timer);request++;release();forgetRemainder();
    const pos=auditionPositions.get(song.id);
    if(songTempoPanel?.id===song.id&&Number.isFinite(pos)&&Math.abs(songTempoPanel.cursor()-pos)>.01)
      songTempoPanel.setPosition(pos);
    if(box.open)box.close();box.remove();
    if(trigger?.isConnected&&!trigger.hidden)trigger.focus({preventScroll:true});
  }
  box.oncancel=e=>{e.preventDefault();finish()};
  box.onclose=finish;
  box.onclick=e=>{
    if(e.target!==box)return;
    const b=box.getBoundingClientRect();
    if(e.clientX<b.left||e.clientX>b.right||e.clientY<b.top||e.clientY>b.bottom)finish();
  };
  q('#leaveDesk').onclick=finish;
  q('#deskHelp').onclick=()=>vfExplainStudio(false);
  q('#deskManage').onclick=()=>{
    audio.pause();
    $('#vf-first')?.addEventListener('close',()=>{if(box.open&&!working&&!panel.hidden)renderOptions()},{once:true});
    $('#studio-models')?.click();
  };
  function setControls(){
    track.disabled=working||!result.hidden;
    for(const node of box.querySelectorAll('#deskActions button,#deskActions select,#deskResult button,#deskResult select,#deskResult input,#deskManage,#deskRemove'))
      node.disabled=working||node.dataset.locked==='true';
    q('#deskManage').hidden=!$('#studio-models')||!result.hidden;
    const del=rows[last]?.querySelector('[data-delete-track]');
    q('#deskRemove').hidden=!result.hidden||!del||del.disabled;
    q('.dtFoot').hidden=q('#deskManage').hidden&&q('#deskRemove').hidden;
  }
  function delegate(selector){
    const legacy=rows[last]?.querySelector(selector);
    if(!legacy||legacy.disabled)return;
    finish();strip.firstElementChild.click();legacy.click();
    if(selector==='[data-split-track]')$('#track-split-panel')?.scrollIntoView({block:'nearest'});
  }
  q('#deskRemove').onclick=()=>delegate('[data-delete-track]');
  function renderOptions(){
    panel.hidden=false;result.hidden=true;result.replaceChildren();panel.replaceChildren();
    const modes=vfDeskActions(song,track.value);
    const names={clean:'Pulisci',extract:'Estrai',mix:'Ricalcola dal mix'};
    const keys=Object.keys(modes).filter(key=>modes[key].length);
    if(!keys.includes(mode))mode=keys.find(key=>modes[key].some(c=>c.available))||keys[0];
    const tabs=line(panel,'','dtModes');
    for(const key of keys){
      const b=button(tabs,names[key],()=>{
        mode=key;target='';modelId='';feedback.textContent='';
        renderOptions();
        panel.querySelector('[data-desk-action="'+key+'"]')?.focus({preventScroll:true});
      });
      b.dataset.deskAction=key;b.setAttribute('aria-pressed',String(mode===key));
    }
    for(const [selector,label] of [['[data-cleanup-track]','Migliora'],['[data-split-track]','Dividi']]){
      const other=rows[last]?.querySelector(selector);
      if(other&&!other.disabled)button(tabs,label,()=>delegate(selector));
    }
    if(!mode){
      if(!tabs.childElementCount)line(panel,tr('Solo ascolto. Verifica i modelli disponibili.'),'dtHint');
      setControls();return;
    }
    const detail={clean:'Attenua altri strumenti nella traccia. Se mancano note, riparti dal mix.',
      extract:'Isola uno strumento da questa traccia. La sorgente resta invariata.',
      mix:'Se mancano note, riparti dal mix originale. Scegli dopo l’ascolto cosa tenere.'};
    const firstMix=mode==='mix'&&['audio','original'].includes(track.value);
    line(panel,tr(firstMix?'Ascolta la prova prima di scegliere le tracce da aggiungere.':detail[mode]),'dtHint');
    const config=line(panel,'','dtConfig');
    const select=(label,id)=>{
      const group=document.createElement('label');
      group.htmlFor=id;group.textContent=tr(label);
      const input=document.createElement('select');input.id=id;group.append(input);config.append(group);
      input.onchange=()=>{
        if(id==='deskTarget'){target=input.value;modelId=''}else modelId=input.value;
        renderOptions();q('#'+id)?.focus({preventScroll:true});
      };
      return input;
    };
    let choices=modes[mode];
    if(mode==='extract'){
      const picker=select('Strumento','deskTarget');
      vfDeskTargetList(picker,choices,target);target=picker.value;
      choices=choices.filter(c=>c.to===target);
    }
    choice=choices.find(c=>c.id===modelId)||choices[0];modelId=choice.id;
    if(choices.length>1){
      const picker=select('Modello','deskModel');
      for(const m of choices)picker.add(new Option(m.id.startsWith('studio-')?'BS-RoFormer':vfDeskModelName(m),m.id));
      picker.value=modelId;
    }
    const info=vfDeskModelInfo(choice);
    const label=choices.length>1?info.note:vfDeskModelName(choice)+' · '+info.note;
    const row=line(panel,'','dtStart');
    const notes=line(row,label,info.enabled?'dtModel':'dtUnavailable');
    if(info.enabled){
      const seconds=(Number(song.duration)||0)*(choice.id.startsWith('studio-')?15:1.55);
      if(seconds>900)line(notes,tr('Stima oltre 15 min per traccia'),'dtEstimate');
    }
    const start=button(row,info.caption,()=>mutate('start',vfDeskPayload(song,choice)),'dtPrimary');
    start.dataset.filter=choice.to||track.value;start.dataset.model=choice.id;
    start.dataset.locked=String(!info.enabled);
    setControls();
  }
  function select(index){
    track.selectedIndex=last=index;
    candidateRole=track.value;
    mode='';target='';modelId='';feedback.textContent='';
    cue(sourceUrl(track.value),!audio.paused);
    renderOptions();
  }
  track.onchange=()=>{
    select(track.selectedIndex);
    const match=forTrack();
    if(match){candidateRole=match.id;describe(match.job)}
  };
  function comparison(){
    const choices=trackRecalculationCandidates(job).filter(item=>
      (!job.targetRole||item.id===job.targetRole)&&trackRecalculationUrl(job,item));
    const selected=choices.find(c=>c.id===candidateRole)||choices[0];
    result.replaceChildren();
    if(!selected){
      line(result,tr('Anteprima non disponibile. Riprova.'),'dtUnavailable');
    }else{
      candidateRole=selected.id;
      const existing=song.tracks.some(t=>t.id===candidateRole);
      if(existing&&!job.sourceRole){
        track.value=candidateRole;last=track.selectedIndex;
        mode='mix';modelId=job.modelId;
      }
      const reference=vfDeskReference(song,job,candidateRole);
      const label=line(result,modelTitle(job)+' · '+tr('Prova conservata'),'dtCompareLabel');
      if(choices.length>1){
        const picker=document.createElement('select');picker.id='deskCandidate';picker.setAttribute('aria-label',tr('Traccia'));
        for(const item of choices)picker.add(new Option(title(item.id),item.id));
        picker.value=candidateRole;
        picker.onchange=()=>{candidateRole=picker.value;comparison();q('#deskCandidate')?.focus({preventScroll:true})};
        label.append(picker);
      }else label.textContent+=' · '+title(candidateRole);
      const bar=line(result,'','dtVersions');
      function hear(url,node,autoplay){
        if(!remainder.url&&remainder.controller)forgetRemainder();
        for(const b of bar.children)b.setAttribute('aria-pressed',String(b===node));
        cue(url,autoplay);
      }
      const before=button(bar,(existing?tr('Attuale'):tr('Sorgente'))+' · '+title(reference),
        ()=>hear(sourceUrl(reference),before,true));
      before.dataset.deskListen='current';
      const trialUrl=trackRecalculationUrl(job,selected);
      const alternatives=Array.from(lanes.values()).find(list=>list.some(t=>t.url===trialUrl))||
        [{role:candidateRole,id:candidateRole,job,url:trialUrl}];
      let after;
      alternatives.forEach((t,n)=>{
        if(t.id!==candidateRole)return;
        const b=button(bar,'▶ '+takeName(t,n)+(t.duplicate?' · '+tr('copia'):''),()=>{
          if(t.job.id!==job.id){
            job=t.job;multi=null;cue(t.url,true);comparison();return;
          }
          if(currentUrl===t.url&&!audio.paused){audio.pause();return}
          hear(t.url,b,true);
        });
        b.title=modelTitle(t.job);b.dataset.deskListen='trial';
        if(t.url===trialUrl)after=b;
      });
      const canSubtract=job.sourceRole==='other'&&reference==='other'&&job.targetRole===candidateRole&&
        typeof vfListenRemainder==='function'&&Number(song.duration)>0&&Number(song.duration)<=420;
      if(canSubtract){
        const note=tr('Altri senza')+' '+title(candidateRole);
        const minus=button(bar,note,async()=>{
          if(currentUrl===remainder.url&&!audio.paused){audio.pause();return}
          if(remainder.for!==trialUrl)forgetRemainder();
          if(!remainder.url){
            const pending=remainder;
            pending.for=trialUrl;
            pending.controller=new AbortController();
            minus.disabled=true;minus.textContent=tr('Preparo…');
            feedback.textContent='';
            audio.pause();
            try{
              pending.url=await vfListenRemainder(sourceUrl(reference),trialUrl,Number(song.duration),pending.controller.signal);
              if(disposed||!minus.isConnected||pending!==remainder){URL.revokeObjectURL(pending.url);pending.url='';return}
            }catch(error){
              if(error.name!=='AbortError'&&!disposed)feedback.textContent=error.message;
              return;
            }finally{minus.disabled=false;minus.textContent=note}
          }
          hear(remainder.url,minus,true);
        });
        minus.dataset.deskListen='minus';
      }
      if(currentUrl===trialUrl)hear(trialUrl,after,false);
      else hear(sourceUrl(reference),before,!audio.paused);
      line(result,canSubtract?tr('Il residuo è solo in ascolto. Aggiungere una traccia lascia Altri invariata.'):tr('Le prove restano qui quando chiudi. Il brano resta invariato.'),'dtHint');
    }
    if(multi){
      const picks=line(result,'','dtPicks');
      for(const item of choices){
        const label=document.createElement('label'),check=document.createElement('input');
        check.type='checkbox';check.checked=multi.has(item.id);
        check.onchange=()=>{
          if(check.checked)multi.add(item.id);else multi.delete(item.id);
          updateSave();
        };
        label.append(check,document.createTextNode(title(item.id)));picks.append(label);
      }
    }
    const actions=line(result,'','dtDecide');
    let accept;
    function updateSave(){
      if(!accept||!multi)return;
      accept.textContent=tr('Salva selezione')+' ('+multi.size+')';
      accept.dataset.locked=String(!multi.size);accept.disabled=working||!multi.size;
    }
    if(keepTrials&&selected)button(actions,'+ Nuova prova',()=>{
      multi=null;job=null;select(last);
    },'dtAddTake');
    if(job.canDiscard)button(actions,'Scarta prova',()=>{
      const count=choices.length;
      const note=count>1?tr('Scarta prova')+' · '+count+' '+tr('tracce')+'\n':'';
      if(vfConfirm(note+tr('Scartare la prova? Le tracce salvate restano invariate.')))mutate('discard');
    });
    if(choices.length>1)button(actions,multi?'Una traccia':'Scegli più tracce',()=>{
      multi=multi?null:new Set([selected.id]);
      comparison();
      (q('.dtPicks input')||q('#deskCandidate'))?.focus({preventScroll:true});
    });
    if(job.canAccept&&selected){
      const exists=song.tracks.some(t=>t.id===selected.id);
      accept=button(actions,(exists?tr('Sostituisci'):tr('Aggiungi'))+' · '+title(selected.id),()=>{
        const roles=multi?Array.from(multi):[selected.id];
        const replace=roles.filter(role=>song.tracks.some(t=>t.id===role));
        if(replace.length){
          const add=roles.filter(role=>!replace.includes(role));
          const lines=[song.title,tr('Sostituisci')+' · '+replace.map(title).join(', ')];
          if(add.length)lines.push(tr('Aggiungi')+' · '+add.map(title).join(', '));
          if(choices.length>roles.length)lines.push(tr('Le altre anteprime di questa prova verranno rimosse.'));
          if(!vfConfirm(lines.join('\n')+'?'))return;
        }
        mutate('accept',{roles});
      },'dtPrimary');
      accept.dataset.deskSave=selected.id;updateSave();
    }
    setControls();
  }
  function describe(state){
    if(disposed)return;
    clearTimeout(timer);
    if(job?.id!==state?.id||state?.status!=='ready')multi=null;
    job=state;vfDeskBadge(song.id,job);
    if(job?.status!=='ready'&&!trackRecalculationPending(job)){
      if(panel.hidden){
        cue(sourceUrl(track.value));renderOptions();
      }
      if(job?.error)feedback.textContent=job.error;
      setControls();return;
    }
    const path=trackRecalculationJobPath(job);
    if(!path){feedback.textContent=tr('Risultato non valido. Riapri Studio.');return}
    const i=song.tracks.findIndex(t=>t.id===job.sourceRole);
    if(i!==-1&&track.selectedIndex!==i){
      track.selectedIndex=last=i;mode='';target='';modelId='';
      cue(sourceUrl(track.value));
    }
    result.hidden=false;panel.hidden=true;
    if(job.status==='ready'){comparison();return}
    if(job.status==='accepting'&&job.canAccept){
      result.replaceChildren();
      button(result,'Completa salvataggio',()=>mutate('accept',{roles:job.acceptingRoles}),'dtPrimary');
    }else{
      const progress=result.querySelector('.dtReport')||line(result,'','dtReport');
      progress.innerHTML=vfWorkReport(job);
      vfTimeWarning(progress,job.elapsedSeconds,true);
      if(job.canCancel&&!q('#deskStop'))button(result,'Interrompi',()=>mutate('cancel')).id='deskStop';
      if(!job.canCancel)q('#deskStop')?.remove();
      timer=setTimeout(()=>lookup(path),1500);
    }
    setControls();
  }
  async function lookup(path){
    const sequence=++request;
    try{
      const answer=await api(path||endpoint);
      if(disposed||sequence!==request)return;
      working=false;
      if(!path){
        register(answer);
        if(!trackRecalculationPending(answer.job)){
          const match=forTrack();
          if(match){
            candidateRole=match.id;
            if(wanted===match.url)cue(match.url);
            describe(match.job);return;
          }
          if(keepTrials&&answer.job?.status==='ready'){describe(null);return}
        }
      }
      describe(path?answer:answer.job);
    }catch(error){
      if(disposed||sequence!==request)return;
      working=false;feedback.textContent=tr('Verifica del lavoro interrotta.');
      button(feedback,'Riprova',()=>{feedback.replaceChildren();lookup(path)});
      setControls();
    }
  }
  async function mutate(kind,payload={}){
    const start=kind==='start',path=trackRecalculationJobPath(job);
    if(working||disposed||(!start&&!path))return;
    clearTimeout(timer);request++;working=true;setControls();
    feedback.textContent=start?tr('Preparo la prova…'):tr('Aggiorno la prova…');
    if(start)audio.pause();else release();
    try{
      if(start){
        if(!choice.available)feedback.textContent=tr('Download del modello al primo utilizzo…');
        await vfRequireModel(payload.modelId);
        if(disposed)return;
        candidateRole=payload.targetRole||track.value;
        if(keepTrials)payload.keepTrials=true;
      }
      const answer=await api(start?trackRecalculationEndpoint:path+'/'+kind,{method:'POST',body:JSON.stringify(payload)});
      trackRecalculationDrafts.delete(song.id);
      working=false;feedback.replaceChildren();
      if(answer.reused)showToast(tr('Stessa traccia e stesso modello. Riapro la prova già pronta.'));
      vfDeskBadge(song.id,answer);
      if(answer.status==='accepted'){
        const roles=answer.outputTrackIds||payload.roles||[];
        if(roles.includes('vocals'))lyricRequests.delete(song.id);
        const added=roles.filter(id=>!song.tracks.some(t=>t.id===id));
        if(added.length)vfNewTracks.set(song.id,new Set([...(vfNewTracks.get(song.id)||[]),...added]));
        setlistFacts.delete(song.id);finish();
        try{await refresh();queueBeatPreparation([song.id]);showToast(roles.map(title).join(', ')+' · '+tr('Traccia salvata'))}
        catch(error){showToast(error.message)}
        return;
      }
      if(disposed){vfWatchJob(answer);return}
      describe(answer);
    }catch(error){
      working=false;
      if(disposed){showToast(error.message);return}
      feedback.textContent=error.message;
      if(!start)button(feedback,'Verifica stato',()=>{feedback.replaceChildren();lookup(path)});
      if(!currentUrl)cue(sourceUrl(track.value));
      setControls();
    }
  }
  document.body.append(box);box.showModal();
  select(index);
  if(available){working=true;setControls();lookup()}
  play.focus({preventScroll:true});
  box.addEventListener('close',()=>{if(!working&&trackRecalculationPending(job))vfWatchJob(job)},{once:true});
 }
}

// Ricerca del testo su richiesta. Gli accordi locali vengono inseriti con possibilità di annullare.
const vfIdeas=new Map();
function vfClean(raw){
 return String(raw||'').replace(/\r\n?/g,'\n').replace(/[\u200B\uFEFF\u00AD]/g,'').replace(/\u00a0/g,' ')
 .split('\n').map(l=>l.trimEnd()).filter(l=>!/^\s*(?:https?:\/\/\S+|pubblicità|advertisement|accetta tutti i cookie|sign in|accedi per continuare|vedi traduzione|testo e traduzione|lyrics provided by .*|fonte:\s*(?:musixmatch|genius))\s*$/i.test(l))
 .join('\n').replace(/\n{3,}/g,'\n\n').trim()
}
function vfExternalLyrics(result,listen){
 const strip=s=>s.replace(/\[[^\]\n]*\]/g,'').replace(/[{}]/g,'').replace(/[ \t]+/g,' ').trim();
 const timed=typeof result.lrc==='string'?parseLrc(result.lrc):[];
 if(timed.length){
   const text=[],lrc=[],starts=[];
   for(const [i,row] of timed.entries()){
     const line=strip(row.text);if(!line)continue;
     const ms=Math.round(row.time*1000),m=Math.floor(ms/60000);
     const stamp=String(m).padStart(2,'0')+':'+String(Math.floor(ms/1000)%60).padStart(2,'0')+'.'+String(ms%1000).padStart(3,'0');
     text.push(line);lrc.push('['+stamp+']'+line);
     if(listen&&Array.isArray(result.wordStartsMs?.[i]))starts.push(result.wordStartsMs[i]);
   }
   result.lrc=lrc.join('\n');
   result.wordStartsMs=starts.length===text.length?starts:undefined;
   return text.join('\n');
 }
 return vfClean(String(result.text||'').split('\n').map(strip).join('\n'));
}
function vfSuggestions(id,doc){
 const key='vf-help-t5-',root=document.createElement('details');root.className='vfIdeas';
 root.innerHTML='<summary>Suggerimenti automatici</summary><label><input type="checkbox" data-idea="words"> Ricerca automatica su LRCLIB</label><label><input type="checkbox" data-idea="notes"> Inserisci gli accordi nel testo</label><small>Quando apri Testo e accordi. A LRCLIB inviamo artista e titolo. Il confronto con la durata avviene qui.</small><button type="button" class="button secondary" id="vfTidy">Pulisci testo incollato</button><div class="vfProposals"></div>';
 doc.querySelector('.lyrics-missing').after(root);
 let st=vfIdeas.get(id);
 if(!st){st={};vfIdeas.set(id,st);if(vfIdeas.size>16)vfIdeas.delete(vfIdeas.keys().next().value)}
 const proposals=root.querySelector('.vfProposals');
 const checks=[...root.querySelectorAll('input')],get=k=>checks.find(c=>c.dataset.idea===k);
 function current(){return root.isConnected&&selectedSongId===id&&view==='songs'&&!doc.hidden&&!sourceTab}
 function paint(){
  if(!current())return;
  vfSongStep(id);const panel=proposals;panel.replaceChildren();
  for(const button of doc.querySelectorAll('#vfListen,#lyrics-auto-retry,#vfListenLang'))button.disabled=!!st.words?.running;
  if(st.undo&&vfBare(docDrafts[id]||'')===st.undo.plain){
    const undo=document.createElement('button');
    undo.type='button';undo.className='button secondary';undo.textContent='Annulla inserimento del testo';
    undo.onclick=()=>{
      if(!current()||!st.undo||vfBare(docDrafts[id]||'')!==st.undo.plain)return;
      const old=st.undo,editor=$('#chordpro-editor');
      if(vfBare(editor.value)!==editor.value&&vfCharts.get(id)?.text!==editor.value&&!confirm('Annullare anche le tue modifiche agli accordi?'))return;
      st.undo=null;st.words={ignored:true};vfLookupTimings.delete(id);vfDraftLanguages.delete(id);
      if(old.chart)vfCharts.set(id,old.chart);else vfCharts.delete(id);
      editor.value=old.text;editor.dispatchEvent(new Event('input',{bubbles:true}));paint();
    };
    panel.append(document.createTextNode(st.undo.note+' '),undo);
  }
  let n=0;
  for(const k of ['words','notes','tidy']){
   const item=st[k];if(!item)continue;
   const box=document.createElement('div'),line=document.createElement('strong');
   line.textContent=item.msg;box.append(line);
   function add(label,fn,name){const b=document.createElement('button');b.type='button';b.textContent=label;b.className='button secondary';b.setAttribute('aria-label',name||label);b.onclick=fn;box.append(b)}
   add('×',()=>{st[k]={ignored:true};paint();run()},'Scarta proposta '+k);
   if(item.ignored)continue;
   if(item.running){
    box.className='vfWorking';
    const progress=document.createElement('progress');progress.setAttribute('aria-label',item.msg);
    const clock=document.createElement('output');
    const tick=()=>{clock.textContent=Math.floor((Date.now()-item.started)/1000)+' s'};
    tick();clearInterval(item.timer);item.timer=setInterval(()=>{if(!box.isConnected||!item.running)clearInterval(item.timer);else tick()},1000);
    box.replaceChildren(progress,line,clock);
   }
   if(item.text){
    n++;const pre=document.createElement('pre');pre.textContent=item.text;box.append(pre);
    add(k==='words'?'Usa il testo e sincronizza gli accordi':'Usa testo',()=>{
     accept(k,item);
    });
    if(k==='words')box.lastElementChild.classList.add('vfAcceptWords');
   }
   panel.append(box)
  }
  root.querySelector('summary').textContent='Suggerimenti automatici'+(n?' · '+n+' da verificare':'');
 }
 function accept(k,item){
  const ed=$('#chordpro-editor');
  if(!current()||st[k]!==item||ed.value!==item.before||docDrafts[id]!==item.before)return showToast('Il testo è cambiato. Controlla la tua versione.');
  const chart=vfCharts.get(id);
  if(item.language)vfDraftLanguages.set(id,item.language);else vfDraftLanguages.delete(id);
  const original=k==='words'&&!hasLyricsContent(item.before)?item.before:(chart?.text===item.before?chart.base:item.before);
  const prefix=k==='words'?original.trimEnd():'';
  ed.value=(prefix?prefix+'\n\n':'')+item.text;
  if(k==='words')st.undo={text:item.before,chart,plain:vfBare(ed.value),note:item.language?'Trascrizione da controllare.':'Testo da LRCLIB.'};
  // Keep the instrumental chart intact when adding untimed words.
  if(k==='words'&&prefix&&!item.lrc&&chart?.text===item.before)vfCharts.delete(id);
  if(item.lrc&&item.language)vfLookupTimings.set(id,{text:ed.value,lrc:item.lrc,starts:item.starts});
  st[k]={ignored:true};delete st.notes;
  ed.dispatchEvent(new Event('input',{bubbles:true}));paint();
 }
 root.vfLookup=async(listen=false,automatic=false)=>{
  const before=docDrafts[id];
  if(!current()||vfGate||before===undefined||hasLyricsContent(before)||st.words?.running)return;
  if(st.notes&&!st.notes.ignored)delete st.notes;
  const item=st.words={before,running:true,started:Date.now(),msg:listen?'Trascrivo la voce. Puoi continuare a lavorare.':'Cerco il testo su LRCLIB.'};
  paint();
  try{
   const body={songId:id,preview:true};
   if(listen){
    body.listen=true;body.language=$('#vfListenLang').value;
    const setup=globalThis.VFModelSetup;
    if(!setup?.lyricProfiles?.().find(p=>p.id==='whisper-base-q5')?.available){
      if(setup?.request)await setup.request('whisper-base-q5');
      else if(setup?.can?.('whisper-base-q5'))await setup.ensure('whisper-base-q5');
    }
   }
   if(vfGate||st.words!==item||docDrafts[id]!==before){item.msg='Richiesta interrotta. Riprova.';return}
   const lookup=()=>api('/api/lyrics/retry',{method:'POST',body:JSON.stringify(body)});
   let result;
   try{result=await lookup()}catch(error){
    if(listen||!/temporane|network|fetch|timeout/i.test(error.message))throw error;
    result={status:'transient'};
   }
   if(!listen&&['missing','transient'].includes(result.status)&&Date.now()-item.started<15000){
    item.msg='Verifico di nuovo su LRCLIB…';paint();
    await new Promise(resolve=>setTimeout(resolve,950));
    if(st.words!==item||docDrafts[id]!==before)return;
    if(vfGate||!current()||(automatic&&!get('words').checked)){
      delete st.words;return;
    }
    result=await lookup();
   }
   if(st.words!==item||docDrafts[id]!==before)return;
   // The aligner has already removed Whisper stage directions from the LRC.
   // Preserve only words and genuine synchronized cues, never imported chord markup.
   const clean=vfExternalLyrics(result,listen);
   if(result.status==='preview'&&hasLyricsContent(clean)&&!/<(?:html|form|script)\b/i.test(clean)){
    item.text=clean;item.lrc=result.lrc;item.language=body.language;item.starts=result.wordStartsMs;
    item.msg=listen?'Trascrizione da controllare':result.exact?'Testo da LRCLIB':'Verifica che il testo corrisponda. Uso la tua registrazione per i tempi.';
    const safe=vfBare(before)===before||vfCharts.get(id)?.text===before;
    item.apply=!!(safe&&(listen||result.exact)&&(!automatic||get('words').checked));
    if(item.apply&&current())accept('words',item);
   }else if(!listen&&result.status==='instrumental')item.msg='LRCLIB indica una versione strumentale.';
   else if(!listen&&result.status==='existing')item.msg='Il brano contiene già un testo salvato.';
   else item.msg=listen?(result.status==='missing-model'?'Serve Whisper Base per la trascrizione.':'Canto non riconosciuto. Controlla lingua e traccia vocale.'):'Testo non trovato. Prova la trascrizione locale.';
  }catch(e){item.msg=e.message||'Ricerca non riuscita.'}
  finally{
   if(!listen&&!item.text)item.retryAfter=Date.now()+60000;
   item.running=false;clearInterval(item.timer);
   if(st.words===item&&docDrafts[id]!==before)delete st.words;
   if(current())paint();else if(selectedSongId===id&&view==='songs')$('.vfIdeas')?.vfRun();
   if(current()&&st.words===item&&!item.text)void run();
  }
 };
 async function run(){
  if(!current()||vfGate||docDrafts[id]===undefined)return;
  paint();
  if(st.words?.apply&&st.words.before===docDrafts[id]&&!st.words.running){accept('words',st.words);return}
  if(st.words?.retryAfter&&Date.now()>=st.words.retryAfter)delete st.words;
  if(get('words').checked&&!st.words&&!hasLyricsContent(docDrafts[id])&&data.capabilities?.lyricsLookup===true)
    await root.vfLookup(false,true);
  if(!current()||vfGate||!get('notes').checked||st.words?.running||st.words?.text)return;
  const before=docDrafts[id],chart=vfCharts.get(id);
  if(savedLyricsText.get(id)!==before||vfAnalyzing.has(id)||!chordDocs[id])return;
  if(hasLyricsContent(before)){
    if(!vfJoined(before))await vfJoinSong(id);
    return;
  }
  if(get('words').checked&&!st.words?.ignored)return;
  if(chart?.text===before&&(chart.pending||chart.waiting||chart.estimated&&hasLyricsContent(before))){vfQueuePosition(id);return}
  if(st.notes||/\[[A-G][^\]]*\]/.test(before))return;
  const item=st.notes={before,msg:'Ascolto il brano.'};paint();
  try{
   const gate=await api('/api/live-readiness');
   if(!current()||vfGate||st.notes!==item){
     if(st.notes===item){delete st.notes;if(!current()&&selectedSongId===id&&view==='songs')$('.vfIdeas')?.vfRun()}
     return;
   }
   if((gate.busy||gate.lowMemory)&&!chordDocs[id]?.events?.length){
     item.msg='Inserimento accordi in coda. Riprendo appena il computer è libero.';
     setTimeout(()=>{if(st.notes===item){delete st.notes;if(view==='songs'&&selectedSongId===id)$('.vfIdeas')?.vfRun()}},4000);
     return;
   }
   await vfPlace(id,before,chordDocs[id],{allowed:()=>current()&&st.notes===item&&!st.words?.running&&get('notes').checked});
   if(!current()&&st.notes===item&&docDrafts[id]===before){delete st.notes;if(selectedSongId===id&&view==='songs')$('.vfIdeas')?.vfRun()}
   else item.ignored=true;
  }catch(e){item.msg=e.message||'Analisi non riuscita.'}
  finally{paint()}
 }
 for(const c of checks){
  const k=c.dataset.idea;
  c.checked=true;
  if(k==='notes'){c.closest('label').hidden=true;c.closest('label').style.display='none';continue}
  try{c.checked=localStorage.getItem(key+k)!=='0'}catch{}
  c.onchange=()=>{try{localStorage.setItem(key+k,c.checked?'1':'0')}catch{}
    for(const entry of vfIdeas.values())delete entry[k];paint();if(c.checked)run()}
 }
 if(canAlignLyrics(id)){
  const retry=document.createElement('button');retry.type='button';retry.id='vfRetryTiming';
  retry.className='button secondary';retry.textContent='Riprova sincronizzazione';
  root.querySelector('#vfTidy').after(retry);
  retry.onclick=async()=>{
   if(!current()||lyricsAlignState.get(id)?.running)return;
   retry.disabled=true;
   try{
    clearTimeout(docSaveTimers[id]);
    lyricRequests.delete(id);
    lyricsAlignState.delete(id);
    await saveChordpro(id);
   }catch{showToast('Salvataggio non riuscito. Riprova.')}
   finally{paintLyricsAlign(id)}
  }
 }
 root.querySelector('#vfTidy').onclick=()=>{
  const before=$('#chordpro-editor').value,text=vfClean(before);
  st.tidy=text&&text!==before?{before,text,msg:'Controlla la versione pulita'}:{msg:'Nessuna modifica utile.'};paint()
 };
 root.vfRun=run;root.vfPaint=paint;
}

// Compact song workspace. Commands delegate to the same handlers as touch controls.
function installSongMenus(){
 const page=$('#view-songs'),tools=$('#studio-tools'),menu=document.createElement('div');
 menu.className='songMenus';menu.setAttribute('role','group');menu.setAttribute('aria-label','Menu Brani');
 const activity=document.createElement('section');activity.id='songActivity';activity.hidden=true;
 activity.innerHTML='<div class="actTitle"><strong>Attività</strong><button type="button" class="button secondary">Torna ai brani</button></div>';
 tools.after(activity);
 activity.append($('#songs-choices'),$('#songs-job-list'),$('#vf-game'),$('.songs-experiment'));
 const work=document.createElement('button');work.type='button';work.id='showJobs';tools.append(work);
 const trash=$('.songs-trash');
 function closeMenus(except){for(const m of menu.children)if(m!==except)m.open=false}
 function closeOther(){activity.hidden=true;trash.open=false;work.setAttribute('aria-expanded','false')}
 function library(){closeOther();intake('')}
 function jobs(){const open=activity.hidden;library();activity.hidden=!open;work.setAttribute('aria-expanded',String(open));if(open)activity.scrollTop=0}
 work.onclick=jobs;activity.querySelector('button').onclick=library;
 const update=()=>{
  const count=$('#songs-job-list').childElementCount+$('#songs-choices').childElementCount;
  const fail=activity.querySelectorAll('.song-job.failed').length;work.textContent=fail?tr('Attività')+' · '+fail+(fail===1?' errore':' errori'):tr('Attività')+(count?' · '+count:'');
  work.classList.toggle('hasJobs',!!fail||!!activity.querySelector('.running,.needs_review,.job-choices:not(:empty)'));
 };
 new MutationObserver(update).observe(activity,{childList:true,subtree:true});update();
 const tabs=audio=>{library();openMobileLibrary(false);$('.song-switch button:'+(audio?'first':'last')+'-child')?.click()};
 const click=selector=>()=>$(selector)?.click();
 const textAction=(selector,open)=>()=>{tabs(false);const el=$(selector);if(!el)return;
   const group=el.closest('.vfTextOptions');if(group)group.open=true;if(open)el.open=true;el.scrollIntoView({block:'nearest'});(open?el.querySelector('summary'):el).focus()};
 const find=()=>{library();openMobileLibrary(true);$('#songs-search').focus();$('#songs-search').select()};
 function group(label,commands){
  const m=document.createElement('details'),head=document.createElement('summary'),panel=document.createElement('div');
  head.dataset.menuLabel=label;head.textContent=tr(label)||label;m.append(head,panel);menu.append(m);
  head.onclick=()=>closeMenus(m);
  for(const [name,fn,requires] of commands){
   const b=document.createElement('button');b.type='button';b.dataset.menuLabel=name;b.textContent=tr(name)||name;panel.append(b);
   if(requires)b.dataset.requires=requires;
   b.onclick=()=>{closeMenus();head.focus();fn()}
  }
  m.ontoggle=()=>{if(m.open){
   for(const b of panel.querySelectorAll('[data-requires]')){const el=$(b.dataset.requires);b.disabled=!el||el.disabled}
   const r=head.getBoundingClientRect();panel.style.left=Math.max(4,Math.min(r.left,innerWidth-panel.offsetWidth-5))+'px';panel.style.top=r.bottom+'px';panel.style.maxHeight=(innerHeight-r.bottom-8)+'px';
  }};
  m.onkeydown=e=>{
   if(e.key==='Escape'){e.preventDefault();closeMenus();head.focus();return}
   if(!['ArrowDown','ArrowUp','ArrowLeft','ArrowRight'].includes(e.key))return;
   e.preventDefault();
   if(e.key==='ArrowLeft'||e.key==='ArrowRight'){
    const a=[...menu.children],next=a[(a.indexOf(m)+(e.key==='ArrowLeft'?-1:1)+a.length)%a.length];
    closeMenus();next.open=true;next.firstChild.focus();return
   }
   m.open=true;requestAnimationFrame(()=>{const a=[...panel.querySelectorAll('button:enabled')],i=a.indexOf(document.activeElement);
    a[i<0?(e.key==='ArrowDown'?0:a.length-1):(i+(e.key==='ArrowDown'?1:-1)+a.length)%a.length]?.focus()})
  };
 }
 group('File',[['Importa file locale',()=>intake('file')],['Cerca su YouTube',()=>intake('web')],['Importa archivio',click('#new-archive')],['Archivio e trasferimenti',click('#studio-archive')],['Cestino',click('#studio-add')],...(['mac','linux'].includes(globalThis.vfPackagePlatform)?[['Esci',requestApplicationExit]]:[])]);
 group('Modifica brano',[
  ['Tempo e click',()=>{library();openMobileLibrary(false);songTempoPanel?.toggleTempo(true)},'.song-tempo-card'],
  ['Testo e accordi',()=>tabs(false),'#chordpro-editor'],
  ['Tracce',()=>tabs(true),'.track-inspector'],
  ['Modifica traccia',()=>{library();$('.vfEnter')?.click()},'.vfEnter'],
  ['Aggiungi alla scaletta',click('#song-to-setlist'),'#song-to-setlist'],
  ['Sposta nel cestino',click('#song-trash-delete'),'#song-trash-delete'],
 ]);
 group('Strumenti',[['Cerca in libreria',find,'.songs-row, #song-detail h2'],['Guida Studio',()=>vfExplainStudio(false)],['Modelli',click('#studio-models')],['Attività e risultati',jobs]]);
 const order=$('#song-library-order');
 if(order)order.onchange=()=>{songLibraryOrder=order.value;renderSongs()};

 page.prepend(menu);
 document.addEventListener('pointerdown',e=>{if(!menu.contains(e.target))closeMenus()});
 document.addEventListener('focusin',e=>{if(!menu.contains(e.target))closeMenus()});
 window.addEventListener('resize',()=>closeMenus());
 document.addEventListener('keydown',e=>{if(view!=='songs'||document.querySelector('dialog[open]')||e.defaultPrevented)return;
  if(e.key==='Escape'&&!document.querySelector('dialog[open]')){if(menu.querySelector('[open]'))closeMenus();else if(sourceTab||!activity.hidden||trash.open)library()}
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'&&data.library.length){e.preventDefault();find()}
 });
 const reset=()=>{closeOther();closeMenus()};
 page.addEventListener('vf:reset',reset);
 $('#studio-add').onclick=async()=>{if(view!=='songs')await navigate('songs');const open=!trash.open;library();trash.open=open;if(open)trash.querySelector('summary').focus()};
 const header=$('.topbar');
 const measure=()=>page.style.setProperty('--top',Math.max(0,header.getBoundingClientRect().bottom)+'px');
 new ResizeObserver(measure).observe(header);measure();
}
installSongMenus();
setupStudioNavigation();
Promise.resolve(window.vfI18nReady).then(translateMenus,translateMenus);


function vfExplainStudio(forText){
 document.dispatchEvent(new Event('vf:hide-guide'));
 if(document.querySelector('#vfExplain'))return;
 const d=document.createElement('dialog');d.id='vfExplain';d.setAttribute('aria-labelledby','vfExplainTitle');
 const h=document.createElement('h2');h.id='vfExplainTitle';h.textContent=tr(forText?'Testo e accordi':'Modifica traccia');
 const close=document.createElement('button');close.type='button';close.className='button secondary';close.textContent=tr('Chiudi');close.onclick=()=>d.close();
 const head=document.createElement('header');head.append(h,close);d.append(head);
 const topics=forText?[
 ['Trova testo','Quando apri un brano senza testo, la ricerca automatica invia a LRCLIB solo artista e titolo. Disattivala in Opzioni testo per usare la ricerca manuale.'],
 ['Controlla la versione','Se la durata è diversa, verifica le parole e conferma. Il programma ascolta la voce del brano e dispone gli accordi sulle parole. Le parti strumentali restano in battute.'],
 ['Trascrivi voce','Se la ricerca non trova il brano, verifica artista e titolo. Puoi anche incollare il testo o scegliere la lingua e trascrivere la voce sul computer.'],
 ['Accordi e sincronizzazione','Fai doppio clic nel testo per modificare un accordo e trascinalo sulla sillaba giusta. Se le righe scorrono fuori tempo, salva e usa Riprova sincronizzazione quando disponibile.']
 ]:[
 ['Ascolta una traccia','Premi ▶ accanto allo strumento per la versione attuale o ▶ Prova 1 per riascoltare la variante dallo stesso punto.'],
 ['Loop 8 s','Portati poco prima del punto difficile e attiva il loop. Puoi così confrontare più volte lo stesso passaggio.'],
 ['Isola uno strumento','In Altri scegli Estrai e poi Fiati. Dopo aver aggiunto i Fiati al brano puoi estrarre un singolo strumento.'],
 ['Ricalcola dal mix','Pulisci attenua i suoni estranei usando la traccia attuale. Se mancano note, prova Ricalcola dal mix. Le prove restano sulla traccia. Solo Sostituisci cambia il brano.'],
 ['Torna ai brani','Per lavorare sulle parole, torna alla libreria e apri Opzioni testo. Da lì puoi scegliere la ricerca automatica, gli accordi e la sincronizzazione.']
 ];
 for(const [a,b] of topics){const title=document.createElement('h3'),p=document.createElement('p');title.textContent=tr(a);p.textContent=tr(b);d.append(title,p)}
 d.onclose=()=>d.remove();document.body.append(d);d.showModal();close.focus();
}
function vfConfirm(message){
 document.dispatchEvent(new Event('vf:hide-guide'));
 return window.confirm(message);
}
// Contextual quick start. No transport actions or automatic searches.
;(()=>{
 const help=document.getElementById('vf-help'),layer=document.createElement('div');
 layer.id='vfQuick';layer.hidden=true;layer.setAttribute('role','region');layer.setAttribute('aria-label','Guida rapida');
 const close=document.createElement('button');
 close.type='button';close.textContent='×  Chiudi guida';close.onclick=toggle;
 let raf=0,owner=null,page='';
 const scope=()=>[view,view==='songs'?sourceTab:'',view==='live'&&document.getElementById('view-live').classList.contains('mix-open')].join('/');
 function hide(){
   observer.disconnect();cancelAnimationFrame(raf);raf=0;owner=null;
   layer.hidden=true;layer.remove();help.setAttribute('aria-pressed','false');
 }
 const observer=new MutationObserver(records=>{
   if(layer.hidden)return;
   if(owner!==front()||page!==scope()||records.some(r=>r.attributeName==='open'&&r.target.tagName==='DIALOG'))return hide();
   if(records.some(r=>!layer.contains(r.target)&&r.target!==layer))schedule()
 });
 function schedule(){if(!layer.hidden&&!raf)raf=requestAnimationFrame(draw)}
 function toggle(){
   if(!layer.hidden)return hide();
   const host=front();
   if(host!==document.body&&!['vfDesk','vf-first','vf-model-setup'].includes(host.id))return;
   owner=host;page=scope();layer.hidden=false;help.setAttribute('aria-pressed','true');
   observer.observe(document.body,{childList:true,subtree:true,attributes:true,attributeFilter:['hidden','open','class','aria-expanded','disabled']});
   draw()
 }
 document.addEventListener('vf:hide-guide',hide);
 document.addEventListener('close',e=>{if(e.target===owner)hide()},true);
 function visible(selector){
   for(const node of document.querySelectorAll(selector)){
     const r=node.getBoundingClientRect();
     if(!r.width||!r.height||r.top<0||r.bottom>innerHeight+1||r.left<0||r.right>innerWidth+1)continue;
     if(node.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)))return node;
   }
 }
 function front(){
   const dialogs=[...document.querySelectorAll('dialog[open]')].reverse();
   if(!dialogs.length)return document.body;
   return document.activeElement?.closest?.('dialog[open]')||dialogs.find(d=>{
     const r=d.getBoundingClientRect();
     return d.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2))
   })||dialogs[0]||document.body
 }
 function steps(){
   if(visible('#vf-model-setup .vf-model-later'))return [['#vf-model-setup summary','Apri i dettagli del modello'],['#vf-model-setup input','Leggi e conferma le condizioni'],['.vf-model-later','Torna al brano']];
   if(visible('#deskStop'))return [['#deskStop','Interrompi il calcolo'],['#leaveDesk','Torna ai brani senza interrompere il lavoro']];
   if(visible('#vfDesk [data-desk-save]'))return [['#vfDesk .dtVersions','Ascolta le versioni dallo stesso punto'],['#deskLoop','Ripeti il passaggio'],['#vfDesk .dtAddTake','Aggiungi una prova'],['#leaveDesk','Chiudi e ritrova le prove sulla traccia']];
   if(visible('#vfDesk [data-filter]'))return [['#deskTrack','Scegli una traccia'],['#deskPlay','Ascolta la sorgente'],['#vfDesk .dtModes','Scegli un intervento'],['#vfDesk [data-filter]','Crea una prova da ascoltare'],['#leaveDesk','Torna ai brani']];
   if(visible('#stage-mix')&&visible('#mix-bass'))return [['#mix-bass','Regola il volume del basso'],['#stage-mix','Chiudi il mixer']];
   if(view==='home'&&front()===document.body)return [['.hero-actions [data-view="songs"]','Scegli un brano'],['.hero-actions [data-view="scalette"]','Crea la scaletta'],['.hero-actions [data-view="live"]','Apri il leggio']];
   if(view==='prepara'&&front()===document.body)return [['#song-single','Scrivi il titolo'],['#find-song','Cerca in libreria'],['#prepare-setlist-picker','Scegli la scaletta']];

   if(visible('#vf-demand'))return [['#vf-demand','Autorizza i modelli'],['#vf-video-choice','Abilita YouTube se hai i diritti'],['#first-skip','Entra nello studio']];
   if(visible('#track-recalculation-model'))return [['#track-recalculation-model','Scegli il modello'],['[data-track-recalc-start]','Avvia il confronto']];
   if(visible('#deskPlay'))return [['#deskTrack','Scegli la traccia'],['#deskPlay','Ascolta'],['#deskActions button','Scegli un intervento'],['#leaveDesk','Torna alla libreria']];
   if(visible('#youtube-direct-input')){
     const pick=visible('.youtube-option.picked .source-info')||visible('.youtube-option .source-info');
     return [['#youtube-direct-input','Scrivi artista e titolo'],['#youtube-direct-submit','Cerca'],[pick,'Scegli la versione'],['#web-consent','Abilita il download'],['#youtube-direct-prepare','Separa le tracce']]
   }
   if(visible('#mp3-file'))return [['#mp3-file','Scegli il file'],['#mp3-artist','Inserisci l’artista'],['#mp3-title','Scrivi il titolo'],['#upload-mp3','Prepara il brano']];
   if(view==='scalette')return [['#setlist-picker','Scegli la scaletta'],['#add-list [data-add]','Aggiungi il brano'],['[data-base]','Attiva o spegni la base'],['[data-metronome]','Attiva o spegni il click'],['#open-live','Passa a LIVE']];
   if(view==='live')return [['#live-play','Avvia o metti in pausa'],['#seek','Vai al punto desiderato'],['#view-live [data-view="scalette"]','Esci dal LIVE']];
   if(visible('.vfTextOptions[open] [data-idea="words"]'))return [['[data-idea="words"]','Cerca online se il testo è vuoto'],['#vfTidy','Controlla la pulizia prima di applicarla'],['#vfRetryTiming','Ricalcola i tempi del testo']];
   if(visible('#vfSongStep button')||visible('.vfAcceptWords'))return [['.vfAcceptWords','Conferma le parole per avviare la sincronizzazione'],['#vfSongStep button','Sincronizza le parole e inserisci gli accordi'],['.vfTextOptions>summary','Apri le regolazioni avanzate']];
   if(visible('.vfTextOptions>summary'))return [['.vfTextOptions>summary','Imposta ricerca, accordi e sincronizzazione'],['.vfStudioHelp','Leggi come usare il testo'],['#chordpro-editor','Scrivi o incolla il testo'],['#save-chordpro','Salva il testo']];
   if(visible('#chordpro-editor'))return [['#chordpro-editor','Scrivi o incolla il testo'],['#save-chordpro','Salva il testo'],['#analyze-chords','Cerca gli accordi']];
   if(visible('#songActivity .actTitle'))return [['.song-job strong','Controlla il lavoro'],['[data-retry-job]','Riprova il brano'],['#showJobs','Torna alla libreria']];
   if(visible('#new-web'))return [['#new-web','Cerca artista e titolo'],['#new-file','Oppure importa un file'],['#showJobs','Controlla i progressi'],['[data-view="scalette"]','Prepara la scaletta']];
   return [['dialog[open] input','Completa il campo'],['dialog[open] button.primary','Conferma'],['dialog[open] button','Comandi finestra'],['[data-view="songs"]','Apri Brani']]
 }
 function draw(){
   raf=0;if(layer.hidden)return;
   const host=front();
   if(host!==owner||page!==scope())return hide();
   if(layer.parentElement!==host)host.append(layer);
   layer.replaceChildren();
   const targets=[],seen=new Set();
   for(const [sel,label] of steps()){
     const el=typeof sel==='string'?visible(sel):sel;
     if(el&&!seen.has(el)){seen.add(el);targets.push([el.getBoundingClientRect(),label])}
   }
   if(!targets.length){
     for(const el of host.querySelectorAll('button:not(:disabled),input,select,summary')){
       if(layer.contains(el)||el.id==='vf-help')continue;
       const r=el.getBoundingClientRect();
       if(!r.width||!r.height||r.top<0||r.bottom>innerHeight||!el.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)))continue;
       const title=(el.getAttribute('aria-label')||el.title||el.placeholder||el.textContent||'').trim();
       if(title)targets.push([r,title.slice(0,42)]);
       if(targets.length===3)break;
     }
   }
   const occupied=[],W=innerWidth,H=innerHeight;
   const commands=[...host.querySelectorAll('button,input,select,summary')].filter(el=>!layer.contains(el))
      .map(el=>el.getBoundingClientRect()).filter(r=>r.width&&r.height&&r.bottom>0&&r.top<H);
   const place=(el,x,y)=>{el.style.left=x+'px';el.style.top=y+'px';occupied.push(el.getBoundingClientRect())};
   layer.append(close);
   const cw=close.offsetWidth,ch=close.offsetHeight;
   const corners=[[9,H-ch-9],[W-cw-9,9],[9,9],[W-cw-9,H-ch-9]];
   const corner=corners.find(([x,y])=>targets.every(([r])=>x+cw<r.left||x>r.right||y+ch<r.top||y>r.bottom));
   place(close,...(corner||corners[0]));
   const area=(x,y,w,h,r)=>Math.max(0,Math.min(x+w+5,r.right)-Math.max(x-5,r.left))*Math.max(0,Math.min(y+h+5,r.bottom)-Math.max(y-5,r.top));
   targets.forEach(([r,label],i)=>{
     const tip=document.createElement('strong'),num=document.createElement('b');
     num.textContent=i+1;tip.append(num,tr(label));layer.append(tip);
     const w=tip.offsetWidth,h=tip.offsetHeight,cx=r.left+r.width/2,cy=r.top+r.height/2;
     let best=Infinity,bx,by;
     for(const gap of [8,48,90,134,178])for(const [u,v] of [[cx-w/2,r.bottom+gap],[cx-w/2,r.top-h-gap],[r.right+gap,cy-h/2],[r.left-w-gap,cy-h/2],[r.left,r.bottom+gap],[r.right-w,r.top-h-gap]]){
       const x=Math.max(6,Math.min(W-w-6,u)),y=Math.max(6,Math.min(H-h-6,v));
       const score=occupied.reduce((n,a)=>n+area(x,y,w,h,a)*100,0)+commands.reduce((n,a)=>n+area(x,y,w,h,a)*2,0)+targets.reduce((n,[a])=>n+area(x,y,w,h,a)*4,0)+Math.hypot(x+w/2-cx,y+h/2-cy);
       if(score<best){best=score;bx=x;by=y}
     }
     place(tip,bx,by);
     const pin=document.createElement('i');
     const x=bx+w/2,y=by+h/2,dx=Math.max(r.left,Math.min(r.right,x))-x,dy=Math.max(r.top,Math.min(r.bottom,y))-y;
     Object.assign(pin.style,{left:x+'px',top:y+'px',width:Math.hypot(dx,dy)+'px',transform:'rotate('+Math.atan2(dy,dx)+'rad)'});
     layer.prepend(pin)
   })
 }
 help.onclick=toggle;
 document.addEventListener('focusin',schedule,true);

 window.addEventListener('keydown',e=>{
   if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='h'||(!layer.hidden&&e.key==='Escape')){
     e.preventDefault();e.stopImmediatePropagation();if(!e.repeat)toggle()
   }
 },true);
 for(const type of ['scroll','resize','change','click','toggle','close'])window.addEventListener(type,schedule,true)
})();

(function installHints(){
 const hints=[
  ['[data-view="songs"]','Apri la libreria e prepara un brano.'],
  ['[data-view="scalette"]','Ordina i brani e regola base e click.'],
  ['[data-view="live"],#open-live','Apri il leggio per suonare.'],
  ['#new-file','Scegli una registrazione dal computer.'],
  ['#new-web','Cerca con artista e titolo o incolla un link.'],
  ['#showJobs','Vedi le operazioni in corso.'],
  ['#vf-help','Mostra la guida solo per questa schermata.'],
  ['#studio-models','Verifica spazio, modelli e autorizzazioni.'],
  ['#youtube-direct-prepare,#upload-mp3','Avvia la separazione del brano selezionato.'],
  ['[data-rework]','Separa di nuovo il mix originale. Ascolta e scegli se sostituire solo questa traccia.'],
  ['[data-track-recalc-open]','Ripeti la separazione del mix originale e scegli le tracce da salvare.'],
  ['[data-track-edit]','Ascolta e scegli se pulire, estrarre o ricalcolare.'],
  ['.vfTake','Ascolta la prova dal punto corrente. Premi di nuovo per la pausa.'],
  ['[data-live-recall]','Avvia la base a tempo fisso con il click e il basso escluso.'],
  ['[data-filter]','Crea una prova sulla traccia. Puoi riascoltarla anche dopo aver chiuso.'],
  ['.vfRemove','Rimuovi la traccia dal brano.'],
  ['#stage-mix','Cambia il volume delle singole tracce.'],
  ['#live-play','Avvia o metti in pausa la riproduzione.'],
  ['[data-track-recalc-cancel]','Interrompi il calcolo e scarta la prova.']
 ];
 const tip=document.createElement('div');
 tip.id='vfHint';tip.setAttribute('role','tooltip');
 let timer,owner;
 function hide(){clearTimeout(timer);tip.remove();owner=null}
 function start(event){
  const b=event.target.closest('button,summary');
  if(!b||owner===b||event.pointerType==='touch'||(event.type==='focusin'&&!b.matches(':focus-visible')))return;
  hide();owner=b;
  timer=setTimeout(()=>{
   if(!b.isConnected||!b.getClientRects().length)return hide();
   const key=hints.find(([sel])=>b.matches(sel))?.[1];
   const content=[b.dataset.hint,key?tr(key):b.getAttribute('aria-label')].filter(Boolean).join(' · ');
   if(!content||b.title)return;
   tip.textContent=content;
   (b.closest('dialog[open]')||document.body).append(tip);
   const r=b.getBoundingClientRect(),h=tip.offsetHeight;
   tip.style.left=Math.max(6,Math.min(innerWidth-tip.offsetWidth-6,r.left+(r.width-tip.offsetWidth)/2))+'px';
   tip.style.top=Math.max(6,r.top>h+12?r.top-h-8:Math.min(innerHeight-h-6,r.bottom+8))+'px';
  },600);
 }
 document.addEventListener('pointerover',start);
 document.addEventListener('focusin',start);
 document.addEventListener('pointerout',e=>{if(owner&&!owner.contains(e.relatedTarget))hide()});
 for(const type of ['focusout','pointerdown','scroll','resize','close','keydown'])window.addEventListener(type,hide,true);
})();

// Read the stored ZIP layout written by export_new_mixed. No filesystem extraction.
async function vfReadSet(file){
  const check=ok=>{if(!ok)throw Error('Scaletta non valida o non supportata. Esporta con audio da Voice Following.')};
  const utf8=new TextDecoder('utf-8',{fatal:true});
  const read=async(at,n)=>{
    check(at>=0&&n>=0&&at+n<=file.size);
    return new DataView(await file.slice(at,at+n).arrayBuffer());
  };
  const u32=(v,i)=>v.getUint32(i,true),u16=(v,i)=>v.getUint16(i,true);
  check(file.size>22&&file.size<0xffffffff);
  const end=await read(file.size-22,22);
  check(u32(end,0)===0x06054b50&&!u32(end,4)&&!u16(end,20));
  const n=u16(end,10),size=u32(end,12),offset=u32(end,16);
  check(n>0&&n<=16000&&n===u16(end,8)&&size<8388608&&offset+size===file.size-22);
  const directory=await read(offset,size),items=new Map();
  let at=0;
  for(let i=0;i<n;i++){
    const len=u16(directory,at+28),bytes=u32(directory,at+24);
    check(u32(directory,at)===0x02014b50&&!(u16(directory,at+8)&~2048)&&
      !u16(directory,at+10)&&bytes===u32(directory,at+20)&&len>0&&len<=256);
    const name=utf8.decode(new Uint8Array(directory.buffer,at+46,len));
    check(!items.has(name)&&!name.includes('..')&&!name.includes('\\')&&!name.startsWith('/'));
    items.set(name,{bytes,crc:u32(directory,at+16),address:u32(directory,at+42)});
    at+=46+len+u16(directory,at+30)+u16(directory,at+32);
  }
  check(at===size);
  const table=Uint32Array.from({length:256},(_,x)=>{
    for(let i=0;i<8;i++)x=x&1?(x>>>1)^0xedb88320:x>>>1;return x;
  });
  async function bytes(name,max,signal){
    const entry=items.get(name);check(entry&&entry.bytes<=max);
    const local=await read(entry.address,30),len=u16(local,26);
    const start=entry.address+30+len+u16(local,28);
    check(u32(local,0)===0x04034b50&&u16(local,8)===0&&len<=256&&start+entry.bytes<=offset&&
      u32(local,14)===entry.crc&&u32(local,18)===entry.bytes&&u32(local,22)===entry.bytes&&
      utf8.decode((await read(entry.address+30,len)).buffer)===name);
    const data=new Uint8Array((await read(start,entry.bytes)).buffer);
    let crc=0xffffffff;
    for(let i=0;i<data.length;i++){
      if(i&&!(i%4194304)){await new Promise(resolve=>setTimeout(resolve,0));signal?.throwIfAborted()}
      crc=(crc>>>8)^table[(crc^data[i])&255];
    }
    check((~crc>>>0)===entry.crc);
    return data.buffer;
  }
  const manifest=JSON.parse(utf8.decode(await bytes('manifest.json',16777216)));
  check(manifest.schema==='voicefollowing-setlist-v2'&&typeof manifest.title==='string'&&manifest.title.length<=200&&
    Array.isArray(manifest.entries)&&manifest.entries.length>0&&manifest.entries.length<=250&&
    Array.isArray(manifest.songs)&&manifest.songs.length<=250);
  const songs=new Map(),settings=[],songIds=[];
  const num=(v,d,min,max)=>Number.isFinite(v)&&v>=min&&v<=max?v:d;
  for(const s of manifest.songs){
    check(typeof s.id==='string'&&/^[a-f0-9]{16}$/.test(s.id)&&!songs.has('file_'+s.id)&&
      typeof s.title==='string'&&s.title.length<=300&&typeof s.artist==='string'&&s.artist.length<=300&&
      s.duration>0&&Number.isFinite(s.duration)&&s.duration<=7200&&Array.isArray(s.tracks)&&s.tracks.length<=53);
    const id='file_'+s.id,prefix='songs/'+s.id+'/',members=new Map();
    const tracks=s.tracks.map(t=>{
      check(typeof t.id==='string'&&/^[a-z0-9][a-z0-9_-]{0,62}$/i.test(t.id)&&!members.has(t.id)&&
        !Object.hasOwn(Object.prototype,t.id)&&['mp3','wav'].includes(t.format)&&typeof t.label==='string'&&t.label.length<=150);
      const name=prefix+'stems/'+t.id+'.'+t.format;
      check(items.has(name));members.set(t.id,name);
      return {id:t.id,label:t.label,format:t.format,defaultGain:num(t.defaultGain,80,0,100)};
    });
    let light=false;
    const budget=(globalThis.navigator?.deviceMemory<=4?180:384)*1024*1024;
    if(!tracks.length||tracks.length>12||tracks.length*s.duration*44100*8>budget){
      const format=s.audioFormat,name=prefix+'audio.'+format;
      check(['mp3','wav'].includes(format)&&items.has(name));
      light=true;members.clear();members.set('original',name);
      tracks.splice(0,tracks.length,{id:'original',label:'Mix originale',format,defaultGain:80});
    }
    const text=async name=>items.has(prefix+name)?utf8.decode(await bytes(prefix+name,400000)):'';
    const song={id,title:s.title,artist:s.artist,duration:s.duration,tracks,available:true,light,
      fileAudio:(role,signal)=>bytes(members.get(role),128*1024*1024,signal),
      async loadText(){
        if(this.chordProText===undefined){
          const chart=await text('lyrics.chordpro')||await text('lyrics.txt');
          this.lrc=await text('lyrics.lrc');
          this.chordProText=chart;
          this.lyrics=vfPlainScore(chart);
        }
        return this;
      }};
    songs.set(id,song);
  }
  for(const e of manifest.entries){
    const id='file_'+e.songId,s=songs.get(id);check(s);
    songIds.push(id);
    const c=e.click||{};
    settings.push({base:e.base!==false,speed:num(e.speed,1,.5,1.5),key:num(e.key,0,-12,12),
      voiceLanguage:e.voiceLanguage,levels:Object.fromEntries(s.tracks.map(t=>[t.id,s.light?80:num(e.levels?.[t.id],t.defaultGain,0,100)])),
      click:{enabled:c.enabled===true,auto:c.auto===true||(c.auto==null&&c.bpm==null),bpm:num(c.bpm,120,40,240),volume:num(c.volume,35,0,100),
        offset:num(c.offset,0,0,10),continuous:c.continuous!==false}});
  }
  return {id:'vf-file',title:manifest.title,songIds,settings,songs};
}
function vfPlainScore(chart){
  return vfVerseRows(chart).filter(s=>!vfInstrumental(s)).map(s=>s.replace(/\[[^\]\n]{1,30}\]/g,'')).join('\n');
}
let vfOpenFile=null;
function vfFileEditor(song){
  const box=document.createElement('dialog');
  box.className='vf-file-editor';
  box.innerHTML='<form method="dialog"><strong>Testo e accordi</strong><p>Le modifiche restano nella sessione. Puoi salvare una copia ChordPro.</p><textarea maxlength="80000" rows="12" aria-label="Testo e accordi"></textarea><div><button class="button secondary" value="cancel">Annulla</button> <button type="button" class="button secondary" id="vf-copy-chart">Scarica .cho</button> <button class="button primary" value="apply">Applica</button></div></form>';
  const editor=box.querySelector('textarea');box.querySelector('strong').textContent=tr('Testo e accordi');box.querySelector('#vf-copy-chart').textContent=tr('Scarica .cho');editor.value=song.chordProText;
  box.querySelector('#vf-copy-chart').onclick=()=>{
    const a=document.createElement('a');a.download='VoiceFollowing.cho';
    a.href=URL.createObjectURL(new Blob([editor.value],{type:'text/plain;charset=utf-8'}));a.click();
    setTimeout(()=>URL.revokeObjectURL(a.href),30000);
  };
  box.onclose=()=>{
    if(box.returnValue==='apply'&&liveSong===song){
      const plain=vfPlainScore(editor.value);
      if(plain!==song.lyrics){song.lrc='';lrcLines=[];trackingLines=plain.split('\n').filter(Boolean);activeLyric=-1}
      song.lyrics=plain;song.chordProText=editor.value;renderLyricsPanel();
    }
    box.remove();
  };
  document.body.append(box);box.showModal();
}
function vfWireFile(){
  const target=$('.setlists-heading');
  if(!target)return;
  const btn=document.createElement('button'),pick=document.createElement('input');
  btn.className='button secondary';btn.type='button';btn.id='vf-open-file';btn.textContent=tr('Apri .vfset in LIVE');
  btn.title='Leggi una scaletta con audio senza modificare la libreria';
  pick.type='file';pick.accept='.vfset';pick.hidden=true;pick.id='vf-set-file';
  const option=document.createElement('label');
  option.innerHTML='<input type="checkbox" id="vf-file-text"><span id="vf-file-caption"></span>';
  option.title='Apri testo e accordi senza caricare le tracce';
  target.querySelector('.setlist-file-menu>div').append(option,btn,pick);btn.onclick=()=>pick.click();
  pick.onchange=async()=>{
    const file=pick.files[0];pick.value='';
    if(!file||btn.disabled||vfGate||view!=='scalette')return;
    btn.disabled=true;
    try{
      const list=await vfReadSet(file);
      if(view!=='scalette'||vfGate)return;
      if(saveTimer&&currentSetlist())await saveSetlist(currentSetlist());
      await saveQueue.catch(()=>{});
      if(view!=='scalette'||vfGate)return;
      const textOnly=$('#vf-file-text').checked;
      if(textOnly){
        for(const song of list.songs.values()){song.textOnly=true;song.tracks=[];song.available=false}
        for(const e of list.settings)e.base=true;
      }
      if(!textOnly&&[...list.songs.values()].some(s=>s.light)&&!confirm('Per alcuni brani il mixer richiede troppa memoria o più di 12 tracce. Vuoi usare il mix originale con voce per questi brani?'))return;
      vfOpenFile=list;
      await navigate('live');
    }catch(error){showToast(error.message)}
    finally{if(view!=='live')vfOpenFile=null;btn.disabled=false}
  };
}
function vfRefreshFileLabels(){
  const button=$('#vf-open-file'),caption=$('#vf-file-caption');
  if(button)button.textContent=tr('Apri .vfset in LIVE');
  if(caption)caption.textContent=tr('Solo leggio');
}
window.addEventListener('load',async()=>{await window.vfI18nReady;vfWireFile();vfRefreshFileLabels()});
