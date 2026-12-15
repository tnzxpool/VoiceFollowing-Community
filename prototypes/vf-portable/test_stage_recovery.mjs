import {test} from 'node:test';
import assert from 'node:assert/strict';
import {VFLivePcmSession} from './vf-live-pcm-client.mjs';
import {VFActiveBlockMixer} from './vf-active-block-mixer.mjs';
global.window={location:{href:'http://localhost/'}};
for(const mode of ['lost','corrupt','truncated','abort','offline','denied','wrongStart','shortEOF','persistentEOF','badRate']){
  test('two stems at same frame: '+mode,async t=>{
    const ctrl=new AbortController(),s=new VFLivePcmSession('test','token',ctrl.signal);
    const positions={},seeks=[],reads=[];
    const tracks=['bass','piano'].map(id=>({id,gain:.5,open:async()=>s.source(id,1000)}));
    const mixer=new VFActiveBlockMixer({tracks,length:1000,sampleRate:44100});
    t.mock.method(global,'fetch',async(url,options)=>{
      if(typeof url==='string'){
        const {trackId,start}=JSON.parse(options.body);
        if(url.endsWith('/seek'))seeks.push([trackId,start]);
        positions[trackId]=start;return new Response();
      }
      const id=url.searchParams.get('trackId'),start=positions[id],n=Number(url.searchParams.get('frames'));
      positions[id]+=n;
      const fail=id==='piano'&&(!reads.includes(id)||['offline','persistentEOF'].includes(mode));
      reads.push(id);
      if(fail&&mode==='abort')ctrl.abort();
      if(fail&&['lost','abort','offline'].includes(mode))throw new TypeError('lost');
      if(fail&&mode==='denied')return new Response(null,{status:403});
      const a=new Float32Array(2*n);
      for(let i=0;i<n;i++)a[2*i]=a[2*i+1]=(start+i)/1024;
      if(fail&&mode==='corrupt')a[0]=NaN;
      return new Response(fail&&mode==='truncated'?a.slice(2):a,{headers:{
        'X-VF-PCM-Start':String(fail&&mode==='wrongStart'?start+1:start),'X-VF-PCM-Frames':String(n),
        'X-VF-PCM-EOF':fail&&['shortEOF','persistentEOF'].includes(mode)?'1':'0','X-VF-PCM-Rate':fail&&mode==='badRate'?'48000':'44100','X-VF-PCM-Channels':'2'}});
    });
    try{
      if(['lost','truncated','wrongStart','shortEOF'].includes(mode)){
        for(const start of [100,200]){
          const pair=await mixer.read(start,start+100);
          for(const channel of pair)for(let i=0;i<100;i++)assert.equal(channel[i],(start+i)/1024);
        }
        assert.deepEqual(seeks,[['piano',100]]);
        assert.deepEqual(reads,['bass','piano','piano','bass','piano']);
      }else{
        await assert.rejects(mixer.read(100,200));
        assert.equal(seeks.length,['offline','persistentEOF'].includes(mode)?1:0);
        assert.equal(reads.length,['offline','persistentEOF'].includes(mode)?3:2);
      }
    }finally{await mixer.close();await s.close()}
  })
}
