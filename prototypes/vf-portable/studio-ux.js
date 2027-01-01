// A tempo is only a hint. The server verifies all stems before a mix is offered.
const liveRecallTempos=new Map();
function rememberLiveTempo(id,tempo){
  if(id && Number.isInteger(tempo) && tempo>=40 && tempo<=240)liveRecallTempos.set(id,tempo);
}
async function liveMixReady(id,tempo,signal){
  if(!Number.isInteger(tempo)||tempo<40||tempo>240)return false;
  const reply=await api('/api/tempo-live/ready?songId='+encodeURIComponent(id)+'&bpm='+tempo,{signal});
  return reply?.ready===true;
}

// Song preparation uses the source time as the common position for all auditions.
function createSongTransport(song, player, detail) {
  const box = document.createElement('section');
  const canCompare = data.capabilities?.tempoPreview && data.capabilities?.beatMap;
  const abort = new AbortController();
  const { signal } = abort;
  const button = (action, label, content) =>
    `<button type="button" class="listen-${action}" aria-label="${esc(tr(label))}" title="${esc(tr(label))}">${content}</button>`;
  box.className = 'song-tempo-card';
  box.setAttribute('aria-label', tr('Ascolta') + ' ' + song.title);
  box.innerHTML = `
    <div class="song-transport">
      ${button('play','Riproduci','<i aria-hidden="true"></i>')}
      <div class="listen-line">
        <time>0:00</time>
        <div class="listen-seek">
          <canvas aria-hidden="true" hidden></canvas>
          <input type="range" min="0" max="${Number(song.duration)||1}" value="0" step="0.05" aria-label="${esc(tr('Posizione'))}">
        </div>
        <time>${duration(song.duration)}</time>
      </div>
      <div class="listen-actions">
        <button type="button" class="listen-click" aria-expanded="false" aria-controls="tempo-pick">
        <span aria-hidden="true" class="beat-icon"></span><span>${esc(tr('Tempo e click'))}</span>
        </button>
        <button type="button" class="listen-mix" data-live-recall="b" hidden>
          <svg width="18" height="18" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true">
            <path d="M5 3.5 16 10 5 16.5Z" fill="currentColor" stroke="none"/>
          </svg>
          <span><strong></strong><small></small></span>
        </button>
      </div>
    </div>
    <div id="tempo-pick" hidden>
      <div class="tempo-choices" role="group" aria-label="${esc(tr('Modalità di ascolto'))}">
        <button type="button" data-tempo-take="original" aria-pressed="true">${esc(tr('Senza click'))}</button>
        <button type="button" data-tempo-take="a" aria-pressed="false" ${canCompare?'':'disabled'}>${esc(tr('A · Segui il brano'))}</button>
        <button type="button" data-tempo-take="b" aria-pressed="false" ${canCompare?'':'disabled'}>${esc(tr('B · Tempo fisso'))}</button>
      </div>
      <label class="tempo-value"><input id="song-tempo-bpm" type="number" step="1" min="40" max="240" placeholder="${esc(tr('Auto'))}" aria-label="${esc(tr('BPM fisso'))}" ${canCompare?'':'disabled'}> BPM</label>
      ${button('close','Chiudi','×')}
    </div>
    <p class="listen-status" role="status" hidden></p>`;
  const status = box.querySelector('.listen-status');
  const play = box.querySelector('.listen-play');
  const trigger = box.querySelector('.listen-click');
  const recall = box.querySelector('.listen-mix');
  const hasBass = song.tracks?.some(track=>track.id==='bass');
  const canRecall = data.capabilities?.tempoLive && data.capabilities?.beatMap &&
    song.tracks?.length>=2 && song.tracks.length<=12;
  let opening=false, lookup=0;
  const pick = box.querySelector('#tempo-pick');
  const bpm = box.querySelector('#song-tempo-bpm');
  const seek = box.querySelector('input[type=range]');
  const [stamp, total] = box.querySelectorAll('time');
  const choices = [...pick.querySelectorAll('button[data-tempo-take]')];
  const canvas = box.querySelector('canvas');
  const source = player.getAttribute('src');
  const originalDuration = Number(song.duration) || 0;
  let mode = 'original';
  let rendered = null;
  let request = null;
  let peaks = null;
  let nextTime = null;
  let resume = false;
  let intended = 'original';

  function message(text) {
    status.hidden = !text;
    status.textContent = text || '';
  }
  function toggleTempo(open) {
    pick.hidden = !open;
    trigger.setAttribute('aria-expanded',String(open));
    paintMode();
    if (!canCompare) message(open ? tr('Motore locale Tempo fisso non installato') : '');
  }
  function toSource(time) {
    return mode === 'b' && rendered ? mapTempoPosition(time,rendered.outputTimes,rendered.inputTimes) : time;
  }
  function fromSource(time) {
    return mode === 'b' && rendered ? mapTempoPosition(time,rendered.inputTimes,rendered.outputTimes) : time;
  }
  function cursor() {
    return nextTime ?? toSource(player.currentTime || 0);
  }
  function paintTime() {
    const position = cursor();
    seek.max = originalDuration || player.duration || 1;
    seek.value = position;
    const percent = Math.min(100, 100 * position / Number(seek.max));
    const text = duration(fromSource(position));
    stamp.textContent = text;
    total.textContent = duration(fromSource(Number(seek.max)));
    seek.setAttribute('aria-valuetext',text);
    seek.parentElement.style.setProperty('--pos',percent+'%');
  }
  function paintPlay() {
    play.classList.toggle('is-playing',!player.paused);
    play.title = tr(player.paused ? 'Riproduci' : 'Pausa');
    play.setAttribute('aria-label', play.title);
  }
  function playNow() {
    const url = player.getAttribute('src');
    player.play().catch(error => {
      if (!signal.aborted && player.getAttribute('src')===url && error.name!=='AbortError')
        message(tr('Premi Riproduci per ascoltare'));
    });
  }
  function drawWave() {
    if (!peaks?.length || !canvas.parentElement.clientWidth) return;
    canvas.hidden = false;
    const w=canvas.parentElement.clientWidth, h=canvas.parentElement.clientHeight;
    const scale=Math.min(2,window.devicePixelRatio || 1);
    canvas.width=w*scale;
    canvas.height=h*scale;
    const ctx=canvas.getContext('2d');
    ctx.scale(scale,scale);
    ctx.fillStyle='#8095ae';
    const bars=Math.max(1,Math.floor(w/3));
    for(let i=0;i<bars;i++){
      const left=Math.floor(i*peaks.length/bars);
      const right=Math.ceil((i+1)*peaks.length/bars);
      let level=0;
      for(let j=left;j<right;j++) level=Math.max(level,peaks[j]);
      const size=Math.max(2,Math.min(h,level*h));
      ctx.fillRect(i*3,(h-size)/2,2,size);
    }
    const overlay=canvas.parentElement.querySelector('.listen-played') || document.createElement('canvas');
    overlay.className='listen-played';
    overlay.setAttribute('aria-hidden','true');
    overlay.width=canvas.width;
    overlay.height=canvas.height;
    const color=overlay.getContext('2d');
    color.drawImage(canvas,0,0);
    color.globalCompositeOperation='source-in';
    color.fillStyle='#ffcf46';
    color.fillRect(0,0,overlay.width,overlay.height);
    if(!overlay.isConnected)canvas.after(overlay);
  }
  function offerMix(tempo){
    if(signal.aborted||!canRecall)return;
    ++lookup;
    rememberLiveTempo(song.id,tempo);
    const mix=(hasBass?tr('Basso')+' OFF · ':'')+tr('Click')+' ON';
    recall.dataset.bpm=String(tempo);
    recall.title=tr('Ascolta')+' · '+tr('Prova in LIVE')+' · B · '+tempo+' BPM · '+mix;
    recall.setAttribute('aria-label',recall.title);
    recall.querySelector('strong').textContent='LIVE B · '+tempo;
    recall.querySelector('small').textContent=hasBass?tr('Basso')+' OFF':tr('Click')+' ON';
    recall.hidden=false;
  }
  async function findMix(tempo=liveRecallTempos.get(song.id)){
    if(!canRecall||signal.aborted||view!=='songs')return;
    const token=++lookup;
    const current=()=>!signal.aborted&&token===lookup&&view==='songs'&&selectedSongId===song.id;
    try{
      if(tempo && await liveMixReady(song.id,tempo,signal)){
        if(current())offerMix(tempo);
        return;
      }
      if(!current())return;
      const map=await api(beatMapUrl(song.id),{signal});
      const auto=map?.status==='ready'?Math.round(map.map?.bpm):null;
      if(current() && auto && auto!==tempo && await liveMixReady(song.id,auto,signal) && current())offerMix(auto);
    }catch{/* An unavailable optional mix must leave the ordinary player usable. */}
  }
  async function openMix(preset=false){
    if(opening||request||signal.aborted||view!=='songs'||selectedSongId!==song.id)return;
    opening=true;
    // Only the explicit play shortcut may request sound. Cancel late starts
    // if the musician moves on, presses a key or leaves the foreground.
    let requested=preset;
    const cancelStart=()=>{requested=false};
    if(preset){
      window.addEventListener('keydown',cancelStart,true);
      window.addEventListener('pointerdown',cancelStart,true);
      document.addEventListener('visibilitychange',cancelStart);
    }
    recall.setAttribute('aria-busy',String(preset));
    paintMode();
    message('');
    try{
      const target=preset?Number(recall.dataset.bpm):mode==='b'?rendered.bpm:null;
      if(preset){
        const ready=await liveMixReady(song.id,target,signal);
        if(signal.aborted||view!=='songs'||selectedSongId!==song.id)return;
        if(!ready){
          recall.hidden=true;
          liveRecallTempos.delete(song.id);
          message(tr('Tracce LIVE non disponibili')+' · '+target+' BPM');
          return;
        }
      }
      const position=!player.paused || nextTime!==null ? cursor() : (auditionPositions.get(song.id)??cursor());
      if(preset&&!requested)return;
      const preview=await openLiveForSong(song.id,preset?'b':mode,target,position,preset?{withoutBass:hasBass,ready:true}:{});
      if(requested && preview && livePreviewList===preview && !document.hidden && view==='live' &&
         liveSong?.id===song.id && mixer?.engine && mixer.fixed?.bpm===target && !mixer.loading &&
         !mixer.playing && !liveTempoPending && !liveTransition && mixer.click?.enabled &&
         (!hasBass||liveSettings[liveIndex]?.levels?.bass===0))await playLiveMixer();
      if(!signal.aborted && view==='songs')showLiveIssue();
    }catch(error){
      if(!signal.aborted)message(error.message||tr('Tracce LIVE non disponibili'));
    }finally{
      window.removeEventListener('keydown',cancelStart,true);
      window.removeEventListener('pointerdown',cancelStart,true);
      document.removeEventListener('visibilitychange',cancelStart);
      opening=false;
      if(!signal.aborted){recall.removeAttribute('aria-busy');paintMode()}
    }
  }
  function showLiveIssue(){
    const button=vfLiveButton();
    const reason=button?.dataset.hint||tr('Tracce LIVE non disponibili');
    message(reason+' · '+tr('Riprova'));
  }
  recall.onclick=()=>openMix(true);
  function paintMode() {
    for(const choice of choices) {
      choice.setAttribute('aria-pressed',String(choice.dataset.tempoTake===mode));
      choice.classList.toggle('pending',Boolean(request)&&intended===choice.dataset.tempoTake);
    }
    if(typeof paintTarget==='function' && box.isConnected)paintTarget();
    const text = mode==='original' ? tr('Tempo e click') : mode==='a' ? tr('A · Segui il brano') : 'B · '+rendered.bpm+' BPM';
    trigger.lastElementChild.textContent = request && pick.hidden ? tr('In preparazione…') : text;
    trigger.classList.toggle('has-click',mode!=='original');
    recall.disabled=Boolean(request)||opening;
    const go = detail.querySelector('.song-live');
    if(go){
      go.disabled=Boolean(request)||opening||song.available===false||song.textOnly;
      go.textContent=tr('Prova in LIVE')+(mode==='original'?'':' · '+mode.toUpperCase());
    }
  }
  function switchTo(take, result) {
    if(signal.aborted || (take===mode && (take==='original'||result===rendered)))return;
    const pos = cursor();
    if(nextTime===null)resume=!player.paused && !player.ended;
    player.pause();
    nextTime=pos;
    mode=take;
    if(result)rendered=result;
    if(take==='b' && Number(recall.dataset.bpm)!==result.bpm)void findMix(result.bpm);
    const url=take==='original'?source:
      '/api/tempo-preview/audio?songId='+encodeURIComponent(song.id)+'&bpm='+rendered.bpm+'&take='+take;
    player.src=url;
    paintMode();
    paintTime();
  }
  function setPosition(seconds) {
    const t=Math.max(0,Math.min(Number(seek.max),seconds));
    if(nextTime!==null)nextTime=t;
    else player.currentTime=fromSource(t);
    rememberAudition(song.id,t);
    paintTime();
  }
  async function prepare(take) {
    if(opening)return;
    intended=take;
    if(take==='original'){
      request?.abort();
      request=null;
      bpm.disabled=!canCompare;
      switchTo('original');
      paintMode();
      message('');
      return;
    }
    if(request){paintMode();return;}
    if(!bpm.reportValidity())return;
    if(rendered && (take==='a'||rendered.complete!==false) && (!bpm.value || Number(bpm.value)===rendered.bpm)){
      bpm.value=rendered.bpm;
      switchTo(take,rendered);
      message('');
      return;
    }
    const job=new AbortController();
    request=job;
    paintMode();
    bpm.disabled=true;
    const opts={signal:job.signal};
    try {
      message(tr('Preparazione click'));
      let info=await api(beatMapUrl(song.id),opts);
      if(info.status==='missing') info=await api('/api/beat-map',{...opts,method:'POST',body:JSON.stringify({songId:song.id})});
      for(let n=0;info.status==='pending'&&n<180;n++){
        if(job.signal.aborted)return;
        await new Promise(resolve=>setTimeout(resolve,350));
        info=await api(beatMapUrl(song.id),opts);
      }
      if(info.status!=='ready')throw Error(tr('Click non disponibile'));
      const target=bpm.value?Number(bpm.value):Math.round(info.map.bpm);
      if(!Number.isInteger(target)||target<40||target>240)throw Error(tr('BPM non valido'));
      bpm.value=target;
      message(tr(take==='a'?'Preparazione click':'Preparo il confronto sul brano intero…'));
      // A render in LIVE can already own the single audio worker.
      // Keep listening to the current take while waiting; choosing Original cancels the wait.
      let result;
      for(let attempt=0;!job.signal.aborted;attempt++){
        try {
          result=await api('/api/tempo-preview',{...opts,method:'POST',body:JSON.stringify({songId:song.id,bpm:target,...(take==='a'?{take:'a'}:{})})});
          break;
        }catch(error){
          if(error.message!=='Un confronto è già in preparazione'||attempt>=90)throw error;
          message(tr('Motore occupato. Riprendo appena è libero…'));
          await new Promise(done=>setTimeout(done,Math.min(8000,1500+attempt*750)));
        }
      }
      if(job.signal.aborted)return;
      const justClick=result?.take==='a' && result.complete===false;
      if(result?.status!=='ready'||result.bpm!==target||
         (!justClick && (!Array.isArray(result.inputTimes)||!Array.isArray(result.outputTimes)||
          result.inputTimes.length<2||result.inputTimes.length!==result.outputTimes.length)))
        throw Error(tr('Anteprima audio non disponibile'));
      if(justClick && intended==='b'){
        request=null;
        return prepare('b');
      }
      switchTo(intended,result);
      message('');
    } catch(error) {
      if(!job.signal.aborted)message(error.message||tr('Anteprima audio non disponibile'));
    } finally {
      if(request===job){request=null;bpm.disabled=false;paintMode()}
    }
  }
  player.controls=false;
  player.hidden=true;
  box.prepend(player);
  // Preserve the library position in source seconds even when the file is stretched.
  player.ontimeupdate=player.onseeked=()=>{
    if(nextTime!==null||!player.readyState)return;
    paintTime();
    if(!player.ended)rememberAudition(song.id,cursor());
  };
  player.onloadedmetadata=()=>{
    const pos=nextTime ?? auditionPositions.get(song.id) ?? 0;
    player.currentTime=Math.max(0,Math.min(fromSource(pos),player.duration-.01));
    nextTime=null;
    paintTime();
    if(resume){resume=false;playNow()}
  };
  player.onerror=()=>{
    if(signal.aborted||!player.getAttribute('src'))return;
    nextTime=null;
    resume=false;
    message(tr('Anteprima audio non disponibile'));
  };
  player.onplay=()=>{ $('#track-preview-player')?.pause();paintPlay() };
  player.onpause=()=>{
    paintPlay();
    if(nextTime===null&&player.readyState&&!player.ended&&!signal.aborted)rememberAudition(song.id,cursor());
  };
  play.onclick=()=>{
    if(nextTime!==null){resume=!resume;return}
    if(player.paused){
      const other=$('#track-preview-player');
      const pos=auditionPositions.get(song.id);
      if(!player.ended && other?.getAttribute('src') && Number.isFinite(pos) && Math.abs(cursor()-pos)>.1)setPosition(pos);
      playNow();
    }else player.pause();
  };
  seek.oninput=()=>setPosition(Number(seek.value));
  trigger.onclick=()=>toggleTempo(pick.hidden);
  box.querySelector('.listen-close').onclick=()=>{toggleTempo(false);trigger.focus()};
  for(const choice of choices)choice.onclick=()=>prepare(choice.dataset.tempoTake);
  const fixed=box.querySelector('[data-tempo-take=b]');
  function paintTarget(){
    const changed=mode==='b' && bpm.value!=='' && Number(bpm.value)!==rendered?.bpm;
    fixed.textContent=tr(changed?'B · Applica':'B · Tempo fisso');
    fixed.setAttribute('aria-pressed',String(!changed && mode==='b'));
  }
  bpm.oninput=paintTarget;
  bpm.onkeydown=event=>{
    if(event.key==='Enter'){event.preventDefault();bpm.blur();prepare('b')}
    if(event.key==='Escape' && rendered){
      bpm.value=rendered.bpm;
      paintTarget();
    }
  };
  document.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&!pick.hidden&&!document.querySelector('dialog[open]')){
      if(mode==='b'&&rendered){bpm.value=rendered.bpm;paintTarget()}
      toggleTempo(false);
      trigger.focus();
    }
  },{signal});
  // Probe only the selected song. A direct rehearsal link may supply the tempo first.
  const discover=setTimeout(()=>{if(!lookup)void findMix()},120);
  const observer = new ResizeObserver(drawWave);
  observer.observe(seek.parentElement);
  signal.addEventListener('abort',()=>{
    clearTimeout(discover);
    observer.disconnect();
    request?.abort();
    player.pause();
    player.removeAttribute('src');
    player.load();
  },{once:true});
  api('/api/waveform?songId='+encodeURIComponent(song.id),{signal}).then(result=>{
    if(!signal.aborted&&Array.isArray(result.peaks)){peaks=result.peaks;drawWave()}
  }).catch(()=>{});
  paintTime();
  return {id:song.id,element:box,abort,setPosition,toggleTempo,cursor,openMix,offerMix,showLiveIssue,
    mode:()=>mode,bpm:()=>mode==='b'?rendered.bpm:null,paintMode};
}

// Keep the song header and playback in place while switching tools.
function attachSongWorkspace(song,detail,player,tracks,doc,strip) {
  const title=detail.querySelector('.song-detail-top');
  const bar=strip.parentElement;
  const live=document.createElement('button');
  live.type='button';
  live.className='song-live';
  live.disabled=song.available===false || song.textOnly;
  live.textContent=tr('Prova in LIVE');
  live.onclick=()=>songTempoPanel?.openMix();
  title.append(live);
  const back=document.createElement('button');
  back.type='button';
  back.className='song-return';
  back.textContent='‹ '+tr('Brani');
  back.onclick=()=>openMobileLibrary(true);
  const headingBox=$('#view-songs .page-heading > div:first-child');
  headingBox.querySelector('.song-return')?.remove();
  headingBox.append(back);
  const toolbar=document.createElement('div');
  toolbar.className='song-edit-sections';
  toolbar.setAttribute('role','group');
  toolbar.setAttribute('aria-label',tr('Modifica brano'));
  const [sound,words]=strip.children;
  function showEditor(name) {
    if(detail.dataset.editor!==name && window.matchMedia('(max-width:780px)').matches) songTempoPanel?.toggleTempo(false);
    detail.dataset.editor=name;
    const lyrics=name==='lyrics';
    doc.hidden=!lyrics;
    tracks.hidden=lyrics;
    if(!lyrics)tracks.open=true;
    bar.hidden=lyrics;
    for(const item of toolbar.querySelectorAll('button')){
      item.setAttribute('aria-pressed',String(item.dataset.tool===name));
    }
    detail.scrollTop=0;
    if(lyrics){
      requestAnimationFrame(()=>{if(doc.isConnected&&!doc.hidden)renderChordPreview()});
    }
  }
  for(const [key,label] of [['tracks',tr('Tracce')+' ('+song.tracks.length+')'],['lyrics',tr('Testo e accordi')]]){
    const command=document.createElement('button');
    command.type='button';
    command.dataset.tool=key;
    command.textContent=label;
    command.onclick=()=>showEditor(key);
    toolbar.append(command);
  }
  sound.onclick=()=>showEditor('tracks');
  words.onclick=()=>showEditor('lyrics');
  const mobile=document.createElement('button');
  mobile.type='button';
  mobile.className='mobile-actions';
  mobile.setAttribute('aria-label',tr('Modifica brano'));
  mobile.setAttribute('aria-expanded','false');
  mobile.textContent='⋯';
  mobile.onclick=()=>{
    const page=$('#view-songs'), group=page.querySelector('.songMenus details:nth-child(2)');
    if(!group)return;
    page.classList.add('mobile-edit-menu');
    mobile.setAttribute('aria-expanded','true');
    group.addEventListener('toggle',function cleanup(){
      if(group.open)return;
      group.removeEventListener('toggle',cleanup);
      mobile.setAttribute('aria-expanded','false');
      page.classList.remove('mobile-edit-menu');
      if(group.contains(document.activeElement))mobile.focus();
    });
    group.open=true;
    requestAnimationFrame(()=>group.querySelector('button:not(:disabled)')?.focus());
  };
  toolbar.append(mobile);
  const same=detail.dataset.workspace===song.id;
  detail.dataset.workspace=song.id;
  const docTitle=doc.querySelector('.song-document-title');
  const edit=document.createElement('button');
  edit.type='button';
  edit.className='lyrics-toggle';
  function editing(on){
    doc.classList.toggle('editing',on);
    edit.textContent=tr(on?'Fine':'Modifica');
    edit.setAttribute('aria-pressed',String(on));
    if(!on)doc.querySelector('.vfTextOptions').open=false;
    if(on && doc.isConnected && !doc.hidden && window.matchMedia('(max-width:780px)').matches) songTempoPanel?.toggleTempo(false);
    requestAnimationFrame(()=>{if(doc.isConnected&&!doc.hidden)renderChordPreview()});
  }
  edit.onclick=()=>{
    editing(!doc.classList.contains('editing'));
    if(doc.classList.contains('editing'))doc.querySelector('#chordpro-editor').focus();
  };
  docTitle.append(edit);
  editing(same && detail.dataset.editing==='true');
  edit.addEventListener('click',()=>detail.dataset.editing=String(doc.classList.contains('editing')));
  if(!same)detail.dataset.editing='false';
  const save=doc.querySelector('#save-chordpro');
  if(save)docTitle.insertBefore(save,edit);
  const options=doc.querySelector('.vfTextOptions');
  const overlay=document.createElement('dialog');
  overlay.className='text-actions';
  overlay.setAttribute('aria-label',tr('Opzioni testo'));
  const close=document.createElement('button');
  close.type='button';
  close.textContent='×';
  close.setAttribute('aria-label',tr('Chiudi'));
  close.onclick=()=>overlay.close();
  const heading=document.createElement('div');
  heading.className='text-actions-title';
  heading.textContent=tr('Opzioni testo');
  heading.append(close);
  overlay.append(heading);
  const toggle=options.querySelector('summary');
  toggle.setAttribute('aria-haspopup','dialog');
  for(const node of [...options.children])if(node!==toggle)overlay.append(node);
  const bars=doc.querySelector('#vf-bar-options');
  if(bars)overlay.append(bars);
  options.append(overlay);
  options.addEventListener('toggle',()=>{
    if(options.open && options.isConnected && !overlay.open)overlay.showModal();
    else if(!options.open && overlay.open)overlay.close();
  });
  overlay.onclose=()=>{options.open=false;if(doc.isConnected&&!doc.hidden)toggle.focus({preventScroll:true})};
  overlay.onclick=e=>{
    if(e.target!==overlay)return;
    const rect=overlay.getBoundingClientRect();
    if(e.clientX<rect.left||e.clientX>rect.right||e.clientY<rect.top||e.clientY>rect.bottom)overlay.close();
  };
  const marker=document.createComment('song-player');
  player.before(marker);
  if(song.available!==false && !song.textOnly){
    if(!songTempoPanel) songTempoPanel=createSongTransport(song,player,detail);
    else player.remove();
    marker.replaceWith(songTempoPanel.element,toolbar);
    songTempoPanel.paintMode();
  } else {
    unloadSongTempo();
    marker.replaceWith(toolbar);
  }
  showEditor(same?detail.dataset.editor||'tracks':'tracks');
}
function openMobileLibrary(visible) {
  const workspace=document.querySelector('.songs-workspace');
  workspace.classList.toggle('show-song',!visible);
  if(visible && window.matchMedia('(max-width: 720px)').matches) {
    workspace.querySelector('.songs-row.selected')?.focus({preventScroll:true});
  }
}

// Keep the active list visible while editing a copy. Cancel never creates a row.
function editSetlistInfo(create=false) {
  const panel=$('#setlist-sheet'), name=$('#setlist-name'), gap=$('#live-transition-seconds');
  const current=currentSetlist(), save=$('#setlist-accept');
  if(panel.open || (!create&&!current))return;
  name.value=create?'':current.title;
  name.setCustomValidity('');
  gap.value=liveWidgetLayout.transitionSeconds;
  $('#setlist-sheet-title').textContent=tr(create?'Nuova scaletta':'Proprietà scaletta');
  save.textContent=tr(create?'Crea':'Salva');
  const feedback=panel.querySelector('[role=status]');
  feedback.textContent='';
  const form=panel.querySelector('form');
  name.oninput=()=>name.setCustomValidity('');
  panel.oncancel=e=>{if(save.disabled)e.preventDefault()};
  panel.onclose=()=>{
    gap.value=liveWidgetLayout.transitionSeconds;
    name.value=currentSetlist()?.title||'';
  };
  form.onsubmit=async e=>{
    e.preventDefault();
    if(save.disabled)return;
    const title=name.value.trim(),pause=gap.valueAsNumber;
    if(!title){name.setCustomValidity(tr('Scrivi il nome della scaletta'));name.reportValidity();return}
    if(!form.reportValidity())return;
    const controls=form.querySelectorAll('input,button');
    for(const c of controls)c.disabled=true;
    try{
      if(saveTimer&&current)await saveSetlist(current);
      await saveQueue.catch(()=>{});
      const previous=currentSetlist();
      if(!create && previous?.id!==current.id)throw Error(tr('Seleziona di nuovo la scaletta'));
      if(create || title!==previous.title){
        const body=create?{title,songIds:[]}:{id:previous.id,title,songIds:previous.songIds,settings:allSettings(previous)};
        const saved=await api('/api/setlists',{method:'POST',body:JSON.stringify(body)});
        if(create)data.setlists.push(saved);
        else data.setlists=data.setlists.map(x=>x.id===previous.id?saved:x);
        data.selectedSetlist=selectedId=saved.id;
      }
      liveWidgetLayout.transitionSeconds=pause;
      saveLiveWidgetLayout();
      panel.close();
      renderSetlists();
      $('#save-state').textContent=tr('Salvata');
      $('#save-state').dataset.state='saved';
      if(create)$('#add-search').focus();
    }catch(error){feedback.textContent=error.message||tr('Operazione non riuscita')}
    finally{for(const c of controls)c.disabled=false}
  };
  panel.showModal();
  name.focus();
  name.select();
}
function initializeSetlistTools(){
  const view=$('#view-scalette');
  const dialog=$('#setlist-sheet');
  $('#setlist-edit').onclick=()=>editSetlistInfo();
  for(const button of dialog.querySelectorAll('[data-dismiss]'))button.onclick=()=>dialog.close();
  dialog.addEventListener('click',e=>{
    if(e.target!==dialog || $('#setlist-accept').disabled)return;
    const rect=dialog.getBoundingClientRect();
    if(e.clientX<rect.left||e.clientX>rect.right||e.clientY<rect.top||e.clientY>rect.bottom)dialog.close();
  });
  const panels=[...view.querySelectorAll('.setlist-file-menu')];
  for(const menu of panels)menu.addEventListener('toggle',()=>{
    if(menu.open)for(const other of panels)if(other!==menu)other.open=false;
  });
  document.addEventListener('click',event=>{
    for(const menu of panels)if(menu.open&&(!menu.contains(event.target)||event.target.closest('button')))menu.open=false;
  });
  document.addEventListener('keydown',event=>{
    if(event.key!=='Escape'||view.hidden||document.querySelector('dialog[open]'))return;
    const menu=panels.find(x=>x.open);
    if(menu){menu.open=false;menu.querySelector('summary').focus()}
  });
  const add=$('#sheet-library');
  const small=window.matchMedia('(max-width: 760px)');
  const toggle=show=>{
    view.classList.toggle('adding',show);
    add.setAttribute('aria-expanded',String(show));
    if(show)$('#add-search').focus();else add.focus();
  };
  add.onclick=()=>toggle(true);
  $('#close-add').onclick=()=>toggle(false);
  view.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&view.classList.contains('adding')&&!document.querySelector('dialog[open]'))toggle(false);
  });
  small.addEventListener('change',()=>view.classList.remove('adding'));
}
window.addEventListener('DOMContentLoaded',initializeSetlistTools);

function setupStudioNavigation(){
  const shell=document.querySelector('.topbar');
  const menu=document.querySelector('.studio-menu');
  const options=document.createElement('button');
  options.type='button';
  options.className='studio-more';
  options.setAttribute('aria-expanded','false');
  options.setAttribute('aria-controls','studio-more-panel');
  options.textContent='•••';
  const panel=document.createElement('div');
  panel.className='studio-more-panel';
  panel.id='studio-more-panel';
  menu.before(options,panel);
  panel.append(menu,shell.querySelector('.ui-language'),shell.querySelector('#vf-credits'));
  function expand(on) {
    shell.classList.toggle('expanded',on);
    options.setAttribute('aria-expanded',String(on));
  }
  options.onclick=()=>expand(!shell.classList.contains('expanded'));
  document.addEventListener('click',event=>{
    if(!options.contains(event.target)&&(!panel.contains(event.target)||event.target.closest('button')))expand(false);
  });
  document.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&shell.classList.contains('expanded')){expand(false);options.focus()}
  });
  const tools=$('#studio-tools');
  const heading=$('#view-songs .page-heading');
  const menus=$('#view-songs .songMenus');
  heading.append(tools);
  const add=menus.querySelector('summary');
  add.dataset.menuLabel='Importa';
  add.textContent=tr('Importa');
  heading.append(menus);
  const refreshOptionsLabel=()=>options.setAttribute('aria-label',tr('Strumenti'));
  refreshOptionsLabel();
  new MutationObserver(refreshOptionsLabel).observe(document.documentElement,{attributes:true,attributeFilter:['lang']});
}

// Local rehearsal link. A URL may only open an existing tempo cache. Never start playback or edits.
async function openRehearsalBookmark() {
  // Open an existing setlist, preserving its mix. Never start playback from a link.
  const queue=location.hash.match(/^#live(?:\/([\w-]{1,96}))?$/);
  if(queue){
    if(view!=='songs'||document.querySelector('dialog[open]')||vfOpenFile||livePreviewList)return;
    const list=data.setlists.find(item=>item.id===(queue[1]||selectedId));
    if(!list?.songIds?.length)return;
    selectedId=list.id;
    await navigate('live');
    return;
  }
  // A rehearsal cue is local to this tab. Never change the saved mix or press Play.
  const cue=location.hash.match(/^#brano\/([0-9a-f]{16})\/([a-z]{2,30})\/(\d{1,4}(?:\.\d{1,3})?)$/);
  const match=cue?[cue[0],'brano',cue[1]]:location.hash.match(/^#(brano|prova)\/([0-9a-f]{16})(?:\/(\d{2,3})(?:\/(senza-basso))?(?:\/(\d{1,4}(?:\.\d{1,3})?))?)?$/);
  if(!match || view!=='songs')return;
  const [fragment,kind,id,number,mute,offset]=match;
  const song=songById(id);
  if(!song||song.available===false||song.textOnly)return;
  if(cue&&(!song.tracks?.some(t=>t.id===cue[2])||!(Number(cue[3])<Number(song.duration))))return;
  if(songsFilter && !(song.title+' '+song.artist).toLocaleLowerCase().includes(songsFilter.toLocaleLowerCase()))songsFilter='';
  selectedSongId=pickedForLive=id;
  renderSongs();
  openMobileLibrary(false);
  if(!window.matchMedia('(max-width:780px)').matches)requestAnimationFrame(()=>{
    if(view!=='songs'||selectedSongId!==id)return;
    const row=$('#songs-list .songs-row.selected'),list=$('#songs-list');
    if(row&&list?.clientHeight){
      const a=list.getBoundingClientRect(),b=row.getBoundingClientRect();
      if(b.top<a.top||b.bottom>a.bottom)list.scrollTop+=b.top-a.top-(a.height-b.height)/2;
    }
  });
  if(cue){
    const sec=Number(cue[3]);
    rememberAudition(id,sec);
    if(songTempoPanel?.id===id)songTempoPanel.setPosition(sec);
    requestAnimationFrame(()=>{
      if(view!=='songs'||selectedSongId!==id||location.hash!==fragment)return;
      const row=document.querySelector('[data-vf-row="'+cue[2]+'"]');
      row?.scrollIntoView({block:'nearest'});
      row?.querySelector('[data-audition-track]')?.focus({preventScroll:true});
    });
  }
  if(kind==='brano')return;
  const bpm=Number(number);
  if(!Number.isInteger(bpm)||bpm<40||bpm>240||!data.capabilities?.tempoLive)return;
  let active=true;
  const stop=()=>{active=false};
  for(const name of ['keydown','pointerdown'])window.addEventListener(name,stop,true);
  try{
    const ready=await liveMixReady(id,bpm,songTempoPanel?.abort.signal);
    if(!active||!ready||view!=='songs'||selectedSongId!==id||location.hash!==fragment||
       document.querySelector('dialog[open]'))return;
    songTempoPanel?.offerMix(bpm);
    await openLiveForSong(id,'b',bpm,0,{withoutBass:!!mute,ready:true});
    if(active && view==='songs' && selectedSongId===id)songTempoPanel?.showLiveIssue();
    if(!active||view!=='live'||liveSong?.id!==id||!livePreviewList||mixer?.fixed?.bpm!==bpm||
       !mixer?.engine||mixer.playing)return;
    if(Number(offset)>0&&Number(offset)<mixer.engine.duration-.25)await mixer.seek(Number(offset));
    if(active && view==='live')$('#live-play').focus({preventScroll:true});
  }catch(e){if(active)showToast(e.message||tr('Tracce LIVE non disponibili'))}
  finally{for(const name of ['keydown','pointerdown'])window.removeEventListener(name,stop,true)}
}

// In Brani the destination is explicit. On the setlist page it is already visible.
function chooseSetlistForSong(id) {
  const song=songById(id);
  if(!song||song.available===false||document.getElementById('setlist-destination'))return;
  const panel=document.createElement('dialog');
  panel.id='setlist-destination';
  panel.setAttribute('aria-labelledby','setlist-destination-title');
  panel.innerHTML=`<form>
    <header><h2 id="setlist-destination-title">${esc(tr('Aggiungi alla scaletta'))}</h2>
      <button type="button" aria-label="${esc(tr('Chiudi'))}">×</button></header>
    <strong>${esc(song.title)}</strong><small>${esc(song.artist)}</small>
    <select aria-label="${esc(tr('Scegli la scaletta'))}"></select>
    <input type="text" maxlength="100" placeholder="${esc(tr('Nuova scaletta'))}" aria-label="${esc(tr('Nuova scaletta'))}" hidden>
    <div role="status"></div>
    <footer><button type="button">${esc(tr('Annulla'))}</button>
    <button type="submit">${esc(tr('Aggiungi'))}</button></footer>
  </form>`;
  const form=panel.querySelector('form'), picker=form.querySelector('select');
  const field=form.querySelector('input'), note=form.querySelector('[role=status]');
  for(const entry of data.setlists){
    const option=document.createElement('option');
    option.value=entry.id;
    option.selected=entry.id===selectedId;
    option.textContent=entry.title+'  ·  '+entry.songIds.length;
    picker.append(option);
  }
  picker.append(new Option('+ '+tr('Nuova scaletta'),''));
  function update(){
    field.hidden=Boolean(picker.value);
    field.required=!field.hidden;
    const dest=data.setlists.find(x=>x.id===picker.value);
    const count=dest?.songIds.filter(sid=>sid===id).length;
    note.textContent=count?tr('Già in scaletta')+' × '+count:'';
    if(!field.hidden)field.focus();
  }
  let busy=false;
  picker.onchange=update;
  field.oninput=()=>field.setCustomValidity('');
  panel.oncancel=e=>{if(busy)e.preventDefault()};
  panel.onclose=()=>panel.remove();
  for(const btn of panel.querySelectorAll('button[type=button]'))btn.onclick=()=>{if(!busy)panel.close()};
  panel.onclick=e=>{
    if(busy||e.target!==panel)return;
    const r=panel.getBoundingClientRect();
    if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)panel.close();
  };
  form.onsubmit=async e=>{
    e.preventDefault();
    if(busy)return;
    if(!picker.value&&!field.value.trim()){
      field.setCustomValidity(tr('Scrivi il nome della scaletta'));field.reportValidity();return;
    }
    busy=true;
    for(const element of form.elements)element.disabled=true;
    try{
      const saved=await addSong(id,picker.value,field.value.trim());
      if(saved)panel.close();
    }catch(error){note.textContent=error.message||tr('Da salvare')}
    finally{busy=false;for(const element of form.elements)element.disabled=false}
  };
  document.body.append(panel);
  panel.showModal();
  picker.focus();
  update();
}

// Completa persists import IDs, never audio or permissions. Resolve each finished
// job independently of the song selected by the user or the last eight jobs.
const vfSession={items:new Map(),busy:false,timer:null,scans:new Set(),temporary:false};
const vfQueueKey='vf-complete-import-v1';
const vfImportKey=id=>typeof id==='string'&&/^(local|vf)-[0-9a-f]{12}$/.test(id);
function vfReadCompleteQueue(){
  if(vfSession.temporary)return vfSession.items;
  try{
    const rows=JSON.parse(localStorage.getItem(vfQueueKey)||'[]');
    return new Map(rows.filter(r=>Array.isArray(r)&&vfImportKey(r[0])&&Array.isArray(r[1])&&r[1].every(s=>typeof s==='string'&&/^[\w-]{1,128}$/.test(s))));
  }catch{return vfSession.items}
}
function vfSaveCompleteQueue(id,songs){
  const next=vfReadCompleteQueue();
  if(songs)next.set(id,songs);else next.delete(id);
  vfSession.items=next;
  try{localStorage.setItem(vfQueueKey,JSON.stringify([...next]))}catch{vfSession.temporary=true}
}
function vfQueueCompleteImports(ids){
  for(const id of ids)if(vfImportKey(id))vfSaveCompleteQueue(id,[]);
  vfResumeCompleteImports();
}
function vfResumeCompleteImports(){
  const q=vfSession;
  if(q.timer||q.busy||!vfReadCompleteQueue().size)return;
  q.timer=setTimeout(async()=>{
    q.timer=null;q.busy=true;
    try{
      if(view==='live'||vfGate||data.capabilities?.completeScan!==true)return;
      if(globalThis.navigator?.locks)await navigator.locks.request(vfQueueKey,{ifAvailable:true},lock=>lock?vfDrainCompleteQueue():undefined);
      else await vfDrainCompleteQueue();
    }catch(error){showToast(error.message)}
    finally{q.busy=false;vfResumeCompleteImports()}
  },4000);
}
async function vfDrainCompleteQueue(){
  if(vfSession.scans.size||vfRunningJobs.size||data.jobs?.some(j=>j.status==='running'))return;
  for(const [id,done] of vfReadCompleteQueue()){
    let job;
    try{job=await api('/api/complete-import?jobId='+encodeURIComponent(id))}
    catch(error){
      if(error.status===404){vfSaveCompleteQueue(id,null);showToast(tr('Importazione non trovata'))}
      return;
    }
    if(job.id!==id||job.status==='running')continue;
    if(job.status!=='complete'){vfSaveCompleteQueue(id,null);continue}
    const song=job.resultSongIds?.find(s=>!done.includes(s));
    if(!song){vfSaveCompleteQueue(id,null);continue}
    if(view==='live'||vfGate)return;
    try{await vfRunComplete(song)}
    catch(error){
      if(error.status===409&&/in corso|LIVE|occupat/i.test(error.message))return;
      showToast(error.message);
    }
    vfSaveCompleteQueue(id,[...done,song]);
    return;
  }
}
function vfCompleteStatus(id,text){
  for(const btn of document.querySelectorAll('button[data-complete-song]')){
    if(btn.dataset.completeSong!==id)continue;
    btn.disabled=!!text;
    btn.textContent=text||tr('Completa');
  }
}
async function vfRunComplete(id){
  if(data.capabilities?.completeScan!==true||vfSession.scans.has(id))return;
  vfSession.scans.add(id);
  vfCompleteStatus(id,tr('Analisi…'));
  try{
    const scan=await api('/api/complete-scan',{method:'POST',body:JSON.stringify({songId:id})});
    if(scan.songId!==id)throw Error(tr('Brano non valido'));
    const [c]=scan.candidates;
    if(!c){showToast(tr('Nessuno strumento aggiuntivo riconosciuto con sufficiente continuità.'));return}
    const name=tr(labels[c.targetRole]||c.targetRole);
    if(c.sourceRole!=='other'||c.modelId!=='studio-'+c.targetRole||!Object.hasOwn(labels,c.targetRole))throw Error(tr('Modello non disponibile'));
    const previous=await api(trackRecalculationEndpoint+'?songId='+encodeURIComponent(id));
    const prior=[previous.job,...(previous.trials||[])].find(j=>j?.songId===id&&j.modelId===c.modelId&&j.sourceRole===c.sourceRole&&j.targetRole===c.targetRole&&trackRecalculationPending(j));
    if(prior){
      vfDeskBadge(id,prior);vfWatchJob(prior);
      showToast(name+' · '+tr('In lavorazione'));
      return prior;
    }
    if(data.library?.find(s=>s.id===id)?.tracks?.some(t=>t.id===c.targetRole)){
      showToast(name+' · '+tr('Traccia già presente'));return;
    }
    const waiting=!data.studioProfiles?.some(m=>m.id===c.modelId&&m.available);
    vfCompleteStatus(id,waiting?tr('Preparo il modello…'):name);
    await vfRequireModel(c.modelId);
    if(view==='live'||vfGate)throw Object.assign(Error(tr('Ferma il LIVE prima di analizzare il brano')),{status:409});
    const payload={songId:id,sourceRole:c.sourceRole,targetRole:c.targetRole,modelId:c.modelId,autoAdd:false,keepTrials:true};
    const job=await api(trackRecalculationEndpoint,{method:'POST',body:JSON.stringify(payload)});
    vfDeskBadge(id,job);vfWatchJob(job);
    showToast(name+' · '+duration(c.startSec)+' · '+tr(job.reused?'Prova già pronta':'Prova in Altri'));
    return job;
  }finally{vfSession.scans.delete(id);vfCompleteStatus(id,'')}
}
function vfAttachComplete(row,song){
  const btn=document.createElement('button');
  btn.type='button';btn.className='vfComplete';
  btn.textContent=tr('Completa');btn.dataset.completeSong=song.id;
  btn.title=tr('Cerca uno strumento in Altri e prepara una prova separata');
  btn.setAttribute('aria-label',btn.textContent+' · '+btn.title);
  btn.onclick=()=>vfRunComplete(song.id).catch(error=>showToast(error.message));
  row.querySelector('.track-row-actions').append(btn);
  if(vfSession.scans.has(song.id))vfCompleteStatus(song.id,tr('Analisi…'));
}

// Track color is also used in the editor. Peaks represent audio, never decoration.
function vfInstrumentColor(role){
  if(['synth','organ'].includes(role))return '#c9a5ff';
  if(['accordion','harmonica'].includes(role))return '#ffcf58';
  if(['strings','viola','violin','cello','doublebass'].includes(role))return '#ffb670';
  if(['brass','wind','woodwind','flute','trumpet','saxophone'].includes(role))return '#ffcf58';
  return ({bass:'#ffa852',drums:'#66daca',percussion:'#66daca',piano:'#c9a5ff',
    vocals:'#72c5ff',guitar:'#ff8596',electricguitar:'#ff8596',acousticguitar:'#ff8596',
    other:'#99d5a5'})[role]||'#b7c8f3';
}
function vfInstallWaveforms(song,rows){
  if(!data.capabilities?.trackPeaks)return;
  const list=rows[0]?.parentElement;
  if(!list)return;
  list.classList.add('vfColorLanes');
  rows.forEach(row=>row.style.setProperty('--stem',vfInstrumentColor(row.dataset.vfRow)));
  async function draw(row){
    const strip=row.querySelector('.vfScrub'),range=strip?.querySelector('input');
    if(!range||!row.isConnected)return;
    const url='/api/track-peaks?songId='+encodeURIComponent(song.id)+'&role='+encodeURIComponent(row.dataset.vfRow);
    const {peaks}=await api(url);
    if(!row.isConnected||!Array.isArray(peaks)||peaks.length!==400||
       !peaks.every(p=>Number.isFinite(p)&&p>=0&&p<=1))return;
    const wave=document.createElement('canvas');
    wave.width=1200;wave.height=92;
    wave.setAttribute('aria-hidden','true');
    const ctx=wave.getContext('2d');
    ctx.fillStyle=vfInstrumentColor(row.dataset.vfRow);
    const scale=42/Math.max(.015,...peaks);
    peaks.forEach((v,i)=>{
      const h=Math.max(1,Math.round(v*scale));
      ctx.fillRect(i*3,46-h,2,h*2);
    });
    strip.prepend(wave);
    strip.classList.add('vfMiniWave');
    range.title=tr('Posizione')+' · '+tr(labels[row.dataset.vfRow]||row.dataset.vfRow);
    range.style.setProperty('--head',(100*Number(range.value)/Number(range.max))+'%');
  }
  // Limit concurrent disk reads and abandon old rows on fast song changes.
  let index=0;
  async function fill(){
    while(index<rows.length&&list.isConnected){
      const row=rows[index++];
      try{await draw(row)}catch{/* The accessible seek control remains usable. */}
    }
  }
  setTimeout(()=>{if(view==='songs'){fill();fill()}},150);
}

// Optional, transient A/B check. The two signals are decoded at the same rate
// and subtracted sample for sample, never played on two drifting clocks.
async function vfListenRemainder(source,trial,durationSeconds,signal){
  const maxFrames=44100*420;
  if(!(durationSeconds>0&&durationSeconds<=420))throw Error(tr('Anteprima disponibile fino a 7 minuti.'));
  const context=new OfflineAudioContext(2,1,44100);
  async function decode(url){
    const res=await fetch(url,{signal,cache:'no-store'});
    const bytes=Number(res.headers.get('Content-Length'));
    if(!res.ok||!bytes||bytes>maxFrames*4+65536){
      await res.body?.cancel().catch(()=>{});
      throw Error(tr('Anteprima non disponibile.'));
    }
    const sound=await context.decodeAudioData(await res.arrayBuffer());
    signal.throwIfAborted();
    if(sound.numberOfChannels!==2||sound.sampleRate!==44100||sound.length>maxFrames)
      throw Error(tr('Serve audio stereo a 44,1 kHz.'));
    return sound;
  }
  const isolated=await decode(trial);
  const original=await decode(source);
  if(original.length!==isolated.length)throw Error(tr('Le tracce hanno durate diverse.'));
  const frames=original.length;
  const header=new DataView(new ArrayBuffer(44));
  header.setUint32(0,0x52494646);header.setUint32(4,36+4*frames,true);
  header.setUint32(8,0x57415645);header.setUint32(12,0x666d7420);
  header.setUint32(16,16,true);header.setUint16(20,1,true);header.setUint16(22,2,true);
  header.setUint32(24,44100,true);header.setUint32(28,176400,true);
  header.setUint16(32,4,true);header.setUint16(34,16,true);
  header.setUint32(36,0x64617461);header.setUint32(40,4*frames,true);
  const parts=[header];
  const a=original.getChannelData(0),b=original.getChannelData(1);
  const x=isolated.getChannelData(0),y=isolated.getChannelData(1);
  const pcm=v=>Math.max(-32768,Math.min(32767,Math.round(v*32768)));
  for(let n=0;n<frames;n+=262144){
    const count=Math.min(262144,frames-n);
    const block=new Int16Array(2*count);
    for(let i=0;i<count;i++){
      block[2*i]=pcm(a[n+i]-x[n+i]);
      block[2*i+1]=pcm(b[n+i]-y[n+i]);
    }
    parts.push(block);
    if(!(n%1048576))await new Promise(resolve=>setTimeout(resolve,0));
    signal.throwIfAborted();
  }
  return URL.createObjectURL(new Blob(parts,{type:'audio/wav'}));
}
