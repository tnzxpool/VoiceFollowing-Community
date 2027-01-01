/* Optional model setup: no network request until the user presses Download. */
(() => {
  'use strict';
  const tr = key => typeof window.vfT === 'function' ? window.vfT(key) : key;
  let box, progress, detail, start, later, remove, statusNode, source, terms, reopen;
  const optionalProfiles = [
    {id:'cpu5', label:'5 tracce'},
    {id:'cpu6', label:'Demucs · 6 tracce'},
    {id:'whisper-base-q5', label:'Whisper Base · sincronizzazione del testo'},
    {id:'whisper-tiny', label:'Whisper Tiny · sincronizzazione del testo'},
  ];
  let dismissed = false, manageOpen = false, inFlight = false, timer = null, lastState = null;
  try { dismissed = localStorage.getItem('vf-model-notice-dismissed') === '1'; } catch {}

  function safeLink(node, candidate) {
    try {
      if (!candidate) throw new Error('URL');
      const url = new URL(candidate);
      if (url.protocol !== 'https:') throw new Error('URL');
      node.href = url.href; node.hidden = false;
    } catch { node.removeAttribute('href'); node.hidden = true; }
  }

  const optionalDownloading = data => data?.localProfiles?.some(profile => profile.download?.status === 'downloading');

  function render() {
    if (!box || !lastState) return;
    const data = lastState;
    const scnet = data.id === 'scnet-cpu';
    const downloading = data.status === 'downloading';
    const conflict = data.status === 'conflict';
    const installed = data.available === true;
    box.hidden = document.body.classList.contains('live-mode') || (!manageOpen && (dismissed || installed));
    if(reopen){
      reopen.hidden = !scnet && (!dismissed || installed);
      const label = tr(scnet ? 'Download dei modelli' : 'Prepara la separazione');
      reopen.setAttribute('aria-label', label);
      reopen.title = label;
    }
    box.querySelector('h2').textContent = tr(manageOpen && scnet ? 'Download dei modelli' : 'Prepara la separazione');
    box.querySelector('.vf-model-intro').textContent = tr('Per separare i brani, puoi scaricare un modello esterno. Il download parte solo se lo scegli.') + ' ' + tr('Senza il modello puoi usare i brani già pronti, ma non separarne di nuovi. Puoi scaricarlo più tardi dalla sezione Brani.');
    detail.querySelector('summary').textContent = tr('Fonte e condizioni');
    detail.querySelector('p').textContent = scnet
      ? tr('SCNet divide il brano in voce, batteria, basso e altri strumenti. I pesi sono distribuiti con licenza MIT.') + ' ' + tr('La separazione supporta brani fino a 10 minuti.')
      : tr('L’autore segnala che le condizioni dei pesi del modello non sono chiarite.');
    detail.querySelector('.vf-model-provenance').textContent = scnet
      ? tr('Conversione ONNX di Audio JS')
      : tr('Modello convertito da terzi');
    source.textContent = tr('Fonte del modello'); terms.textContent = tr('Condizioni dell’autore');
    safeLink(source, data.sourceUrl); safeLink(terms, data.authorTermsUrl);
    start.textContent = tr('Scarica il modello'); later.textContent = tr(manageOpen ? 'Chiudi' : 'Più tardi');
    start.hidden = installed;
    remove.textContent = tr('Rimuovi i pesi');
    remove.hidden = !scnet || !installed;
    const activeOptional = optionalDownloading(data);
    remove.disabled = inFlight || activeOptional;
    start.disabled = downloading || inFlight || activeOptional || conflict;
    later.disabled = downloading || inFlight;
    progress.hidden = !downloading;
    const received = Number(data.downloadedBytes), total = Number(data.totalBytes);
    if (downloading && Number.isFinite(received) && Number.isFinite(total) && total > 0) {
      progress.max = total; progress.value = Math.max(0, Math.min(total, received));
      statusNode.textContent = `${tr('Download in corso')} · ${Math.round(received / 1048576)} / ${Math.round(total / 1048576)} MB`;
    } else {
      progress.removeAttribute('value');
      statusNode.textContent = data.actionError ? tr(data.actionError) : (conflict ? tr('Modello presente ma non riconosciuto') : data.status === 'error' ? tr('Download non riuscito') : downloading ? tr('Download in corso') : installed ? tr('Modello scaricato') : '');
    }
    for (const profile of optionalProfiles) {
      const {element, consent, button, status, meter, link, secondLink, termsLink, note} = profile;
      const info = data.localProfiles?.find(item => item.id === profile.id);
      element.hidden = !manageOpen || !info;
      const download = info?.download;
      const running = download?.status === 'downloading';
      element.querySelector('summary').textContent = tr(profile.label);
      element.querySelector('.vf-cpu6-source-title').textContent = tr('Fonte e condizioni');
      element.querySelector('.vf-cpu6-consent-text').textContent = tr('Confermo di poter usare questi pesi.');
      link.textContent = tr('Fonte del modello');
      secondLink.textContent = tr(profile.id === 'whisper-base-q5' ? 'Pesi originali' : 'Fonte del modello per il basso');
      termsLink.textContent = tr('Condizioni dell’autore');
      safeLink(link, download?.sourceUrl); safeLink(secondLink, download?.secondSourceUrl);
      safeLink(termsLink, download?.authorTermsUrl);
      note.textContent = profile.id === 'cpu6' ? tr('L’autore segnala che le condizioni dei pesi del modello non sono chiarite.') :
        profile.id === 'whisper-base-q5' ? tr('Whisper Base usa la traccia voce sul dispositivo. Download di circa 60 MB. I pesi originali sono pubblicati da OpenAI con licenza MIT.') :
        profile.id === 'whisper-tiny' ? tr('Scarica Whisper Tiny per sincronizzare il testo sulla voce. La scheda su Hugging Face indica Apache 2.0. OpenAI distribuisce i pesi originali con licenza MIT.') : '';
      note.hidden = !note.textContent;
      button.textContent = tr('Scarica il modello');
      button.hidden = consent.parentElement.hidden = info?.available === true || info?.installed === true;
      const blocked = !download || !info.engineReady || !info.diskReady || !info.memoryReady || (profile.id === 'cpu5' && !installed);
      consent.disabled = inFlight || downloading || activeOptional || blocked;
      button.disabled = consent.disabled || !consent.checked;
      meter.hidden = !running;
      meter.setAttribute('aria-label', tr('Download in corso'));
      if (running) {
        meter.max = download.totalBytes;
        meter.value = Math.min(download.downloadedBytes, meter.max);
        status.textContent = `${tr('Download in corso')} · ${Math.round(meter.value / 1048576)} / ${Math.round(meter.max / 1048576)} MB`;
        continue;
      }
      const hints = [profile.message || (download?.status === 'error' ? (download.error || 'Download non riuscito') : '')];
      if (info?.engineReady === false) hints.push('Motore non disponibile');
      if (info?.installed && !info.available) hints.push('Già installato');
      if (info?.memoryReady === false) hints.push('Memoria insufficiente per usare questo modello');
      if (info?.diskReady === false) hints.push(info.installed?'Spazio su disco insufficiente':'Spazio su disco insufficiente per scaricare il modello');
      if (profile.id === 'cpu5' && !installed) hints.push('Scarica prima SCNet');
      if (info?.available) hints.push('Modello pronto');
      if (info && !download && !info.available && !info.installed) hints.push('Download del modello non disponibile');
      status.textContent = hints.filter(Boolean).map(tr).join(' · ');
    }
  }

  function applyStatus(data) {
    const firstDownloadReady = data.available && lastState && !lastState.available;
    const home = document.querySelector('#view-home:not([hidden])');
    if (firstDownloadReady && home) manageOpen = false;
    lastState = {...lastState, ...data};
    document.dispatchEvent(new Event('vf-lyrics-status'));
    render();
    if (firstDownloadReady && home) {
      document.querySelector('#go-home')?.focus({preventScroll:true});
      window.scrollTo(0,0);
    }
  }

  async function refresh() {
    const response = await fetch('/api/model-status', {cache:'no-store'});
    if (!response.ok) throw new Error(tr('Stato dei modelli non disponibile. Riprova.'));
    const data = await response.json();
    if (!data || !['idle','downloading','available','conflict','error'].includes(data.status) || typeof data.available !== 'boolean') throw new Error('status');
    const changed = data.available !== lastState?.available || data.localProfiles?.some(profile =>
      profile.available !== lastState?.localProfiles?.find(item => item.id === profile.id)?.available);
    applyStatus(data);
    if (changed) document.dispatchEvent(new Event('vf-base-model-ready'));
    clearTimeout(timer);
    if (data.status === 'downloading' || optionalDownloading(data)) timer = setTimeout(() => refresh().catch(showConnectionError), 1200);
  }

  function showConnectionError() {
    if (!lastState) return;
    lastState = {...lastState, status:'error'}; inFlight = false; render();
    if (optionalDownloading(lastState)) timer = setTimeout(() => refresh().catch(showConnectionError), 1800);
  }

  async function download() {
    if (inFlight || start.disabled) return;
    inFlight = true; render();
    try {
      const response = await fetch('/api/model-download', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({consent:true})});
      if (!response.ok) throw new Error('download');
      const data = await response.json();
      if (!data || !['idle','downloading','available','conflict','error'].includes(data.status)) throw new Error('download');
      applyStatus(data);
      if(data.id==='scnet-cpu'&&data.available)document.dispatchEvent(new Event('vf-base-model-ready'));
    } catch { lastState = {...lastState, status:'error'}; }
    finally {
      inFlight = false; render();
      if (lastState?.status === 'downloading') { clearTimeout(timer); timer = setTimeout(() => refresh().catch(showConnectionError), 1200); }
    }
  }

  async function removeModel() {
    if (inFlight || lastState?.id!=='scnet-cpu' || !lastState.available) return;
    if (!window.confirm(tr('Rimuovere i pesi SCNet da questo dispositivo? Potrai scaricarli di nuovo.'))) return;
    inFlight = true; render();
    try {
      const response = await fetch('/api/model-remove', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({id:'scnet-cpu'})});
      const data = await response.json();
      if (!response.ok) throw new Error(data.error || tr('Operazione non riuscita'));
      applyStatus(data);
      document.dispatchEvent(new Event('vf-base-model-ready'));
    } catch (error) {
      lastState = {...lastState,actionError:error.message};
    } finally { inFlight=false; render(); }
  }

  async function downloadProfile(profile, fromEditor=false) {
    if (inFlight) return;
    const info=lastState?.localProfiles?.find(p=>p.id===profile.id);
    if (fromEditor) {
      if (!info?.engineReady || !info.memoryReady || !info.diskReady || info.installed || optionalDownloading(lastState)) return;
    } else if (profile.button.disabled) return;
    inFlight = true; profile.message = ''; render();
    try {
      const response = await fetch('/api/model-download-profile', {method:'POST', headers:{'Content-Type':'application/json'},
        body:JSON.stringify({id:profile.id, consent:true})});
      const result = await response.json();
      if (!response.ok) throw new Error(result.error || 'Download non riuscito');
      profile.consent.checked = false;
      await refresh();
    } catch (error) {
      profile.message = error.message;
      if(fromEditor)throw new Error(tr(error.message));
    } finally { inFlight = false; render(); }
  }


// T2. Use the existing model controls and download protocol.
function initSetup(){
  const dialog=document.createElement('dialog');
  dialog.id='vf-first';
  dialog.setAttribute('aria-labelledby','first-title');
  dialog.innerHTML=`<div class="first-band"><b>VF</b> VoiceFollowing <small>1.1.0 · RC4</small></div>
    <div class="first-content"><h2 id="first-title">Prepara il tuo studio</h2>
    <p>Scegli cosa vuoi fare su questo PC. Puoi cambiare idea in <b>Modelli</b> in qualsiasi momento.</p>
    <label class="first-video vfDemand"><input type="checkbox" id="vf-demand"><span>Scarica i modelli solo quando servono<small>Autorizzo il download dai fornitori al primo utilizzo. Ogni modello resta su questo PC e ha condizioni proprie. Posso revocare la scelta in Modelli.</small></span></label>
    <details id="more-profiles"><summary>Modelli, dimensioni e condizioni</summary><div id="first-options"></div><div id="extra-profiles"></div><p id="specialist-status"></p></details>
    <label class="first-video"><input type="checkbox" id="vf-video-choice"><span>Autorizzo la preparazione da YouTube<small>Selezionerò solo video che posso scaricare ed elaborare. Il download parte quando premo Separa.</small></span></label>
    <p id="first-note" role="status"></p>
    <div class="first-actions"><small class="vf-help-note"><b>Ctrl+H</b> · Guida per la schermata corrente</small><button type="button" class="button primary" id="first-skip">Continua</button></div>
    <button type="button" id="first-more">Tutti i modelli e le opzioni avanzate →</button></div>`;
  document.body.append(dialog);
  const el=id=>dialog.querySelector('#'+id),trigger=document.getElementById('studio-models');
  const items=[['scnet-cpu','Separa voce e strumenti','SCNet · 4 tracce · circa 13 MB','Crea una base e regola voce, batteria, basso e altri strumenti.'],['whisper-base-q5','Sincronizza il testo','Whisper Base · circa 60 MB','Segui le parole sul leggio. Usa la voce separata quando disponibile, altrimenti ascolta il brano.']];
  items.splice(2,0,['cpu6','Separa anche piano e chitarra','Demucs · 6 tracce','Condizioni dei pesi da verificare prima del download.']);
  items.push(['cpu5','Separa chitarra e basso','Specialisti · 5 tracce','Richiede SCNet. Controlla entrambe le fonti.'],['whisper-tiny','Sincronizzazione multilingue','Whisper Tiny','Per testi in più lingue.']);
  items.push(
    ['studio-strings','Archi da Altri','Archi · Studio','Violino, viola e altri archi suonati con arco.'],
    ['studio-choir','Cori da Voce','Cori · Studio','Isola le voci di accompagnamento.'],
    ['studio-drums','Batteria dedicata','Batteria · Studio','Rifinisce la traccia Batteria.']);
  items.push(
    ['studio-harmonica','Armonica','Armonica / Studio','BS-RoFormer (CPU)'],
    ['studio-organ','Organo','Organo / Studio','Organo generico. Da provare anche sull’Hammond.'],
    ['studio-accordion','Fisarmonica','Fisarmonica / Studio','BS-RoFormer (CPU)'],
    ['studio-synth','Sintetizzatore','Sintetizzatore / Studio','BS-RoFormer (CPU)']);
  items.push(...[["studio-guitar", "Chitarra", "Chitarra / Studio", "BS-RoFormer (CPU)"], ["studio-piano", "Piano", "Piano / Studio", "BS-RoFormer (CPU)"], ["studio-percussion", "Percussioni", "Percussioni / Studio", "BS-RoFormer (CPU)"], ["studio-wind", "Fiati", "Fiati / Studio", "BS-RoFormer (CPU)"], ["studio-woodwind", "Legni", "Legni / Studio", "BS-RoFormer (CPU)"], ["studio-brass", "Ottoni", "Ottoni / Studio", "BS-RoFormer (CPU)"], ["studio-violin", "Violino", "Violino / Studio", "BS-RoFormer (CPU)"], ["studio-viola", "Viola", "Viola / Studio", "BS-RoFormer (CPU)"], ["studio-cello", "Violoncello", "Violoncello / Studio", "BS-RoFormer (CPU)"], ["studio-doublebass", "Contrabbasso", "Contrabbasso / Studio", "BS-RoFormer (CPU)"], ["studio-flute", "Flauto", "Flauto / Studio", "BS-RoFormer (CPU)"], ["studio-oboe", "Oboe", "Oboe / Studio", "BS-RoFormer (CPU)"], ["studio-clarinet", "Clarinetto", "Clarinetto / Studio", "BS-RoFormer (CPU)"], ["studio-bassoon", "Fagotto", "Fagotto / Studio", "BS-RoFormer (CPU)"], ["studio-saxophone", "Sassofono", "Sassofono / Studio", "BS-RoFormer (CPU)"], ["studio-trumpet", "Tromba", "Tromba / Studio", "BS-RoFormer (CPU)"], ["studio-trombone", "Trombone", "Trombone / Studio", "BS-RoFormer (CPU)"], ["studio-tuba", "Tuba", "Tuba / Studio", "BS-RoFormer (CPU)"], ["studio-frenchhorn", "Corno", "Corno / Studio", "BS-RoFormer (CPU)"], ["studio-kick", "Cassa", "Cassa / Studio", "BS-RoFormer (CPU)"], ["studio-snare", "Rullante", "Rullante / Studio", "BS-RoFormer (CPU)"], ["studio-toms", "Tom", "Tom / Studio", "BS-RoFormer (CPU)"], ["studio-hh", "Hi-hat", "Hi-hat / Studio", "BS-RoFormer (CPU)"], ["studio-congas", "Congas", "Congas / Studio", "BS-RoFormer (CPU)"], ["studio-tambourine", "Tamburello", "Tamburello / Studio", "BS-RoFormer (CPU)"], ["studio-timpani", "Timpani", "Timpani / Studio", "BS-RoFormer (CPU)"], ["studio-electricguitar", "Chitarra elettrica", "Chitarra elettrica / Studio", "BS-RoFormer (CPU)"], ["studio-acousticguitar", "Chitarra acustica", "Chitarra acustica / Studio", "BS-RoFormer (CPU)"]]);
  const choice=el('vf-video-choice');
  try{choice.checked=localStorage.getItem('vf-video-action-v2')==='1'}catch{}
  choice.onchange=()=>{
   try{localStorage.setItem('vf-video-action-v2',choice.checked?'1':'0')}
   catch{choice.checked=false;notice='Preferenza non salvata. Controlla le impostazioni del browser.'}
   document.dispatchEvent(new Event('vf-video-choice'));paint()
  };
  const choices=new Map();
  let busy=false,notice='',deferred=false;
  const info=id=>id==='scnet-cpu'?(lastState?.id===id?lastState:null):lastState?.localProfiles?.find(p=>p.id===id);
  // Bind the user's permission to the published files and source links of this catalog.
  const key='vf-demand-v1',allow=el('vf-demand');
  const canonical=id=>id==='scnet_int8'?'scnet-cpu':id;
  function identity(id){
    const p=info(id),d=p?.download||p;
    if(!d?.sourceUrl||!d.authorTermsUrl||!(d.totalBytes>0))return '';
    try{for(const u of [d.sourceUrl,d.authorTermsUrl,d.secondSourceUrl].filter(Boolean)){
      const url=new URL(u);if(url.protocol!=='https:'||url.password||url.username)return ''
    }}catch{return ''}
    return JSON.stringify([id,d.sourceUrl,d.secondSourceUrl||'',d.authorTermsUrl,d.totalBytes])
  }
  function permitted(id){
    id=canonical(id);const asset=identity(id);
    try{return !!asset&&items.some(row=>row[0]===id)&&JSON.parse(localStorage.getItem(key)||'{}')[id]===asset}catch{return false}
  }
  const catalog=()=>Object.fromEntries(items.map(([id])=>[id,identity(id)]).filter(x=>x[1]));
  const known=Object.keys(catalog());
  allow.checked=known.length>0&&known.every(permitted);
  allow.indeterminate=!allow.checked&&known.some(permitted);
  allow.disabled=!known.length;
  allow.onchange=()=>{
    try{
      if(allow.checked)localStorage.setItem(key,JSON.stringify(catalog()));else localStorage.removeItem(key);
      notice=allow.checked?'Download al primo utilizzo autorizzato. Nessun download avviato.':'Download automatici disattivati.';
      const skip=el('first-skip');skip.textContent=tr('Continua');
    }catch{allow.checked=false;notice='Non posso salvare la preferenza in questo browser.'}
    document.dispatchEvent(new Event('vf-demand-changed'));paint()
  };
  function offer(id){
    id=canonical(id);const p=info(id);
    return p&&!p.available&&!p.installed&&p.status!=='conflict'&&p.engineReady!==false&&p.memoryReady!==false&&p.diskReady!==false&&
      identity(id)&&choices.has(id)?(p.download||p).totalBytes:0;
  }
  function modelLabel(sub, bytes=0) {
    // Translate the instrument, preserving the Studio suffix, product name and units.
    const [profile, approx] = sub.split(' · circa ');
    const suffix = profile.match(/ (?:·|\/) Studio$/)?.[0] || '';
    const name = suffix ? tr(profile.slice(0, -suffix.length)) + suffix : tr(profile);
    if(bytes>0)return name+' · '+Math.round(bytes/1000000)+' MB';
    return approx ? name+' · '+tr('circa')+' '+approx : name;
  }
  function translateGate(gate){
    for(const node of gate.querySelectorAll('strong,p,a,button')){
      for(const part of node.childNodes){
        if(part.nodeType===3 && part.nodeValue.trim() && part.nodeValue.trim()!=='·')
          part.nodeValue=tr(part.nodeValue);
      }
    }
  }
  async function request(id){
    id=canonical(id);
    if(info(id)?.available)return;
    if(can(id))return ensure(id);
    const bytes=offer(id),signature=identity(id);
    if(!bytes)throw Error(problem(id)||'Modello non disponibile.');
    const d=info(id).download||info(id);
    const dialog=document.createElement('dialog');dialog.className='vfGate';
    dialog.innerHTML='<strong></strong><p>Il modello si scarica una volta e resta su questo PC. Verifica le condizioni prima di scaricarlo.</p><p><a target="_blank" rel="noopener noreferrer">Fonte</a> · <a target="_blank" rel="noopener noreferrer">Condizioni</a></p><button class="button secondary" type="button">Annulla</button> <button class="button primary" type="button">Autorizzo e scarico</button>';
    translateGate(dialog);
    dialog.querySelector('strong').textContent=tr(choices.get(id).sub.split(' · ')[0])+' · '+Math.ceil(bytes/1e6)+' MB';
    const links=dialog.querySelectorAll('a');links[0].href=d.sourceUrl;links[1].href=d.authorTermsUrl;
    document.body.append(dialog);
    const ok=await new Promise(resolve=>{
      dialog.onclose=()=>resolve(dialog.returnValue==='yes');
      dialog.querySelector('.secondary').onclick=()=>dialog.close('no');
      dialog.querySelector('.primary').onclick=()=>dialog.close('yes');
      dialog.showModal();
    });
    dialog.remove();
    if(!ok)throw Error('Download annullato.');
    if(signature!==identity(id))throw Error('Il modello è cambiato. Riprova.');
    await ensure(id,signature);
  }
  function problem(id,once=''){
    id=canonical(id);const p=info(id);
    if(!p)return 'Modello assente dal catalogo. Apri Modelli.';
    if(p.available)return '';
    if(p.engineReady===false)return 'Motore non disponibile in questa installazione. Verifica i componenti in Modelli.';
    if(p.memoryReady===false)return 'RAM disponibile insufficiente. Chiudi le altre applicazioni oppure scegli un modello più leggero.';
    if(p.diskReady===false)return 'Spazio su disco insufficiente. Libera spazio e riprova.';
    if(p.installed||p.status==='conflict')return 'File presenti ma non utilizzabili. Controlla il profilo e le condizioni in Modelli.';
    if(!permitted(id)&&!(once&&once===identity(id)))return 'Apri Modelli per autorizzare il download al primo utilizzo.';
    if(id==='cpu5'&&!lastState.available)return problem('scnet-cpu');
    return '';
  }
  const can=id=>permitted(id)&&!problem(id);
  async function ensure(id,once=''){
    id=canonical(id);
    if(busy||inFlight)throw Error('Preparazione già in corso. Attendi prima di riprovare.');
    busy=true;paint();
    const quiet=!once&&permitted(id);
    const modal=document.createElement(quiet?'div':'dialog');modal.className=quiet?'vfGate vfAutoLoad':'vfGate';
    modal.innerHTML='<strong>Preparo il modello</strong><p role="status" class="deskWaiting">Verifica dei requisiti…</p><progress></progress><button type="button" class="button secondary">Annulla operazione</button>';
    translateGate(modal);
    const msg=modal.querySelector('p'),meter=modal.querySelector('progress');
    if(quiet){
      const cancel=modal.querySelector('button');
      cancel.title=cancel.textContent+'. '+tr('Il download può continuare in Modelli.');
      cancel.setAttribute('aria-label',cancel.title);
      cancel.textContent='×';
      if(typeof modal.showPopover==='function')modal.setAttribute('popover','manual');
    }
    const host=quiet?document.querySelector('dialog[open]:modal'):null;
    (host||document.body).append(modal);
    let stopped=false;
    const stop=()=>{stopped=true;if(quiet)modal.remove();else modal.close()};
    modal.querySelector('button').onclick=stop;
    modal.oncancel=stop;
    function verify(k){
      if(stopped)throw Error('Operazione annullata. Un download già avviato può proseguire in Modelli.');
      if(document.body.classList.contains('live-mode'))throw Error('Preparazione sospesa durante LIVE.');
      const issue=problem(k,once);if(issue)throw Error(issue)
    }
    try{
      if(quiet)modal.showPopover?.();else modal.showModal();
      await refresh();
      for(const k of (id==='cpu5'?['scnet-cpu',id]:[id])){
        verify(k);if(info(k)?.available)continue;
        if(!permitted(k)&&!(once&&once===identity(k)))throw Error('Autorizza il modello in Modelli.');
        const display=tr(choices.get(k).sub.split(' · ')[0]),started=Date.now();
        msg.textContent=display+'…';
        meter.removeAttribute('value');
        const prior=modal.querySelector('.vf-download-hint');
        if(prior)prior.hidden=true;
        if((info(k)?.download||info(k))?.status!=='downloading'){
          if(lastState.status==='downloading'||optionalDownloading(lastState))throw Error('Un altro modello è in download. Attendi e riprova.');
          const core=k==='scnet-cpu';
          const r=await fetch(core?'/api/model-download':'/api/model-download-profile',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(core?{consent:true}:{id:k,consent:true})});
          const result=await r.json();
          if(!r.ok)throw Error(result.error||'Il server non ha avviato il download. Controlla Modelli.');
        }
        if(stopped)verify(k);
        let hint=modal.querySelector('.vf-download-hint');
        if(!hint){
          hint=document.createElement('small');hint.className='vf-download-hint';
          hint.textContent=window.vfT?.('Primo utilizzo · scarico il modello')||'Primo utilizzo · scarico il modello';
          msg.before(hint);
        }
        hint.hidden=false;
        if(!modal.querySelector('.vf-cancel-hint')){
          const note=document.createElement('small');
          note.className='vf-cancel-hint';
          note.textContent=window.vfT?.('Il download può continuare in Modelli.')||'Il download può continuare in Modelli.';
          meter.after(note);
        }
        msg.textContent=tr('Download in corso')+' · '+display+'…';
        for(;;){
          await refresh();verify(k);
          if(info(k)?.available)break;
          const d=info(k)?.download||info(k);
          if(d?.status==='error')throw Error(d.error||'Download interrotto. Verifica la connessione e riprova.');
          if(Date.now()-started>1800000||d?.status!=='downloading')throw Error('Modello non pronto. Controlla lo stato in Modelli.');
          if(d.totalBytes>0){
            meter.max=d.totalBytes;meter.value=d.downloadedBytes||0;
            const elapsed=(Date.now()-started)/1000,left=meter.value>0&&elapsed>3?Math.ceil(elapsed*(meter.max-meter.value)/meter.value):0;
            msg.textContent=display+' · '+Math.round(meter.value/1e6)+' / '+Math.round(meter.max/1e6)+' MB'+(left>0?' · '+tr('circa')+' '+left+' s':'')
          }
          await new Promise(resolve=>setTimeout(resolve,1100));verify(k)
        }
      }
      verify(id)
    }catch(e){if(e instanceof TypeError)throw Error('Connessione al motore interrotta. Verifica lo stato in Modelli.');throw e}
    finally{busy=false;if(!quiet)modal.close();modal.remove();paint()}
  }
  // Keep the Italian keys inside the model protocol. Localize at the UI boundary.
  const localized = async action => {
    try { return await action(); }
    catch (error) {
      if(error instanceof Error && error.message)error.message=tr(error.message);
      throw error;
    }
  };
  Object.assign(window.VFModelSetup,{
    can, ensure:id=>localized(()=>ensure(id)), request:id=>localized(()=>request(id)),
    offer, problem:id=>{const key=problem(id);return key?tr(key):''}, permitted
  });
  const reason=(id,p)=>!p?'Non disponibile in questa versione':p.available?'Pronto':id==='cpu5'&&!lastState?.available?'Installa prima SCNet':id==='scnet-cpu'?(p.status==='conflict'?'File da verificare in Modelli':''):!p.engineReady?'Motore non disponibile':!p.diskReady?'Spazio insufficiente':!p.memoryReady?'Memoria insufficiente':p.installed?'Verifica installazione in Modelli':!p.download?'Download non disponibile':'';
  for(const [id,title,sub,desc] of items){
    const row=document.createElement('div');row.className='first-row';
    row.innerHTML='<label><span><strong></strong><small></small><span></span></span></label><div><b></b> <a target="_blank" rel="noopener noreferrer" hidden>Fonte</a> <a target="_blank" rel="noopener noreferrer" hidden>Condizioni</a></div>';
    row.querySelector('strong').textContent=title;row.querySelector('small').textContent=sub;row.querySelector('span span').textContent=desc;
    row.dataset.profile=id;
    el((id.startsWith('studio-')||['cpu5','whisper-tiny'].includes(id))?'extra-profiles':'first-options').append(row);
    choices.set(id,{row,sub});
  }
  function paint(){
    allow.disabled=busy||!Object.keys(catalog()).length;
    const running=lastState?.status==='downloading'||optionalDownloading(lastState);
    trigger.textContent=tr('Modelli')+(running||busy?' ↓':'');
    for(const [id,{row,sub}] of choices){
      const p=info(id),d=p?.download||p,reasonKey=reason(id,p);
      const reasonText=[p?.installed&&!p.available?'Già installato':'',reasonKey].filter(Boolean).map(tr).join(' · ');
      row.querySelector('small').textContent=modelLabel(sub,d?.totalBytes);
      const active=d?.status==='downloading';
      row.classList.toggle('isLoading',active);
      if(!active)delete row._sample;
      row.querySelector('b').textContent=active
        ? (d.totalBytes ? tr('Download')+' '+Math.round(100*d.downloadedBytes/d.totalBytes)+'%' : tr('Download in corso'))
        : (d?.status==='error'?tr(d.error||'Download non riuscito'):reasonText);
      if(active&&d.totalBytes>0&&Number.isFinite(d.downloadedBytes)){
        const now=performance.now(),x=d.downloadedBytes;
        if(!row._sample||x<row._sample.x)row._sample={now,x};
        const delta=x-row._sample.x,dt=(now-row._sample.now)/1000;
        const seconds=dt>2&&delta>0?Math.ceil(dt*(d.totalBytes-x)/delta):0;
        row.querySelector('b').textContent+=' · '+(x/1048576).toFixed(1)+' / '+(d.totalBytes/1048576).toFixed(1)+' MB'+(seconds>0?' · '+tr('circa')+' '+(seconds<60?seconds+' s':Math.ceil(seconds/60)+' min'):'');
      }
      const [a,b]=row.querySelectorAll('a');safeLink(a,d?.sourceUrl);safeLink(b,d?.authorTermsUrl);
      if(d?.secondSourceUrl){
        let second=row.querySelector('.second-source');
        if(!second){second=document.createElement('a');second.className='second-source';second.target='_blank';second.rel='noopener noreferrer';b.after(second)}
        second.textContent=tr('Seconda fonte');
        safeLink(second,d.secondSourceUrl)
      }
    }
    el('first-more').disabled=busy;
    el('first-note').textContent=notice?tr(notice):'';
    el('first-note').hidden=!notice;
  }
  function remember(){try{localStorage.setItem('vf-first-setup-v3','1')}catch{}}
  el('more-profiles').ontoggle=async()=>{
    if(!el('more-profiles').open)return;
    const label=el('specialist-status');label.textContent=tr('Verifico gli specialisti…');
    try{
     const r=await fetch('/api/track-models'),d=await r.json();
     const g=d.models?.find(x=>x.id==='bs-roformer-guitar');
     label.textContent=tr('Chitarra BS-RoFormer opzionale')+' · '+tr(g?.available?'pronto':g?.installed?'verifica i requisiti':'installazione separata richiesta');
    }catch{label.textContent=tr('Specialisti non verificabili.')}
  };
  const setupLabels=[];
  for(const node of dialog.querySelectorAll('h2,summary,.first-video span,small,button,strong,a,.first-row span span,.first-content>p:first-of-type,.first-content>p:first-of-type>b')){
    if(node.matches('.first-row small'))continue; // paint() handles dynamic sizes.
    for(const part of node.childNodes){
      if(part.nodeType===3&&part.nodeValue.trim())setupLabels.push([part,part.nodeValue]);
    }
  }
  function translateSetup(){
    for(const [part,text] of setupLabels){
      const key=text.trim().replace(/^· /,'');
      part.nodeValue=text.replace(key,()=>window.vfT?.(key)??key);
    }
  }
  new MutationObserver(()=>{translateSetup();paint()}).observe(document.documentElement,{attributes:true,attributeFilter:['lang']});
  function show(){
    translateSetup();
    if(document.body.classList.contains('live-mode'))return;
    if(document.querySelector('dialog[open]:not(#vf-first):not(#vfDesk)')){deferred=true;return}
    el('first-more').hidden=!!document.querySelector('#vfDesk[open]');
    manageOpen=false;dismissed=true;render();paint();
    if(!dialog.open)dialog.showModal();
  }
  dialog.onclose=remember;
  document.addEventListener('close',()=>{if(deferred&&!document.querySelector('dialog[open]')){deferred=false;show()}},true);
  el('first-skip').onclick=()=>{remember();dialog.close()};
  el('first-more').onclick=()=>{dialog.close();reopen.click()};
  trigger.onclick=async()=>{show();try{await refresh()}catch{notice='Impossibile leggere i modelli. Riapri Modelli per riprovare.';paint()}};
  document.addEventListener('vf-lyrics-status',paint);
  document.dispatchEvent(new Event('vf-demand-changed'));
  let seen=false;try{seen=localStorage.getItem('vf-first-setup-v3')==='1'}catch{}
  dismissed=true;translateSetup();render();paint();
  // Opening the library is a listening action. Setup stays available in Models.
  if(!seen && lastState && !lastState.available && !lastState.localProfiles?.some(p=>p.available) &&
     !document.querySelector('#songs-list .songs-row') && document.querySelector('#first-song:not([hidden])'))show();
}

  async function mount() {
    const main = document.querySelector('#main');
    if (!main || document.querySelector('#vf-model-setup')) return;
    box = document.createElement('section');
    box.id = 'vf-model-setup'; box.className = 'vf-model-setup'; box.hidden = true;
    box.setAttribute('aria-labelledby', 'vf-model-title');
    box.innerHTML = '<div class="vf-model-heading"><h2 id="vf-model-title"></h2><p class="vf-model-intro"></p></div><details class="vf-model-details"><summary></summary><p></p><p class="vf-model-provenance"></p><div class="vf-model-links"><a class="vf-model-source" target="_blank" rel="noopener noreferrer"></a><a class="vf-model-terms" target="_blank" rel="noopener noreferrer"></a></div></details><div class="vf-model-actions"><button type="button" class="button primary vf-model-download"></button><button type="button" class="button secondary vf-model-later"></button></div><progress class="vf-model-progress" hidden></progress><p class="vf-model-status" role="status" aria-live="polite"></p>';
    main.insertBefore(box, main.firstChild);
    const songsPanel=document.querySelector('.mp3-import');
    if(songsPanel){
      reopen=document.createElement('button');reopen.type='button';reopen.className='vf-model-reopen';reopen.hidden=true;
      reopen.innerHTML='<svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>';
      reopen.addEventListener('click',()=>{
        manageOpen=true;render();box.scrollIntoView({block:'start',behavior:'smooth'});
        refresh().catch(showConnectionError);
        (start.hidden?later:start).focus();
      });
      songsPanel.append(reopen);
    }
    detail=box.querySelector('details'); start=box.querySelector('.vf-model-download'); later=box.querySelector('.vf-model-later');
    remove=document.createElement('button');remove.type='button';remove.className='button secondary';remove.hidden=true;
    remove.addEventListener('click', removeModel);
    later.before(remove);
    progress=box.querySelector('progress');statusNode=box.querySelector('.vf-model-status');source=box.querySelector('.vf-model-source');terms=box.querySelector('.vf-model-terms');
    for(const profile of optionalProfiles){
      const element=document.createElement('details'), statusId=`vf-${profile.id}-status`;
      element.className='vf-model-details vf-cpu6'; element.dataset.modelId=profile.id;
      element.hidden=true;
      element.innerHTML=`<summary></summary><details><summary class="vf-cpu6-source-title"></summary><p class="vf-cpu6-note"></p><div class="vf-model-links"><a target="_blank" rel="noopener noreferrer"></a><a target="_blank" rel="noopener noreferrer"></a><a target="_blank" rel="noopener noreferrer"></a></div></details><label><input type="checkbox"> <span class="vf-cpu6-consent-text"></span></label><button type="button" class="button secondary" aria-describedby="${statusId}"></button><progress class="vf-model-progress" hidden></progress><p class="vf-model-status" id="${statusId}" role="status"></p>`;
      box.append(element);
      profile.element=element;
      [profile.link,profile.secondLink,profile.termsLink]=element.querySelectorAll('a');
      profile.note=element.querySelector('.vf-cpu6-note');
      profile.meter=element.querySelector('progress');
      profile.consent=element.querySelector('input[type="checkbox"]');
      profile.button=element.querySelector('button');profile.status=element.querySelector(`#${statusId}`);
      profile.consent.addEventListener('change',render);
      profile.button.addEventListener('click',()=>downloadProfile(profile));
    }
    progress.setAttribute('aria-label', tr('Download in corso'));
    document.addEventListener('vf-open-whisper-download', async event => {
      manageOpen = true;
      try { await refresh(); } catch { showConnectionError(); }
      const id = event.detail?.profile === 'whisper-base-q5' ? 'whisper-base-q5' : 'whisper-tiny';
      const whisper = optionalProfiles.find(item => item.id === id).element;
      if (whisper.hidden || box.hidden) return;
      whisper.open = true;
      whisper.scrollIntoView({block:'nearest'});
      whisper.querySelector('summary').focus();
    });
    start.addEventListener('click', download);
    later.addEventListener('click', () => { manageOpen=false; dismissed=true; try { localStorage.setItem('vf-model-notice-dismissed', '1'); } catch {} render(); });
    new MutationObserver(() => { progress.setAttribute('aria-label',tr('Download in corso')); render(); }).observe(document.documentElement,{attributes:true,attributeFilter:['lang']});
    new MutationObserver(render).observe(document.body,{attributes:true,attributeFilter:['class']});
    try { await refresh(); } catch { box.hidden = true; }
    initSetup();
  }

  window.VFModelSetup = {mount,downloadLyrics: id => {
    const profile=optionalProfiles.find(p=>p.id===id && ['whisper-base-q5','whisper-tiny'].includes(id));
    if(profile)return downloadProfile(profile,true);
  }, lyricProfiles: () => (lastState?.localProfiles || []).filter(p => ['whisper-base-q5','whisper-tiny'].includes(p.id) && p.engineReady)};
  document.addEventListener('DOMContentLoaded', () => Promise.resolve(window.vfBoot||window.vfI18nReady).catch(() => {}).then(mount)
    .finally(()=>document.dispatchEvent(new Event('vf-setup-ready'))));
})();
