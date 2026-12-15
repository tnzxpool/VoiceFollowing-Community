const test=require('node:test');const assert=require('node:assert/strict');const fs=require('node:fs');const vm=require('node:vm');
const js=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const source=js.slice(js.indexOf('function defaultLevels(id){'),js.indexOf('function allSettings(list){'));
function setup(tracks,preset={}){const data={mixPresets:{song:preset}};const ctx={data,songById:()=>({tracks})};vm.createContext(ctx);vm.runInContext(source,ctx);return ctx}
test('defaultGain zero turns off newly tagged base instrument and leaves existing defaults unchanged',()=>{
  const c=setup([{id:'guitar',defaultGain:0},{id:'bass'},{id:'vocals'},{id:'custom'},{id:'piano',defaultGain:30}]);
  assert.deepEqual(JSON.parse(JSON.stringify(c.defaultLevels('song'))),{guitar:0,bass:80,vocals:0,custom:0,piano:80});
});
test('saved mix preset overrides metadata, including explicit zero',()=>{
  const c=setup([{id:'guitar',defaultGain:0},{id:'bass',defaultGain:0}],{guitar:65,bass:0});
  assert.equal(c.defaultLevels('song').guitar,65);assert.equal(c.defaultLevels('song').bass,0);
});
test('saved per-setlist levels take priority over preset and defaults, including zero',()=>{
  const c=setup([{id:'guitar',defaultGain:0},{id:'bass'},{id:'piano'}],{guitar:65,bass:80});
  const result=c.settingsFor({songIds:['song'],settings:[{levels:{guitar:0,bass:37,piano:0}}]},0);
  assert.equal(result.levels.guitar,0);assert.equal(result.levels.bass,37);assert.equal(result.levels.piano,0);
  const other=c.settingsFor({songIds:['song'],settings:[{levels:{guitar:81}}]},0);
  assert.equal(other.levels.guitar,81);assert.equal(other.levels.bass,80);
});
test('a removed track is ignored without changing the saved setlist',()=>{
  const c=setup([{id:'bass'},{id:'guitar',defaultGain:0}]);
  const list={songIds:['song'],settings:[{levels:{bass:20,other:75,guitar:50}}]};
  const result=c.settingsFor(list,0);
  assert.equal(result.levels.bass,20);
  assert.equal(result.levels.guitar,50);
  assert.equal(Object.hasOwn(result.levels,'other'),false);
  assert.equal(list.settings[0].levels.other,75);
});
