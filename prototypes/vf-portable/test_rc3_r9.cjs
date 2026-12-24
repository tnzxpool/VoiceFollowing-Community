const test=require('node:test'),assert=require('node:assert/strict');
const src=require('node:fs').readFileSync(require.resolve('./app.js'),'utf8');
const {liveAnchors,validatePreparedBeatMap}=require('node:vm').runInNewContext(src.slice(src.indexOf('function validatePreparedBeatMap('),src.indexOf('function stopMixer('))+'\n({liveAnchors,validatePreparedBeatMap})');
const {consensus}=require('./beat-detector.js');
test('irregular short clip cannot override manual tempo',()=>{
 const map={beats:[0,.5002,.99,1.435,1.84,2.32,2.69,3.141,3.58,4.02,4.50,5.03,5.575,6.03,6.50,7.015,7.485,7.915],bpm:127.29,offset:0};
 assert.equal(validatePreparedBeatMap({status:'ready',map},8),null);
 map.beats=[0,.5,1,1.5,2,2.5,3,4];map.bpm=120;
 assert.equal(validatePreparedBeatMap({status:'ready',map},8),map);
});
test('preserve anchors during intro reconstruction',()=>{
 const beats=Array.from({length:16},(_,i)=>4.63+i*.5);
 const out=liveAnchors({beats,bpm:120});
 assert.ok(Math.abs(out[0]-.13)<1e-6);
 assert.ok(beats.every(x=>out.includes(x)));
});
test('reject stray double pulse without mutating map',()=>{
 const beats=[0,.5,.56,1,1.5,2,2.5,3,3.5];
 assert.equal(liveAnchors({beats,bpm:120}).length,8);
 assert.equal(beats.length,9);
});
test('reject ambiguous speed and ignore single outlier',()=>{
 const windows=arr=>arr.map((bpm,i)=>({start:i,beat:{bpm,confidence:.6,offset:0}}));
 assert.equal(consensus(windows([90,120,70])),null);
 assert.equal(consensus(windows([90,120,120,120,121])).bpm,120);
});
