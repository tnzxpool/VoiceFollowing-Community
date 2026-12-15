const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');

const js=fs.readFileSync(path.join(__dirname,'app.js'),'utf8');
const source=js.slice(js.indexOf('function defaultLevels(id){'),js.indexOf('function settingsFor('));

test('original MP3 is audible, while a 53-track song does not activate every track',()=>{
  const songs=new Map([
    ['original',{tracks:[{id:'original'}]}],
    ['large',{tracks:[{id:'drums'},{id:'bass'},{id:'guitar'},{id:'piano'},{id:'other'},
      ...Array.from({length:48},(_,i)=>({id:`extra_${i}`}))]}]
  ]);
  const context={data:{mixPresets:{}},songById:id=>songs.get(id)};
  vm.createContext(context);
  vm.runInContext(source,context);
  assert.equal(context.defaultLevels('original').original,80);
  const levels=context.defaultLevels('large');
  assert.equal(Object.keys(levels).length,53);
  assert.equal(Object.values(levels).filter(gain=>gain>0).length,5);
});
