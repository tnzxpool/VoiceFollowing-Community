const test=require('node:test');const assert=require('node:assert/strict');const fs=require('node:fs');const vm=require('node:vm');
const src=fs.readFileSync(require.resolve('./app.js'),'utf8');const start=src.indexOf('class StreamingStemMixer extends StemMixer{');const end=src.indexOf('\n  async pause(){',src.indexOf('\n  async play(){',start));
const clickGain=vm.runInNewContext(src.slice(src.indexOf('const CLICK_MAX_GAIN'),src.indexOf('let data ='))+'\nclickOutputGain');
test('il click ha un volume più udibile e rispetta zero, OFF e fondo scala',()=>{
 assert.equal(clickGain({enabled:false,volume:100}),0);
 assert.equal(clickGain({enabled:true,volume:0}),0);
 assert.equal(clickGain({enabled:true,volume:150}),.34);
 assert.ok(Math.abs(clickGain({enabled:true,volume:35})-.119)<1e-8);
});
const play=src.slice(src.indexOf('  async play(){',start),end).replace(/^  async play\(\)/,'async function play()');const context={tr:x=>x};vm.createContext(context);vm.runInContext(play,context);
test('count-in segue anchor effettivo anche se il lettore parte in ritardo',async()=>{let clicks=[];const m={context:{currentTime:10,resume:async()=>{}},speed:1,click:{enabled:true,auto:false,bpm:120,offset:.2},engine:{latencySeconds:.2,currentPosition:()=>0,play:async function(when){this.anchorTime=when+.3},pause:async()=>{}},stopClickSources(){},scheduleClickAt(t){clicks.push(t)},scheduleClicks(){},tick(){}};await context.play.call(m);assert.equal(clicks.length,4);for(let i=1;i<4;i++)assert.ok(Math.abs(clicks[i]-clicks[i-1]-.5)<1e-8);assert.ok(Math.abs(clicks[3]+.5-(m.engine.anchorTime+.2))<1e-8)});
test('senza click non pianifica count-in',async()=>{let clicks=[];const m={context:{currentTime:10,resume:async()=>{}},speed:1,click:{enabled:false,bpm:120,offset:0},engine:{latencySeconds:.2,currentPosition:()=>0,play:async()=>{}},stopClickSources(){},scheduleClickAt(t){clicks.push(t)},scheduleClicks(){},tick(){}};await context.play.call(m);assert.equal(clicks.length,0)});
test('four ticks lead to the first measured beat after a long intro',async()=>{
 const output=[];
 const mixer={context:{currentTime:10,resume:async()=>{}},speed:1.25,beatMap:[6.25,6.875,7.5],
   click:{enabled:true,auto:true,detected:true,bpm:120,offset:0,phaseTrimMs:-30},
   engine:{latencySeconds:.2,currentPosition:()=>0,play:async function(when){this.anchorTime=when},pause:async()=>{}},
   stopClickSources(){},scheduleClickAt(time){output.push(time)},scheduleClicks(){},tick(){}};
 await context.play.call(mixer);
 assert.equal(output.length,4);
 for(let index=0;index<4;index++){
   assert.ok(Math.abs(output[index]-(mixer.engine.anchorTime+5-(4-index)*.5-.03))<1e-8);
 }
});
const processor=vm.runInNewContext(src.slice(src.indexOf('function vfContinuousClickGrid('),src.indexOf('function validatePreparedBeatMap('))+
  src.slice(src.indexOf('class StemMixer{'),src.indexOf('function updateLyrics(time,transport)'))+'\nStreamingStemMixer');
function transport({rate=1,position=1,now=100,map=[0,.51,1.02,1.55,2.1],continuous=true,end=2.2}={}){
 const plans=[],gates=[],stops=[];
 const clock={anchorTime:now,anchorPosition:position,rate,currentPosition:()=>position};
 const bus={currentTime:now,createGain:()=>{const events=[];plans.push(events);const gate={connect(){},disconnect(){},gain:{setValueCurveAtTime(curve,time){events.push(time)}}};gates.push(gate);return gate},
   createBufferSource:()=>({connect(){},disconnect(){},start(){},stop(time){stops.push(time)}})};
 const mixer=Object.assign(Object.create(processor.prototype),{context:bus,engine:clock,playing:true,sourceDuration:end,click:{enabled:true,continuous,volume:35,auto:!!map,bpm:120,offset:0},clickSources:new Set(),beatMap:map});
 return {mixer,clock,plans,stops};
}
test('la griglia completa viene affidata al clock audio, anche dopo un salto e a velocità diverse',()=>{
 for(const rate of [.75,1,1.25]){const {mixer,plans}=transport({rate});mixer.scheduleClicks();assert.equal(plans.length,1);
  for(const [index,beat] of [1.02,1.55,2.1].entries())assert.ok(Math.abs(plans[0][index]-(100+(beat-1)/rate))<1e-8);
  assert.equal(plans[0].length,3);}
});
test('la griglia manuale programma anche i colpi lontani e si ferma prima della fine del brano',()=>{
 const {mixer,plans}=transport({map:null,end:12});mixer.scheduleClicks();assert.equal(plans[0].length,22);assert.equal(plans[0].at(-1),110.5);
});
test('al cambio di velocità ogni colpo usa il clock valido per la sua posizione',()=>{
 const {mixer,clock,plans}=transport({map:[1.2,1.7,2.2],end:2.4});
 Object.assign(clock,{previousClock:{anchorTime:99,anchorPosition:0,rate:1},anchorTime:100.5,anchorPosition:1.5,rate:2});
 mixer.scheduleClicks();assert.deepEqual(plans[0],[100.2,100.6,100.85]);
});
test('il salto in play cancella il vecchio piano e programma subito i nuovi colpi',async()=>{
 const {mixer,clock,plans,stops}=transport({position:0,map:null,end:150});mixer.speed=1;mixer.seekPending=null;mixer.tick=()=>{};
 clock.seek=async p=>{clock.anchorPosition=p;clock.currentPosition=()=>p;clock.anchorTime=105;clock.playing=true};
 mixer.scheduleClicks();await mixer.seek(131);assert.equal(plans.length,2);assert.ok(stops.includes(undefined));
 assert.equal(plans[1][0],105);assert.equal(plans[1].at(-1),123.5);
});

test('la correzione di fase ricalcola il click in millisecondi senza modificare la mappa',()=>{
 const beats=[1.2,1.67,2.21];
 const {mixer,plans}=transport({rate:1.25,map:beats,end:2.4});
 mixer.scheduleClicks();
 const before=[...plans[0]];
 mixer.setClick({...mixer.click,phaseTrimMs:30});
 assert.equal(plans.length,2);
 assert.deepEqual(mixer.beatMap,beats);
 for(const [index,time] of plans[1].entries())assert.ok(Math.abs(time-before[index]-.03)<1e-8);
});
test('la scaletta ripristina la propria correzione e apre gli archivi precedenti',()=>{
 const source=src.slice(src.indexOf('function settingsFor('),src.indexOf('function allSettings('));
 const settings=vm.runInNewContext(source+'\nsettingsFor',{defaultLevels:()=>({})});
 const list={songIds:['song-a','song-b'],settings:[{click:{auto:true,phaseTrimMs:-30}},{}]};
 assert.equal(settings(list,0).click.phaseTrimMs,-30);
 assert.equal(settings(list,0).click.auto,true);
 assert.equal(settings(list,1).click.phaseTrimMs,undefined);
});
