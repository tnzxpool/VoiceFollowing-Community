import test from 'node:test';
import assert from 'node:assert/strict';
import {VFLiveStretch} from './vf-live-stretch.mjs';

function mockAudio(t){
  const previous=globalThis.AudioWorkletNode;
  t.after(()=>{
    if(previous===undefined)delete globalThis.AudioWorkletNode;
    else globalThis.AudioWorkletNode=previous;
  });
  // Acknowledge worklet messages while exercising the real reset and refill.
  globalThis.AudioWorkletNode=class {
    constructor(){
      this.port={addEventListener(){},postMessage([id]){this.onmessage({data:[id]})}};
      queueMicrotask(()=>this.port.onmessage({data:['ready',{addBuffers:1,stop:0}]}));
    }
    connect(){}
    disconnect(){}
  };
  const node=()=>({connect(){},disconnect(){},gain:{}});
  return {sampleRate:1000,destination:{},createChannelSplitter:node,createChannelMerger:node,createGain:node};
}

test('LIVE primes both stems directly at the requested source frame',async t=>{
  const reads=[],context=mockAudio(t);
  const stems=['bass','drums'].map(id=>({id,source:{
    length:100000,sampleRate:1000,numberOfChannels:2,
    async read(start,end){
      reads.push([id,start,end]);
      return [new Float32Array(end-start),new Float32Array(end-start)];
    }
  }}));
  const engine=await VFLiveStretch.create({context,stems,initialPosition:78.1259,blockSeconds:1,aheadSeconds:2});
  t.after(()=>engine.close());
  assert.equal(engine.currentPosition(),78.125);
  assert.deepEqual(reads,[['bass',78125,79125],['drums',78125,79125],
    ['bass',79125,80125],['drums',79125,80125]]);
  await engine.setPlayback(.85,2);
  assert.equal(engine.currentPosition(),78.125);
  await engine.seek(1);
  assert.equal(engine.currentPosition(),1);
});

test('LIVE initial time defaults to zero and remains inside the playable range',async t=>{
  const context=mockAudio(t);
  const buffer={length:10000,sampleRate:1000,numberOfChannels:1,getChannelData:()=>new Float32Array(10000)};
  for(const [initialPosition,expected] of [[undefined,0],[-1,0],[NaN,0],[Infinity,0],[25,9.95]]){
    const engine=await VFLiveStretch.create({context,stems:[{id:'piano',buffer}],initialPosition});
    try{assert.equal(engine.currentPosition(),expected)}finally{await engine.close()}
  }
});
