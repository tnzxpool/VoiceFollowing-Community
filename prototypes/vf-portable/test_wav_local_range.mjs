import test from 'node:test';
import assert from 'node:assert/strict';
import {VFWavRangeSource} from './vf-wav-range.mjs';

function pcm(t,options={}){
  const before=globalThis.fetch;
  t.after(()=>{globalThis.fetch=before});
  const buf=new ArrayBuffer(30000*4), view=new DataView(buf);
  for(let i=0;i<30000;i++){
    view.setInt16(4*i,i,true);
    view.setInt16(4*i+2,-i,true);
  }
  const session=new AbortController(),requests=[];
  globalThis.fetch=async(url,{headers})=>{
    const request=headers.Range;
    requests.push(request);
    if(requests.length<=options.drop)throw new TypeError('network');
    const [,f,l]=request.match(/^bytes=(\d+)-(\d+)$/).map(Number);
    return new Response(buf.slice(f,l+1),{status:options.status||206,headers:{'Content-Range':options.range||'bytes '+f+'-'+l+'/'+buf.byteLength}});
  };
  const src=new VFWavRangeSource('http://127.0.0.1/test',{sampleRate:1000,channels:2,blockAlign:4,encoding:1,bits:16},{size:buf.byteLength,offset:0},session.signal);
  src.prefetch=4000;
  return {src,requests,session};
}
test('sixteen seconds are read in four small regions with exact stereo frame boundaries', async t=>{
  const {src,requests}=pcm(t);
  for(let i=0;i<16;i++){
    const [left,right]=await src.read(i*1000,i*1000+1000);
    assert.equal(left[0],i*1000/32768);
    assert.equal(right[999],-(i*1000+999)/32768);
    left[1]=0;
  }
  assert.equal(requests.length,4);
  const [last]=await src.read(29980,30000);
  assert.equal(last[19],29999/32768);
  const [earlier]=await src.read(23,36);
  assert.equal(earlier[3],26/32768);
});
test('a local socket failure repeats exactly the failed region',async t=>{
  const {src,requests}=pcm(t,{drop:1});
  const [left]=await src.read(34,1034);
  assert.equal(left[999],1033/32768);
  assert.equal(requests.length,2);
  assert.equal(requests[0],requests[1]);
});
test('an aborted wait stops without another request',async t=>{
  const {src,requests,session}=pcm(t,{drop:1});
  const read=src.read(110,1110);
  setTimeout(()=>session.abort(),5);
  await assert.rejects(read,{name:'AbortError'});
  assert.equal(requests.length,1);
});
test('HTTP errors and a shifted response never retry or produce samples',async t=>{
  for(const options of [{status:404},{range:'bytes 10-19/120000'}]){
    const {src,requests}=pcm(t,options);
    await assert.rejects(src.read(0,1000),/Audio range/);
    assert.equal(requests.length,1);
  }
});
test('permanent transport failure stops after three retries',async t=>{
  const {src,requests}=pcm(t,{drop:99});
  await assert.rejects(src.read(0,300),TypeError);
  assert.equal(requests.length,4);
});
test('abort also blocks cached frames',async t=>{
  const {src,session,requests}=pcm(t);
  await src.read(210,1210);
  session.abort();
  await assert.rejects(src.read(1210,2210),{name:'AbortError'});
  assert.equal(requests.length,1);
});
