const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const source = require('node:fs').readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
function section(start,end){
  const from=source.indexOf(start),to=source.indexOf(end,from);
  assert.ok(from>=0&&to>from, start);
  return source.slice(from,to);
}
function studio(){
  const data={
    separationProfiles:[{id:'cpu6',installed:false},{id:'scnet_int8',available:true}],
    studioProfiles:[{id:'studio-wind',installed:false},{id:'studio-trumpet',available:true}],
    capabilities:{trackRecalculate:true,studioFilters:[
      ['bass','bass','cpu6'],
      ['other','wind','studio-wind'],
      ['wind','trumpet','studio-trumpet'],
      ['other','trumpet','studio-trumpet'],
    ]},
  };
  const ctx={
    data,tr:s=>s,labels:{wind:'Fiati',trumpet:'Tromba',other:'Altri',bass:'Basso'},
    VFModelSetup:{offer:id=>id==='studio-wind'?77400000:0,can:()=>false,problem:()=>''},
  };
  vm.runInNewContext(
    section('function supportsRole(','function vfChoiceHelp(')+
    section('function vfCanPrepare(','function vfLazyAudio(')+
    section('function vfProfileIssue(','function renderPreparationModel(')+
    section('function vfDeskActions(','function mountStudio('),
    ctx,
  );
  return ctx;
}
const song={id:'a1',tracks:[{id:'bass'},{id:'other'},{id:'wind'}]};
const plain=value=>JSON.parse(JSON.stringify(value));
test('cleanup uses the isolated bass, mix recovery starts from the original, neither auto-saves',()=>{
  const ctx=studio(),modes=ctx.vfDeskActions(song,'bass');
  assert.equal(modes.extract.length,0);
  assert.deepEqual(plain(ctx.vfDeskPayload(song,modes.clean[0])),
    {songId:'a1',sourceRole:'bass',targetRole:'bass',modelId:'cpu6',autoAdd:false});
  assert.deepEqual(plain(ctx.vfDeskPayload(song,modes.mix[0])),
    {songId:'a1',modelId:'scnet_int8',autoAdd:false});
});
test('extract winds from other and trumpet from winds only when the server offers each route',()=>{
  const ctx=studio(),first=ctx.vfDeskActions(song,'other'),next=ctx.vfDeskActions(song,'wind');
  assert.equal(first.extract[0].to,'trumpet','already installed providers are suggested first');
  const wind=first.extract.find(m=>m.to==='wind');
  assert.deepEqual(plain(ctx.vfDeskPayload(song,wind)),
    {songId:'a1',sourceRole:'other',targetRole:'wind',modelId:'studio-wind',autoAdd:false});
  assert.deepEqual(plain(ctx.vfDeskPayload(song,next.extract[0])),
    {songId:'a1',sourceRole:'wind',targetRole:'trumpet',modelId:'studio-trumpet',autoAdd:false});
  assert.equal(next.mix.length,0);
  assert.equal(ctx.vfDeskFamily('trumpet'),'Ottoni');
  assert.equal(ctx.vfDeskFamily('saxophone'),'Legni');
  ctx.data.capabilities.trackRecalculate=false;
  assert.deepEqual(plain(ctx.vfDeskActions(song,'other')),{clean:[],extract:[],mix:[]});
});
test('opening a track does not request or download a model and exposes size and resource issues',()=>{
  const ctx=studio();
  ctx.VFModelSetup.ensure=ctx.VFModelSetup.request=()=>assert.fail('automatic download');
  const {extract}=ctx.vfDeskActions(song,'other');
  const info=ctx.vfDeskModelInfo(extract.find(m=>m.to==='wind'));
  assert.equal(info.caption,'Scarica e prova');
  assert.match(info.note,/78 MB/);
  const local=ctx.vfDeskModelInfo(extract.find(m=>m.to==='trumpet'));
  assert.equal(local.caption,'Crea prova');
  const blocked=ctx.vfDeskModelInfo({id:'cpu6',memoryReady:false});
  assert.equal(blocked.enabled,false);
  assert.match(blocked.note,/RAM/);
});
test('PCM waveform reads interleaved stereo progressively without a second full decoded buffer',async()=>{
  const ctx=studio(),frames=44100,body=Buffer.alloc(44+4*frames);
  body.write('RIFF',0);body.writeUInt32LE(36+4*frames,4);body.write('WAVEfmt ',8);
  body.writeUInt32LE(16,16);body.writeUInt16LE(1,20);body.writeUInt16LE(2,22);
  body.writeUInt32LE(44100,24);body.writeUInt32LE(176400,28);
  body.writeUInt16LE(4,32);body.writeUInt16LE(16,34);
  body.write('data',36);body.writeUInt32LE(4*frames,40);
  body.writeInt16LE(-16384,44+4*22000+2);
  body.writeInt16LE(24576,44+4*33000);
  const chunks=new ReadableStream({
    start(controller){
      for(let i=0;i<body.length;i+=257)controller.enqueue(body.subarray(i,i+257));
      controller.close();
    }
  });
  ctx.fetch=async()=>new Response(chunks,{headers:{'Content-Length':String(body.length)}});
  const peaks=await ctx.vfDeskPeaks('/media/a1/bass',new AbortController().signal);
  assert.equal(peaks.length,400);
  assert.equal(peaks[Math.floor(22000*400/44100)],.5);
  assert.equal(peaks[Math.floor(33000*400/44100)],.75);
  assert.equal(peaks[0],0);
});
test('oversized waveform cancels streaming and leaves the transport independent of analysis',async()=>{
  const ctx=studio();let cancelled=false;
  ctx.fetch=async()=>new Response(new ReadableStream({cancel(){cancelled=true}}),
    {headers:{'Content-Length':'900000000'}});
  await assert.rejects(ctx.vfDeskPeaks('/media/a1/other',new AbortController().signal),/audio/);
  assert.equal(cancelled,true);
});

test('original-only imports can be separated; compare a new part against the right source',()=>{
  const ctx=studio(),original={id:'a2',tracks:[{id:'original'}]};
  const mixes=ctx.vfDeskActions(original,'original').mix;
  assert.deepEqual(Array.from(mixes,m=>m.id),['scnet_int8','cpu6']);
  assert.equal(ctx.vfDeskReference(original,{},'drums'),'original');
  assert.equal(ctx.vfDeskReference(song,{},'vocals'),'audio');
  assert.equal(ctx.vfDeskReference(song,{sourceRole:'wind'},'trumpet'),'wind');
  assert.equal(ctx.vfDeskReference(song,{sourceRole:'other'},'wind'),'wind');
});
