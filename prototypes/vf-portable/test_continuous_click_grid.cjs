const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const source=fs.readFileSync(require.resolve('./app.js'),'utf8');
const grid=vm.runInNewContext(source.slice(source.indexOf('function vfContinuousClickGrid('),source.indexOf('function validatePreparedBeatMap('))+'\nvfContinuousClickGrid');

test('mantiene il primo battito e gli anticipi musicali, completa un vuoto e il finale',()=>{
  const measured=[3,3.5,4,4.55,5,7,7.5,8];
  assert.deepEqual([...grid(measured,9.1,120)],[3,3.5,4,4.55,5,5.5,6,6.5,7,7.5,8,8.5,9]);
  assert.deepEqual(measured,[3,3.5,4,4.55,5,7,7.5,8]);
});

test('rispetta una variazione di tempo e prolunga il periodo locale alla fine',()=>{
  const measured=[0,.5,1,1.5,2,2.6,3.2,3.8,4.4,5,5.6,6.2];
  const out=[...grid(measured,7.5,120)];
  assert.deepEqual(out.slice(0,measured.length),measured);
  assert.equal(out.length,14);
  assert.ok(Math.abs(out.at(-1)-7.4)<1e-8);
});
