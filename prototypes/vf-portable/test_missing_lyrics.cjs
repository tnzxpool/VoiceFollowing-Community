const test=require('node:test');const assert=require('node:assert/strict');const fs=require('node:fs');const vm=require('node:vm');
const js=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const source=js.slice(js.indexOf('function hasLyricsContent(text){'),js.indexOf('async function saveChordpro(id){'))+
  js.slice(js.indexOf('function parseLrc(value){'),js.indexOf('function renderLyricsPanel(){'));
function setup(){
  const hint={hidden:true,querySelector:()=>null},editor={value:''},save={textContent:''},drafts={},calls=[];
  const nodes={'#song-detail .lyrics-missing':hint,'#chordpro-editor':editor,'#doc-save-state':save};
  let resolve;const response=new Promise(r=>resolve=r);
  const ctx={URL,lyricsLookup:new Map(),docDrafts:drafts,savedLyricsText:new Map(),
    scheduleLyricsAlign:id=>calls.push(['schedule',id]),selectedSongId:'song',view:'songs',
    tr:x=>x,$:x=>nodes[x],api:()=>response,renderChordPreview:()=>calls.push('preview')};
  vm.createContext(ctx);vm.runInContext(source,ctx);return {ctx,hint,editor,save,drafts,resolve,calls};
}
test('empty ChordPro metadata, chords and comments show missing lyrics',()=>{
  const s=setup();for(const text of ['', ' \u200b\ufeff ', '{title: Tu}\n{artist: Tozzi}\n[C] [Am] [F]', '# comment\n{start_of_chorus}\n[G7] -- [C]\n{end_of_chorus}', '[C] {comment: verse} [D]']){s.ctx.updateMissingLyricsHint(text);assert.equal(s.hint.hidden,false,text)}
});
test('real text hides hint independent of catalog status, including Unicode and inline chords',()=>{
  const s=setup();for(const text of ['[C]Tu [G]sei', '{title: Song}\n愛してる', '[Am]Καλημέρα', '[C]123', '{comment: note}[F]hello']){s.ctx.updateMissingLyricsHint(text);assert.equal(s.hint.hidden,true,text)}
  s.ctx.updateMissingLyricsHint('');assert.equal(s.hint.hidden,false);
});
test('slow response does not overwrite text already typed into editor',async()=>{
  const s=setup(),pending=s.ctx.loadSongDocument('song');s.editor.value='Testo appena scritto';s.drafts.song=s.editor.value;s.save.textContent='Salvataggio…';s.resolve({chordProText:'Vecchio testo'});await pending;
  assert.equal(s.editor.value,'Testo appena scritto');assert.equal(s.drafts.song,'Testo appena scritto');assert.equal(s.save.textContent,'Salvataggio…');assert.equal(s.hint.hidden,true);
});
test('fresh load updates editor and hint when text is absent',async()=>{
  const s=setup(),pending=s.ctx.loadSongDocument('song');s.resolve({chordProText:'{title: Tu}\n[C]'});await pending;
  assert.equal(s.editor.value,'{title: Tu}\n[C]');assert.equal(s.hint.hidden,false);assert.equal(s.save.textContent,'Salvato');
});
test('a late read preserves the latest confirmed save and draft for the alignment queue',async()=>{
  const s=setup();
  s.drafts.song='Prima versione';
  s.ctx.savedLyricsText.set('song',s.drafts.song);
  const loading=s.ctx.loadSongDocument('song');
  s.editor.value=s.drafts.song='Versione appena salvata';
  s.ctx.savedLyricsText.set('song',s.drafts.song);
  s.resolve({chordProText:'Prima versione'}); await loading;
  assert.equal(s.ctx.savedLyricsText.get('song'),'Versione appena salvata');
  assert.equal(s.editor.value,s.drafts.song);
});
test('retry schedules alignment for newly fetched plain lyrics and preserves synchronized lyrics',async()=>{
  for(const synced of [true,false]){
    const s=setup();s.drafts.song='';
    const fetching=s.ctx.retryLyrics();
    s.resolve({status:'saved',chordProText:'Testo della prova',synced});await fetching;
    assert.equal(s.ctx.savedLyricsText.get('song'),'Testo della prova');
    assert.equal(s.calls.some(call=>Array.isArray(call)&&call[0]==='schedule'),!synced);
  }
});
test('lookup finding an existing saved text queues it only if it has no timed lyrics',async()=>{
  for(const timed of [true,false]){
    const s=setup();s.drafts.song='';
    s.ctx.api=async path=>path==='/api/lyrics/retry'?{status:'existing'}:
      {chordProText:'Testo già salvato',lrc:timed?'[00:02.30]Testo già salvato':''};
    await s.ctx.retryLyrics();
    assert.equal(s.editor.value,'Testo già salvato');
    assert.equal(s.ctx.savedLyricsText.get('song'),s.editor.value);
    assert.equal(s.calls.some(call=>Array.isArray(call)&&call[0]==='schedule'),!timed);
  }
});
test('automatic lookup populates an empty editor without replacing edits during lookup',async()=>{
  const empty=setup();empty.drafts.song='{title: Tu}';
  const found=empty.ctx.retryLyrics();empty.resolve({status:'saved',chordProText:'{title: Tu}\nA sample line'});await found;
  assert.equal(empty.hint.hidden,true);
  assert.equal(empty.editor.value,'{title: Tu}\nA sample line');
  const edited=setup();edited.drafts.song='';
  const pending=edited.ctx.retryLyrics();edited.editor.value=edited.drafts.song='Edited while waiting';
  edited.resolve({status:'saved',chordProText:'A sample line'});await pending;
  assert.equal(edited.editor.value,'Edited while waiting');
});
