const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const source=fs.readFileSync(require.resolve('./app.js'),'utf8');
function section(start,end){
  const i=source.indexOf(start),j=source.indexOf(end,i+1);
  assert.ok(i>=0&&j>i);
  return source.slice(i,j);
}
test('A measures the current four intervals at playback rate without changing the map',()=>{
  const ctx=vm.createContext({});
  vm.runInContext(section('function livePulseAt(','function showLivePulse('),ctx);
  const beats=Object.freeze([0,.6,1.2,1.8,2.4,2.9,3.4,3.9,4.4]);
  assert.equal(ctx.livePulseAt(beats,0,1),100);
  assert.equal(ctx.livePulseAt(beats,4.5,1),120);
  assert.equal(ctx.livePulseAt(beats,4.5,.9),108);
  assert.equal(ctx.livePulseAt([],0,1),null);
});
test('Selecting A again restores automatic continuous click on an existing manual setting',async()=>{
  const original={base:true,click:{auto:false,volume:0,continuous:false,enabled:false,bpm:95}};
  let loaded=false;
  const ctx=vm.createContext({liveSong:{id:'x',tracks:[]},liveIndex:0,liveSettings:[original],liveEntries:['x'],
    view:'live',liveTempoBySlot:new Map(),liveTempoPending:null,liveTransition:null,mixer:{setClick(){}},
    renderLive(){},updateLiveTools(){},async loadPreparedLiveBeatMap(){loaded=true}});
  vm.runInContext(section('function cancelLiveTempo(','function setLiveTempoBusy('),ctx);
  await ctx.switchLiveTempo('a');
  assert.ok(loaded&&original.click.auto&&original.click.continuous&&original.click.enabled&&original.click.volume>0);
});
test('B preview mutes the right song before loading and remembers its previous gain',async()=>{
  const id='x', saved=[{levels:{bass:66},click:{}},{levels:{bass:72},click:{volume:54}}];
  const ctx=vm.createContext({liveSettings:[],livePreviewList:null,liveEntries:[],liveBassLevels:new Map(),
    liveTempoBySlot:new Map(),allSettings:()=>structuredClone(saved),cancelLiveTransition(){},cancelLiveTempo(){},$:()=>({}),
    view:'live',liveIndex:0,loadLiveSong(){assert.equal(ctx.liveSettings[1].levels.bass,0);ctx.liveTempoBySlot.set(1,{bpm:114})}});
  vm.runInContext(section('async function openLive(list,','// B is a different set'),ctx);
  await ctx.openLive({livePreview:true,songIds:['y',id]}, {index:1,mode:'b',withoutBass:true,bpm:114});
  assert.equal(saved[1].levels.bass,72);
  assert.equal(ctx.liveBassLevels.get(1),72);
  assert.equal(ctx.liveSettings[0].levels.bass,66);
  assert.equal(ctx.liveSettings[1].click.volume,54);
});