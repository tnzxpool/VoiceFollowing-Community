/* Optional Rust PCM transport. The server must explicitly advertise readiness. */
const songIdPattern=/^[a-f0-9]{16}$/;
const trackIdPattern=/^[a-z0-9_]{2,40}$/;
const sessionPattern=/^[a-zA-Z0-9_-]{16,128}$/;
const tokenPattern=/^[a-f0-9]{64}$/;

export async function vfLivePcmCapabilities(songId,{signal,onProgress,pollMs=1000,maxWaitMs=300000}={}){
  if(!songIdPattern.test(songId))return null;
  const url=new URL('/api/live-pcm-capabilities',window.location.href);
  url.searchParams.set('songId',songId);
  const started=Date.now();let info;
  try{
    do{
      const response=await fetch(url,{cache:'no-store',signal});
      if(!response.ok)return null;
      info=await response.json();
      if(info?.pending!==true)break;
      if(info.reason!=='indexing')throw Error('Invalid PCM indexing state');
      const done=info.progress?.done,total=info.progress?.total;
      if(Number.isSafeInteger(done)&&Number.isSafeInteger(total)&&total>0&&done>=0&&done<=total)onProgress?.(done,total);
      if(Date.now()-started>=maxWaitMs)throw Error('Indicizzazione audio ancora in corso. Riprova tra poco.');
      await new Promise((resolve,reject)=>{
        const timer=setTimeout(()=>{signal?.removeEventListener('abort',abort);resolve()},pollMs);
        const abort=()=>{clearTimeout(timer);reject(signal.reason||new DOMException('Aborted','AbortError'))};
        signal?.addEventListener('abort',abort,{once:true});
        if(signal?.aborted)abort();
      });
    }while(true);
  }catch(error){
    if(signal?.aborted){
      const cancel=new AbortController();const timer=setTimeout(()=>cancel.abort(),2000);
      try{await fetch('/api/live-pcm/cancel-index',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({songId}),signal:cancel.signal})}catch{}finally{clearTimeout(timer)}
    }
    throw error;
  }
  if(info?.available!==true)return null;
  if(info.sampleRate!==44100||!Number.isSafeInteger(info.frames)||info.frames<1||
     !Array.isArray(info.tracks)||info.tracks.length<1||info.tracks.length>53||
     new Set(info.tracks).size!==info.tracks.length||!info.tracks.every(id=>trackIdPattern.test(id)))
    throw Error('Invalid PCM capabilities');
  return info;
}

export class VFLivePcmSession {
  static async create(songId,{signal,purpose}={}){
    if(!songIdPattern.test(songId))throw Error('Invalid song ID');
    const response=await fetch('/api/live-pcm/session',{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({songId,purpose}),signal,cache:'no-store'});
    if(!response.ok)throw Error('PCM session unavailable');
    const data=await response.json();
    if(!sessionPattern.test(data?.sessionId)||!tokenPattern.test(data?.token))throw Error('Invalid PCM session');
    return new VFLivePcmSession(data.sessionId,data.token,signal);
  }
  constructor(sessionId,token,signal){this.sessionId=sessionId;this.token=token;this.signal=signal;this.closed=false;this.sources=new Map()}
  async command(action,trackId,start,signal=this.signal){
    if(this.closed)throw Error('PCM session closed');
    const body={sessionId:this.sessionId};
    if(trackId!==undefined)body.trackId=trackId;
    if(start!==undefined)body.start=start;
    const response=await fetch(`/api/live-pcm/${action}`,{method:'POST',headers:{'Content-Type':'application/json','X-VF-Live-Token':this.token},
      body:JSON.stringify(body),cache:'no-store',signal});
    if(!response.ok){
      const detail=typeof response.json==='function'?await response.json().catch(()=>null):null;
      const memory=String(detail?.error||'').match(/^PCM_MEMORY (\d+) (\d+)$/);
      if(memory)throw Error((globalThis.vfT?.('Memoria disponibile ridotta')||'Low memory')+' · '+memory[1]+' / '+memory[2]+' MiB');
      throw Error('PCM '+action+' failed');
    }
    return response;
  }
  source(trackId,length){
    if(!trackIdPattern.test(trackId)||this.sources.has(trackId)||!Number.isSafeInteger(length)||length<1)throw Error('Invalid PCM track');
    const source=new VFLivePcmSource(this,trackId,length);this.sources.set(trackId,source);return source;
  }
  async close(){
    if(this.closed)return;
    try{await this.command('close',undefined,undefined,null)}finally{this.closed=true;this.sources.clear()}
  }
}

class VFLivePcmSource {
  constructor(session,trackId,length){this.session=session;this.trackId=trackId;this.length=length;this.sampleRate=44100;this.numberOfChannels=2;this.duration=length/44100;this.cursor=null;this.active=false}
  async read(start,end,{signal=this.session.signal}={}){
    if(!Number.isSafeInteger(start)||!Number.isSafeInteger(end)||start<0||end<=start||end>this.length||end-start>88200)throw Error('Invalid PCM frame range');
    if(this.reading)throw Error('Concurrent PCM read');
    const owner=this.session.signal, caller=signal;
    let combined;
    const abort=()=>combined.abort();
    if(owner&&caller&&owner!==caller){
      combined=new AbortController();
      owner.addEventListener('abort',abort,{once:true});
      caller.addEventListener('abort',abort,{once:true});
      if(owner.aborted||caller.aborted)abort();
      signal=combined.signal;
    }
    this.reading=true;
    try{
      for(let attempt=0;;attempt++){
        if(signal?.aborted)throw signal.reason||new DOMException('Aborted','AbortError');
        if(this.session.closed)throw Error('PCM session closed');
        if(!this.active){
          await this.session.command('activate',this.trackId,start,signal);
          this.active=true;
        }else if(this.cursor!==start){
          this.cursor=null;
          await this.session.command('seek',this.trackId,start,signal);
        }
        // GET consumes decoder frames even if its response never arrives.
        // Never reuse the cursor until all samples in this block are verified.
        this.cursor=null;
        try{
          const pair=await this.readBlock(start,end,signal);
          if(signal?.aborted)throw signal.reason||new DOMException('Aborted','AbortError');
          this.cursor=end;
          return pair;
        }catch(error){
          if(attempt||signal?.aborted||error.name==='AbortError'||!error.retryPCM)throw error;
          console.warn('VF PCM',this.trackId,start,end,error.message);
        }
      }
     }finally{
      if(combined){
        owner.removeEventListener('abort',abort);
        caller.removeEventListener('abort',abort);
      }
      this.reading=false;
    }
  }
  async readBlock(start,end,signal){
    const retry=message=>Object.assign(Error(message),{retryPCM:true});
    const url=new URL('/api/track-pcm',window.location.href);
    for(const [key,value] of Object.entries({sessionId:this.session.sessionId,trackId:this.trackId,frames:end-start}))url.searchParams.set(key,String(value));
    let response;
    try{
      response=await fetch(url,{headers:{'X-VF-Live-Token':this.session.token},cache:'no-store',signal});
    }catch(error){
      if(error.name==='AbortError'||signal?.aborted)throw error;
      throw retry('PCM read interrupted');
    }
    if(!response.ok){
      const error=Error('PCM read failed ('+response.status+')');
      error.retryPCM=[408,500,502,503,504].includes(response.status);
      throw error;
    }
    const h=response.headers,frames=Number(h.get('X-VF-PCM-Frames')),eof=h.get('X-VF-PCM-EOF');
    if(h.get('X-VF-PCM-Rate')!=='44100'||h.get('X-VF-PCM-Channels')!=='2')throw Error('Invalid PCM format');
    // A short read can advance the decoder. Re-seek once, never pad a single track.
    if((eof!=='0'&&(eof!=='1'||end!==this.length))||!Number.isSafeInteger(frames)||frames!==end-start)
      throw retry('Incomplete PCM response');
    if(h.get('X-VF-PCM-Start')!==String(start))throw retry('Incomplete PCM response: position');
    let bytes;
    try{bytes=await response.arrayBuffer()}catch(error){
      if(error.name==='AbortError'||signal?.aborted)throw error;
      throw retry('PCM body interrupted');
    }
    if(bytes.byteLength!==frames*8)throw retry('Incomplete PCM response');
    const view=new DataView(bytes),left=new Float32Array(frames),right=new Float32Array(frames);
    for(let i=0;i<frames;i++){left[i]=view.getFloat32(i*8,true);right[i]=view.getFloat32(i*8+4,true);
      if(!Number.isFinite(left[i])||!Number.isFinite(right[i]))throw Error('Invalid PCM sample')}
    return [left,right];
  }
  async close(){if(this.active){await this.session.command('deactivate',this.trackId,undefined,null);this.active=false;this.cursor=null}}
}
