const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm');
const src=fs.readFileSync(__dirname+'/app.js','utf8');
const worklet=fs.readFileSync(__dirname+'/vf-mic-worklet.js','utf8');

test('Mic maps words back to the displayed lines, ignoring chords and directions',()=>{
  let selected=-1;
  const seek={value:0};
  const ctx={highlightLyricLine:i=>selected=i,$:()=>seek,trackingLines:['[G]Cammina','| [D] |','{chorus}','Vai [Am]via'],liveSong:{duration:20},lrcLines:[{time:0},{time:1},{time:2},{time:7}]};
  vm.createContext(ctx);
  vm.runInContext(src.slice(src.indexOf('let voicePlan='),src.indexOf('async function releaseVoiceInput(')),ctx);
  const plan=vm.runInContext('voicePlan=vocalRows(trackingLines)',ctx);
  assert.equal(plan.text,'Cammina\nVai via');
  ctx.followVoice({lineIndex:1});assert.equal(selected,3);assert.equal(seek.value,350);
  ctx.followVoice({lineIndex:2});assert.equal(selected,3);
  ctx.followVoice({lineIndex:-1});assert.equal(selected,3);
});

for(const rate of [16000,44100,48000,96000]){
  test('Mono capture is exactly 16000 frames per second at '+rate+' Hz',()=>{
    let Processor;
    vm.runInNewContext(worklet,{AudioWorkletProcessor:class{},sampleRate:rate,
      registerProcessor:(name,cls)=>{assert.equal(name,'vf-voice-input');Processor=cls}});
    const instance=new Processor(),blocks=[];
    instance.port={postMessage:b=>blocks.push(new Int16Array(b))};
    const input=new Float32Array(rate*3).fill(.25);
    for(let i=0;i<input.length;i+=128){
      const out=new Float32Array(128);
      assert(instance.process([[input.subarray(i,i+128)]],[[out]]));
      assert(out.every(x=>x===0));
    }
    assert.equal(blocks.length,30);
    assert(blocks.every(block=>block.length===1600&&block.every(x=>x===8192)));
  });
}

test('Switching off voice capture while permission is pending stops a late stream',async()=>{
  let resolvePermission,stops=0,sends=0;
  const ctx={navigator:{mediaDevices:{getUserMedia:()=>new Promise(r=>resolvePermission=r)}},
    AbortController,clearInterval,api:()=>{sends++}};
  vm.createContext(ctx);
  vm.runInContext(src.slice(src.indexOf('let voicePlan='),src.indexOf('async function stopVoice(')),ctx);
  vm.runInContext('voicePlan={indices:[0]}',ctx);
  const task=ctx.startVoiceInput({audioWorklet:{addModule:async()=>{}}},()=>true);
  await new Promise(resolve=>setImmediate(resolve));
  await vm.runInContext('releaseVoiceInput(voiceInput)',ctx);
  resolvePermission({getTracks:()=>[{stop(){stops++}}]});
  assert.equal(await task,false);assert.equal(stops,1);assert.equal(sends,0);
});
