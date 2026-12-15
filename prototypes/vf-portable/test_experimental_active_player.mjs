import {test} from 'node:test';
import assert from 'node:assert/strict';
import {VFExperimentalActivePlayer} from './vf-experimental-active-player.mjs';

test('collega il mixer stereo allo stretch e riattiva al frame corrente', async () => {
  const calls = [], peaks = [];
  const tracks = Array.from({length:53},(_,i)=>({id:`t${i}`,gain:0,open:async()=>{
    calls.push(['open',i]);
    return {length:1000,sampleRate:100,read:async(a,b)=>{
      calls.push(['read',i,a,b]); return [new Float32Array(b-a).fill(0.8),new Float32Array(b-a).fill(0.8)];
    },close:async()=>calls.push(['close',i])};
  }}));
  const commands=[]; let mixSource;
  const player=await VFExperimentalActivePlayer.create({context:{sampleRate:100},tracks,sampleRate:100,length:1000,
    onPeak: peak=>peaks.push(peak),createEngine:async({stems})=>{
      assert.equal(stems.length,1); assert.equal(stems[0].source.numberOfChannels,2);
      const source=stems[0].source; mixSource=source;
      return {bufferingAheadSeconds:1.2,currentPosition:()=>3.5,seek:async position=>{commands.push(['seek',position]);await source.read(350,360)},
        setPlayback:async(speed,key)=>commands.push(['playback',speed,key]),close:async()=>commands.push(['close'])};
    }});
  await player.setGain('t42',1);
  assert.deepEqual(calls.slice(0,2),[['open',42],['read',42,350,360]]);
  const gainResult=await player.setGain('t42',0.5);
  assert.deepEqual(gainResult,{status:'next_blocks',bufferedSourceSeconds:1.2});
  assert.deepEqual(commands,[['seek',3.5]]); // No reset for continuous volume adjustment.
  assert.ok(Math.abs((await mixSource.read(360,370))[0][0]-0.4)<1e-6);
  await player.setPlayback(1.2,2);
  await player.setGain('t1',1);
  assert.ok(peaks.at(-1).clipping); // 0.4 + 0.8: warning, not a limiter.
  await player.setGain('t42',0);
  assert.ok(calls.some(item=>item[0]==='close'&&item[1]===42));
  assert.deepEqual(commands.slice(0,2),[['seek',3.5],['playback',1.2,2]]);
  await player.close(); await assert.rejects(player.setGain('t1',0));
});

test('chiusura annulla una lettura in corso e rilascia la sorgente', async () => {
  let reading, sourceClosed=false;
  const player=await VFExperimentalActivePlayer.create({context:{sampleRate:10},sampleRate:10,length:100,
    tracks:[{id:'one',gain:0,open:async({signal})=>({length:100,sampleRate:10,
      read:async()=>new Promise((resolve,reject)=>{
        reading=true; signal.addEventListener('abort',()=>reject(new DOMException('Aborted','AbortError')),{once:true});
      }),close:async()=>{sourceClosed=true}})}],
    createEngine:async({stems})=>({currentPosition:()=>0,seek:async()=>stems[0].source.read(0,1),close:async()=>{}})});
  const changing=player.setGain('one',0.5); changing.catch(()=>{});
  while(!reading) await new Promise(resolve=>setImmediate(resolve));
  await player.close(); await assert.rejects(changing, {name:'AbortError'}); assert.equal(sourceClosed,true);
});

test('OFF e ON durante LIVE cambiano il blocco seguente senza riavviare il trasporto', async () => {
  const reads=[], closes=[];
  let mix;
  const track={id:'bass',gain:1,open:async()=>({length:1000,sampleRate:100,
    read:async(start,end)=>{
      reads.push(start);
      return [new Float32Array(end-start).fill(.5),new Float32Array(end-start).fill(.5)];
    },close:async()=>closes.push('bass')})};
  const player=await VFExperimentalActivePlayer.create({context:{sampleRate:100},tracks:[track],sampleRate:100,length:1000,
    createEngine:async({stems})=>{
      mix=stems[0].source;
      return {playing:true,bufferingAheadSeconds:2,seek:async()=>assert.fail('Il mute ha riavviato il lettore'),
        close:async()=>{}};
    }});
  assert.equal((await mix.read(100,110))[0][0],.5);
  assert.equal((await player.setGain('bass',0)).status,'next_blocks');
  assert.equal((await mix.read(110,120))[0][0],0);
  assert.deepEqual(closes,['bass']);
  assert.equal((await player.setGain('bass',1)).status,'next_blocks');
  assert.equal((await mix.read(120,130))[0][0],.5);
  assert.deepEqual(reads,[100,120]);
  await player.close();
});
