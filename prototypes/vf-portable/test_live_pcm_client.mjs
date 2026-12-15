import {test} from 'node:test';
import assert from 'node:assert/strict';
import {vfLivePcmCapabilities,VFLivePcmSession} from './vf-live-pcm-client.mjs';

test('only advertised Rust transport activates and off tracks never open',async()=>{
  const beforeFetch=globalThis.fetch,beforeWindow=globalThis.window;
  globalThis.window={location:{href:'http://127.0.0.1:8797/',origin:'http://127.0.0.1:8797'}};
  const calls=[];
  globalThis.fetch=async (url,options={})=>{
    const path=String(url),action=new URL(path,'http://127.0.0.1:8797/').pathname;calls.push([action,options.method||'GET',options.body,options.signal]);
    if(action==='/api/live-pcm-capabilities')return {ok:true,json:async()=>({available:true,sampleRate:44100,frames:441000,tracks:['bass','voice']})};
    if(action==='/api/live-pcm/session')return {ok:true,json:async()=>({sessionId:'session_1234567890',token:'a'.repeat(64)})};
    if(action==='/api/track-pcm'){
      const requested=Number(new URL(path).searchParams.get('frames'));
      const start=[0,100,100][calls.filter(c=>c[0]==='/api/track-pcm').length-1];
      return {ok:true,headers:new Headers({'X-VF-PCM-Start':String(start),'X-VF-PCM-Frames':String(requested),
        'X-VF-PCM-Rate':'44100','X-VF-PCM-Channels':'2','X-VF-PCM-EOF':'0'}),arrayBuffer:async()=>new ArrayBuffer(requested*8)};
    }
    return {ok:true,json:async()=>({})};
  };
  try{
    const id='a'.repeat(16),info=await vfLivePcmCapabilities(id);assert.equal(info.frames,441000);
    const abort=new AbortController();const session=await VFLivePcmSession.create(id,{signal:abort.signal}),bass=session.source('bass',info.frames);
    session.source('voice',info.frames); // remains OFF
    await bass.read(0,100);await bass.read(100,200);await bass.read(100,150);
    assert.equal(calls.filter(c=>c[0]==='/api/live-pcm/activate').length,1);
    assert.equal(calls.filter(c=>c[0]==='/api/live-pcm/seek').length,1);
    assert.equal(calls.filter(c=>c[0]==='/api/live-pcm/activate'&&c[2]?.includes('voice')).length,0);
    abort.abort();await bass.close();await session.close();
    assert.equal(calls.filter(c=>c[0]==='/api/live-pcm/deactivate').length,1);
    assert.equal(calls.filter(c=>c[0]==='/api/live-pcm/close').length,1);
    assert.equal(calls.find(c=>c[0]==='/api/live-pcm/close')[3],null);
  }finally{globalThis.fetch=beforeFetch;globalThis.window=beforeWindow}
});

test('unavailable transport leaves LIVE on guarded legacy path',async()=>{
  const beforeFetch=globalThis.fetch,beforeWindow=globalThis.window;
  globalThis.window={location:{href:'http://127.0.0.1:8797/'}};
  globalThis.fetch=async()=>({ok:true,json:async()=>({available:false})});
  try{assert.equal(await vfLivePcmCapabilities('a'.repeat(16)),null)}finally{globalThis.fetch=beforeFetch;globalThis.window=beforeWindow}
});

test('a complete final PCM block may carry EOF',async()=>{
  const beforeFetch=globalThis.fetch,beforeWindow=globalThis.window;
  globalThis.window={location:{href:'http://127.0.0.1:8797/'}};
  globalThis.fetch=async (url,options={})=>{
    if(url==='/api/live-pcm/session'){
      assert.equal(JSON.parse(options.body).purpose,'beat-analysis');
      return {ok:true,json:async()=>({sessionId:'session_1234567890',token:'a'.repeat(64)})};
    }
    if(String(url).includes('/api/track-pcm')){
      const frames=Number(new URL(url).searchParams.get('frames'));
      return {ok:true,headers:new Headers({'X-VF-PCM-Start':'0','X-VF-PCM-Frames':String(frames),
        'X-VF-PCM-Rate':'44100','X-VF-PCM-Channels':'2','X-VF-PCM-EOF':'1'}),
        arrayBuffer:async()=>new ArrayBuffer(frames*8)};
    }
    return {ok:true};
  };
  try{
    const session=await VFLivePcmSession.create('a'.repeat(16),{purpose:'beat-analysis'});
    const drums=session.source('drums',100);
    await assert.rejects(drums.read(0,99),/Incomplete PCM/);
    assert.equal((await drums.read(0,100))[0].length,100);
    await session.close();
  }finally{globalThis.fetch=beforeFetch;globalThis.window=beforeWindow;}
});

test('indexing reports progress and waits for verified readiness',async()=>{
  const beforeFetch=globalThis.fetch,beforeWindow=globalThis.window;
  globalThis.window={location:{href:'http://127.0.0.1:8797/'}};
  let requests=0;const progress=[];
  globalThis.fetch=async()=>({ok:true,json:async()=>++requests===1
    ?{available:false,pending:true,reason:'indexing',progress:{done:1,total:2}}
    :{available:true,sampleRate:44100,frames:44100,tracks:['bass']}});
  try{
    const info=await vfLivePcmCapabilities('a'.repeat(16),{pollMs:1,onProgress:(done,total)=>progress.push([done,total])});
    assert.equal(info.frames,44100);assert.deepEqual(progress,[[1,2]]);assert.equal(requests,2);
  }finally{globalThis.fetch=beforeFetch;globalThis.window=beforeWindow}
});

test('leaving LIVE cancels an active index without entering legacy playback',async()=>{
  const beforeFetch=globalThis.fetch,beforeWindow=globalThis.window;
  globalThis.window={location:{href:'http://127.0.0.1:8797/'}};
  const calls=[];const abort=new AbortController();
  globalThis.fetch=async (url,options={})=>{
    calls.push([String(url),options.method||'GET']);
    return String(url).includes('cancel-index')?{ok:true,json:async()=>({cancelled:true})}:
      {ok:true,json:async()=>({available:false,pending:true,reason:'indexing',progress:{done:0,total:2}})};
  };
  try{
    const pending=vfLivePcmCapabilities('a'.repeat(16),{signal:abort.signal,pollMs:1000,
      onProgress:()=>abort.abort()});
    await assert.rejects(pending);
    assert.equal(calls.filter(([url,method])=>url.includes('cancel-index')&&method==='POST').length,1);
  }finally{globalThis.fetch=beforeFetch;globalThis.window=beforeWindow}
});

test('short PCM header seeks the affected stem to the same sample once',async t=>{
  const before=globalThis.window;
  globalThis.window={location:{href:'http://127.0.0.1:8797/'}};
  t.after(()=>{globalThis.window=before});
  const session=new VFLivePcmSession('session_1234567890','a'.repeat(64));
  const actions=[];
  session.command=async(action,id,start)=>{actions.push([action,id,start])};
  let reads=0,mode='recover';
  t.mock.method(globalThis,'fetch',async()=>{
    reads++;
    const short=mode==='short'||reads===1;
    return {ok:true,headers:new Headers({'X-VF-PCM-Start':'88','X-VF-PCM-Frames':short?'3':'4',
      'X-VF-PCM-Rate':mode==='wrong'?'48000':'44100','X-VF-PCM-Channels':'2','X-VF-PCM-EOF':'0'}),
      arrayBuffer:async()=>new Float32Array([1,0,0,1,1,0,0,1]).buffer};
  });
  const bass=session.source('bass',44100);
  const drums=session.source('drums',44100);
  const [left]=await bass.read(88,92);
  assert.deepEqual([...left],[1,0,1,0]);
  assert.deepEqual(actions,[['activate','bass',88],['seek','bass',88]]);
  assert.equal(drums.active,false);
  mode='short';
  await assert.rejects(bass.read(88,92),/Incomplete PCM/);
  assert.equal(reads,4);
  assert.equal(bass.cursor,null);
  mode='wrong';
  await assert.rejects(bass.read(88,92),/Invalid PCM format/);
  assert.equal(reads,5);
  await session.close();
});
