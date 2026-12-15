const test=require('node:test');
const assert=require('node:assert/strict');
const {detect}=require('./beat-detector.js');

function pulseTrack(bpm,offset,seconds=32){
  const sampleRate=1000,data=new Float32Array(sampleRate*seconds);
  for(let beat=offset;beat<seconds;beat+=60/bpm){
    const start=Math.round(beat*sampleRate);
    for(let i=0;i<35&&start+i<data.length;i++)data[start+i]=Math.exp(-i/7)*(1-.2*(Math.round((beat-offset)*bpm/60)%2));
  }
  return {sampleRate,length:data.length,numberOfChannels:1,getChannelData:()=>data};
}

test('stima il tempo e la fase del click da una batteria regolare',()=>{
  const beat=detect(pulseTrack(120,.23));
  assert.ok(beat);
  assert.equal(beat.bpm,120);
  assert.ok(Math.abs(beat.offset-.23)<.04,JSON.stringify(beat));
});

test('riconosce una velocità diversa senza inventare battiti nel silenzio',()=>{
  const beat=detect(pulseTrack(90,.18));
  assert.ok(beat);
  assert.equal(beat.bpm,90);
  assert.equal(detect({sampleRate:1000,length:32000,numberOfChannels:1,getChannelData:()=>new Float32Array(32000)}),null);
});
test('mantiene i BPM frazionari per limitare la deriva su un brano lungo',()=>{
 const measured=detect(pulseTrack(87.6,.18,60)); assert.ok(measured); assert.ok(Math.abs(measured.bpm-87.6)<.12,JSON.stringify(measured));
 const drift=Math.abs(180*(measured.bpm-87.6)/87.6); assert.ok(drift<.25,`drift=${drift}`);
});
test('la griglia segue un tempo lentamente variabile',()=>{
 const sr=1000, seconds=120,data=new Float32Array(seconds*sr),truth=[];let t=.21;
 while(t<seconds){truth.push(t);let k=Math.round(t*sr);for(let i=0;i<30&&k+i<data.length;i++)data[k+i]=Math.exp(-i/7);t+=60/(88+2*t/seconds)}
 const windows=[];for(let start=0;start<=90;start+=15){let chunk=data.subarray(start*sr,(start+30)*sr);windows.push({start,length:30,beat:detect({sampleRate:sr,length:chunk.length,numberOfChannels:1,getChannelData:()=>chunk})})}
 const grid=require('./beat-detector.js').mapFromWindows(windows,seconds);assert.ok(grid,JSON.stringify(windows));const errors=truth.filter(x=>x>15&&x<105).map(x=>Math.min(...grid.map(y=>Math.abs(x-y))));const mean=errors.reduce((a,b)=>a+b,0)/errors.length;assert.ok(mean<.08,`mean=${mean}`);
});
test('una stima a tempo doppio non interrompe la griglia',()=>{
 const period=.375, offset=.125;
 const windows=Array.from({length:6},(_,index)=>{
  const start=index*15;
  return {start,length:30,beat:{bpm:index%2?80:160,offset,confidence:.85}};
 });
 const grid=require('./beat-detector.js').mapFromWindows(windows,105);
 assert.ok(grid?.length>250);
 for(let i=1;i<grid.length;i++)assert.ok(Math.abs(grid[i]-grid[i-1]-period)<.00001);
});
