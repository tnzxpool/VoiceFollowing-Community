import {test} from 'node:test';
import assert from 'node:assert/strict';
import {VFActiveBlockMixer} from './vf-active-block-mixer.mjs';

test('53 tracce spente non aprono sorgenti; una riattivazione legge la posizione corrente', async () => {
  const calls = [], closed = [];
  const tracks = Array.from({length:53}, (_, i) => ({id:`t${i}`, gain:0, open:async()=>{
    calls.push(['open', i]);
    return {length:1000, sampleRate:100, read:async(a,b)=>{
      calls.push(['read',i,a,b]); return [new Float32Array(b-a).fill(0.5),new Float32Array(b-a).fill(0.25)];
    },close:async()=>closed.push(i)};
  }}));
  const mixer = new VFActiveBlockMixer({tracks, length:1000, sampleRate:100});
  const silent = await mixer.read(100,110);
  assert.deepEqual(calls, []); assert.ok(silent[0].every(x=>x===0));
  await mixer.setGain('t42', 1);
  const sound = await mixer.read(350,360);
  assert.deepEqual(calls, [['open',42],['read',42,350,360]]);
  assert.ok(sound[0].every(x=>x===0.5)); assert.ok(sound[1].every(x=>x===0.25));
  await mixer.setGain('t42', 0); assert.deepEqual(closed, [42]);
  await mixer.read(360,370); assert.equal(calls.length, 2);
  await mixer.setGain('t42', 1); await mixer.read(500,510);
  assert.deepEqual(calls.slice(-2), [['open',42],['read',42,500,510]]);
  await mixer.close(); assert.deepEqual(closed,[42,42]);
});

test('somma stereo con livelli senza mutare i campioni sorgente', async () => {
  const left = new Float32Array([0.25,-0.25]), right = new Float32Array([0.5,-0.5]);
  const open = async()=>({length:2,sampleRate:10,read:async()=>[left,right]});
  const mixer = new VFActiveBlockMixer({tracks:[{id:'a',gain:1,open},{id:'b',gain:0.5,open}],sampleRate:10,length:2});
  const [l,r] = await mixer.read(0,2);
  assert.deepEqual([...l],[0.375,-0.375]); assert.deepEqual([...r],[0.75,-0.75]);
  assert.deepEqual([...left],[0.25,-0.25]); await mixer.close();
});

test('rifiuta sorgenti disallineate e intervalli non validi', async () => {
  let closed = false;
  const mixer = new VFActiveBlockMixer({tracks:[{id:'x',gain:1,open:async()=>({length:9,sampleRate:10,read(){},close:async()=>{closed=true}})}],length:10,sampleRate:10});
  await assert.rejects(mixer.read(0,11));
  await assert.rejects(mixer.read(0,1), /aligned/); assert.equal(closed,true);
  await mixer.close();
});

test('chiusura durante una lettura rilascia la sorgente al termine', async () => {
  let release, closed = 0;
  const pending = new Promise(resolve => { release = resolve; });
  const mixer = new VFActiveBlockMixer({tracks:[{id:'x',gain:1,open:async()=>({length:100,sampleRate:10,
    read:async()=>{await pending; return [new Float32Array(2),new Float32Array(2)]},close:async()=>closed++})}], length:100,sampleRate:10});
  const reading = mixer.read(30,32);
  await new Promise(resolve=>setImmediate(resolve));
  await mixer.setGain('x',0); const closing = mixer.close(); assert.equal(closed,0);
  release(); await reading; await closing; assert.equal(closed,1);
  await assert.rejects(mixer.read(0,1));
});

test('limita la dimensione dei blocchi anche per i brani lunghi', async () => {
  const mixer = new VFActiveBlockMixer({tracks:[{id:'x',gain:0,open:async()=>{throw Error('Non aprire')}}],length:1000,sampleRate:10});
  await assert.rejects(mixer.read(0,21), /range/);
  assert.equal((await mixer.read(0,20))[0].length,20);
  await mixer.close();
});

test('53 sorgenti attive vengono lette una alla volta allo stesso intervallo', async () => {
  let inflight = 0, peak = 0;
  const intervals = [];
  const tracks = Array.from({length:53}, (_, i) => ({id:`t${i}`,gain:0.01,open:async()=>({length:1000,sampleRate:100,
    read:async(a,b)=>{
      inflight++; peak = Math.max(peak, inflight); intervals.push([a,b]);
      await new Promise(resolve=>setImmediate(resolve)); inflight--;
      return [new Float32Array(b-a).fill(1),new Float32Array(b-a).fill(1)];
    }
  })}));
  const mixer = new VFActiveBlockMixer({tracks,length:1000,sampleRate:100});
  const [left,right] = await mixer.read(400,410);
  assert.equal(peak,1); assert.equal(intervals.length,53);
  assert.ok(intervals.every(([a,b])=>a===400&&b===410));
  assert.ok(Math.abs(left[0]-0.53)<1e-6); assert.equal(left[0],right[0]);
  await mixer.close();
});
