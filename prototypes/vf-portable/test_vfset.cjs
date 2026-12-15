const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm');
const fs=require('node:fs'),path=require('node:path'),{crc32}=require('node:zlib');
const source=fs.readFileSync(path.join(__dirname,'app.js'),'utf8');
const ctx={TextDecoder,setTimeout,vfVerseRows:s=>s.split('\n'),vfInstrumental:()=>false};
vm.runInNewContext(source.slice(source.indexOf('async function vfReadSet('),source.indexOf('let vfOpenFile=')),ctx);
const id='0123456789abcdef',prefix='songs/'+id+'/';
function pack(entries){
 const files=[],central=[];let offset=0;
 for(const [name,data] of entries){
  const key=Buffer.from(name),raw=Buffer.from(data),crc=crc32(raw);
  const local=Buffer.alloc(30),record=Buffer.alloc(46);
  local.writeUInt32LE(0x04034b50);record.writeUInt32LE(0x02014b50);
  for(const [buffer,pos] of [[local,14],[record,16]]){
   buffer.writeUInt32LE(crc,pos);buffer.writeUInt32LE(raw.length,pos+4);
   buffer.writeUInt32LE(raw.length,pos+8);buffer.writeUInt16LE(key.length,pos+12);
  }
  record.writeUInt32LE(offset,42);files.push(local,key,raw);central.push(record,key);offset+=30+key.length+raw.length;
 }
 const end=Buffer.alloc(22),dir=Buffer.concat(central);
 end.writeUInt32LE(0x06054b50);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);
 end.writeUInt32LE(dir.length,12);end.writeUInt32LE(offset,16);
 return Buffer.concat([...files,dir,end]);
}
function fixture(n=1){
 const song={id,title:'Demo',artist:'VF',duration:10,audioFormat:'wav',tracks:Array.from({length:n},(_,i)=>({id:'role'+i,label:'Piano',format:'wav'}))};
 const doc={schema:'voicefollowing-setlist-v2',title:'Set',songs:[song],entries:[{songId:id,levels:{role0:63}},{songId:id,levels:{role0:0}}]};
 return [['manifest.json',JSON.stringify(doc)],[prefix+'lyrics.chordpro','[Am]Hello'],[prefix+'lyrics.lrc','[00:00.01]Hello'],[prefix+'audio.wav','original'],...song.tracks.map(t=>[prefix+'stems/'+t.id+'.wav','track-audio'])];
}
test('direct vfset, independent repeat levels, lazy media and text',async()=>{
 const list=await ctx.vfReadSet(new Blob([pack(fixture())]));
 const song=list.songs.get(list.songIds[0]);
 assert.equal(list.settings[0].levels.role0,63);assert.equal(list.settings[1].levels.role0,0);
 assert.equal(song.chordProText,undefined);await song.loadText();
 assert.equal(song.lyrics,'Hello');assert.equal(song.chordProText,'[Am]Hello');
 assert.equal(Buffer.from(await song.fileAudio('role0')).toString(),'track-audio');
});
test('many tracks offer the mix instead of allocating all channels',async()=>{
 const list=await ctx.vfReadSet(new Blob([pack(fixture(13))]));
 const song=list.songs.get(list.songIds[0]);assert.ok(song.light);
 assert.equal(Buffer.from(await song.fileAudio('original')).toString(),'original');
});
test('duplicate names, bad paths, incorrect checksums and truncation fail closed',async()=>{
 const data=fixture();
 for(const bytes of [pack(data.slice(0,-1)),pack([...data,data[1]]),pack([...data,['../example','x']]),pack(data).subarray(0,-1)]){
  await assert.rejects(ctx.vfReadSet(new Blob([bytes])));
 }
 const bad=pack(data);bad[bad.indexOf('track-audio')]^=1;
 const set=await ctx.vfReadSet(new Blob([bad]));
 await assert.rejects(set.songs.get(set.songIds[0]).fileAudio('role0'));
});
