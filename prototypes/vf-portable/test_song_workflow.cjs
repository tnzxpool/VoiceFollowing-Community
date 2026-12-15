const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm');
const source=require('node:fs').readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const code=(a,b)=>source.slice(source.indexOf(a),source.indexOf(b,source.indexOf(a)));
test('stage directions are removed before inserting chords and the clock is retained',()=>{
 const ctx={vfClean:v=>v};
 vm.runInNewContext(code('function parseLrc(','function renderLyricsPanel(')+code('function vfExternalLyrics(','function vfSuggestions('),ctx);
 const r={text:'[Musica]\nA te',lrc:'[00:02.00][Musica]\n[00:04.25]A te',wordStartsMs:[[2000],[4250,4800]]};
 assert.equal(ctx.vfExternalLyrics(r,true),'A te');
 assert.equal(r.lrc,'[00:04.250]A te');assert.equal(r.wordStartsMs[0][0],4250);
 assert.equal(ctx.vfExternalLyrics({text:'[Musica] Canto'},true),'Canto');
});
test('only compatible source and specialist combinations are offered',()=>{
 const data={capabilities:{studioFilters:[['other','piano','studio-piano'],['vocals','choir','studio-choir'],['piano','piano','studio-piano']]},
  studioProfiles:[{id:'studio-piano'},{id:'studio-choir'}],separationProfiles:[{id:'cpu6'}]};
 const ctx={data,tr:v=>v,labels:{}},song={tracks:[{id:'other'},{id:'vocals'}]};
 vm.runInNewContext(code('function supportsRole(','function vfChoiceHelp('),ctx);
 const all=ctx.trackRecalculationModels(null,song);
 assert.deepEqual(Array.from(all,m=>m.key).sort(),['cpu6','studio-choir/vocals/choir','studio-piano/other/piano']);
 assert.equal(ctx.trackRecalculationModels('vocals',song).filter(m=>m.to).length,1);
});

test('studio reports measured progress and suspends stale estimates',()=>{
 const ctx={esc:s=>s,tr:s=>s,labels:{strings:'Archi'}};
 vm.runInNewContext(code('function vfWorkReport(','function renderTrackRecalculation('),ctx);
 const job={targetRole:'strings',status:'running',elapsedSeconds:64,progress:25,blocks:{done:2,total:8,elapsed:60,remainingSeconds:180,age:3}};
 assert.match(ctx.vfWorkReport(job),/Archi.*2 .*8.*25%.*1 min 4 s.*2 min 57 s/);
 job.blocks.age=121;
 assert.match(ctx.vfWorkReport(job),/stima sospesa/);
 assert.match(ctx.vfWorkReport({status:'queued'}),/value="0"/);
});

test('legacy Mac preview accepts new instruments only, never replaces a track',async()=>{
 const song={tracks:[{id:'other'}]},calls=[];
 const ctx={vfPackagePlatform:'mac',api:async(path,opts)=>{if(!opts)return song;calls.push(JSON.parse(opts.body));return {status:'accepted'}}};
 vm.runInNewContext(code('const vfLegacyAdds=', 'async function vfTrackUpdate('),ctx);
 const job={id:'a',songId:'b',status:'ready',canAccept:true,candidates:[{id:'strings'}]};
 ctx.vfRememberExtraction(job,song);
 await ctx.vfFinishExtraction({...job,candidates:[...job.candidates,{id:'other'}]},'/test');
 assert.equal(calls.length,0);
 const accepted=await ctx.vfFinishExtraction(job,'/test');
 assert.equal(accepted.addedRoles[0],'strings');
 song.tracks.push({id:'strings'});
 await ctx.vfFinishExtraction(job,'/test');
 assert.equal(calls.length,1);
});
