/* Experimental streaming multistem player. Not connected to the released app. */
import makeStretch from './SignalsmithStretch-patched.mjs';

const clamp=(value,min,max)=>Math.min(max,Math.max(min,value));

export class VFLiveStretch {
  static async create({context, stems, destination=context?.destination, blockSeconds=2,
                       aheadSeconds=8, retainedSeconds=3, leadSeconds=.2, initialPosition=0}) {
    if(!context||!destination||!Array.isArray(stems)||!stems.length||stems.length>12)throw Error('Invalid audio configuration');
    const first=stems[0]?.buffer||stems[0]?.source;
    if(!first||!first.length||first.sampleRate!==context.sampleRate)throw Error('Audio sample rate must match the output');
    const seen=new Set();
    for(const stem of stems){
      const source=stem.buffer||stem.source;
      if(!stem.id||seen.has(stem.id)||!source||(!stem.buffer&&typeof source.read!=='function')||source.length!==first.length||source.sampleRate!==first.sampleRate||source.numberOfChannels<1||source.numberOfChannels>2)
        throw Error('All stems must be aligned mono or stereo buffers with unique IDs');
      seen.add(stem.id);
    }
    if(blockSeconds<=0||aheadSeconds<blockSeconds||retainedSeconds<1||leadSeconds<.1)throw Error('Invalid streaming window');
    const player=new VFLiveStretch(context,stems,destination,{blockSeconds,aheadSeconds,retainedSeconds,leadSeconds});
    // Prime the requested source time once, with the same end margin as LIVE seek.
    const start=Number.isFinite(initialPosition)?initialPosition:0;
    await player.reset(clamp(start,0,Math.max(0,player.duration-.05)));
    return player;
  }
  constructor(context,stems,destination,options){
    this.context=context;this.stems=stems;this.destination=destination;this.options=options;
    this.sampleRate=context.sampleRate;this.totalFrames=(stems[0].buffer||stems[0].source).length;this.duration=this.totalFrames/this.sampleRate;this.channels=stems.length*2;
    this.rate=1;this.semitones=0;this.position=0;this.anchorPosition=0;this.anchorTime=0;
    this.playing=false;this.destroyed=false;this.generation=0;this.audioNode=null;
    this.error=null;this.onEnded=null;this.ending=false;
    this.gains=new Map();this.levels=new Map(stems.map(stem=>[stem.id,clamp(Number(stem.level??1),0,1)]));
    this.refillPromise=null;this.timer=null;this.onError=null;
  }
  async reset(seconds){
    const generation=++this.generation;
    if(this.timer)clearInterval(this.timer);
    if(this.refillPromise)await this.refillPromise;
    if(this.audioNode){try{await this.audioNode.stop()}catch{}this.audioNode.disconnect()}
    this.gains.forEach(g=>g.disconnect());this.gains.clear();
    if(this.splitter)this.splitter.disconnect();
    if(this.mergers)this.mergers.forEach(m=>m.disconnect());
    this.originFrame=Math.floor(clamp(seconds,0,this.duration)*this.sampleRate);
    this.origin=this.originFrame/this.sampleRate;this.nextFrame=this.originFrame;
    this.position=this.origin;this.anchorPosition=this.origin;this.playing=false;
    this.error=null;this.ending=false;
    const node=await makeStretch(this.context,{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[this.channels]});
    if(generation!==this.generation||this.destroyed){node.disconnect();return}
    this.audioNode=node;
    const fail=error=>{
      if(this.destroyed||generation!==this.generation||this.error)return;
      this.error=error;this.playing=false;if(this.timer)clearInterval(this.timer);try{node.disconnect()}catch{}if(this.onError)this.onError(error)};
    node.port.addEventListener('message',event=>{if(event.data?.[0]==='vf-error')fail(new Error(event.data[1]))});
    node.onprocessorerror=()=>fail(new Error('Audio worklet processor failed'));
    this.splitter=this.context.createChannelSplitter(this.channels);this.mergers=[];node.connect(this.splitter);
    this.stems.forEach((stem,index)=>{
      const merge=this.context.createChannelMerger(2),gain=this.context.createGain();
      gain.gain.value=this.levels.get(stem.id);this.gains.set(stem.id,gain);this.mergers.push(merge);
      this.splitter.connect(merge,index*2,0);this.splitter.connect(merge,index*2+1,1);
      merge.connect(gain);gain.connect(this.destination);
    });
    await node.setUpdateInterval(.05);
    await this.refill();
    if(generation!==this.generation||this.destroyed)return;
    this.timer=setInterval(()=>{
      if(this.playing&&!this.ending&&this.currentPosition()>=this.duration){
        this.ending=true;this.pause().then(()=>{if(this.onEnded)this.onEnded()}).catch(fail);
      }else this.refill().catch(fail);
    },250);
  }
  async refill(){
    if(this.refillPromise)return this.refillPromise;
    const generation=this.generation,node=this.audioNode;
    this.refillPromise=(async()=>{
      if(!node||this.destroyed)return;
      const now=this.currentPosition(),wanted=Math.min(this.totalFrames,Math.ceil((now+this.options.aheadSeconds)*this.sampleRate));
      while(this.nextFrame<wanted&&generation===this.generation){
        const end=Math.min(this.nextFrame+Math.round(this.options.blockSeconds*this.sampleRate),this.totalFrames);
        const pairs=await Promise.all(this.stems.map(async stem=>{
          if(stem.buffer){const b=stem.buffer;return [b.getChannelData(0).slice(this.nextFrame,end),b.getChannelData(b.numberOfChannels>1?1:0).slice(this.nextFrame,end)]}
          return stem.source.read(this.nextFrame,end);
        }));
        if(generation!==this.generation||this.destroyed)return;
        const chunks=pairs.flat();
        if(chunks.length!==this.channels||chunks.some(chunk=>!(chunk instanceof Float32Array)||chunk.length!==end-this.nextFrame))throw Error('Incomplete audio frame data');
        await node.addBuffers(chunks,chunks.map(c=>c.buffer));
        if(generation!==this.generation||this.destroyed)return;
        this.nextFrame=end;
      }
      const dropUntil=now-this.origin-this.options.retainedSeconds;
      if(dropUntil>0&&generation===this.generation)await node.dropBuffers(dropUntil);
    })();
    try{await this.refillPromise}finally{this.refillPromise=null}
  }
  currentPosition(){
    if(!this.playing)return this.position;
    return this.positionAt(this.context.currentTime);
  }
  positionAt(time){const clock=this.previousClock&&time<this.anchorTime?this.previousClock:this;return clamp(clock.anchorPosition+Math.max(0,time-clock.anchorTime)*clock.rate,0,this.duration)}
  get bufferingAheadSeconds(){return Math.max(0,this.nextFrame/this.sampleRate-this.currentPosition())}
  get latencySeconds(){return this.options.leadSeconds}
  async play(when){
    if(this.destroyed)throw Error('Player closed');
    if(this.error)throw this.error;
    if(this.playing)return;
    if(this.position>=this.duration)await this.reset(0);
    await this.refill();await this.context.resume();
    const output=Math.max(this.context.currentTime+this.options.leadSeconds,Number(when)||0);
    await this.audioNode.schedule({active:true,input:this.position-this.origin,output,rate:this.rate,semitones:this.semitones});
    this.anchorPosition=this.position;this.anchorTime=output;this.previousClock=null;this.playing=true;
  }
  async pause(){
    if(!this.playing)return;
    const output=this.context.currentTime+this.options.leadSeconds;
    const position=this.positionAt(output);
    await this.audioNode.schedule({active:false,input:position-this.origin,output});
    this.position=position;this.playing=false;
  }
  async seek(seconds){
    if(this.destroyed)throw Error('Player closed');
    const wasPlaying=this.playing;
    await this.reset(clamp(Number(seconds)||0,0,this.duration));
    if(wasPlaying)await this.play();
  }
  async setPlayback(rate,semitones){
    rate=Number(rate);semitones=Number(semitones);
    if(!Number.isFinite(rate)||rate<.5||rate>2||!Number.isFinite(semitones)||semitones < -12||semitones>12)throw Error('Invalid speed or key');
    if(this.playing){
      const output=this.context.currentTime+this.options.leadSeconds;
      const position=this.positionAt(output);
      await this.audioNode.schedule({active:true,input:position-this.origin,output,rate,semitones});
      this.previousClock=this.previousClock&&this.context.currentTime<this.anchorTime?this.previousClock:{anchorPosition:this.anchorPosition,anchorTime:this.anchorTime,rate:this.rate};
      this.anchorPosition=position;this.anchorTime=output;
    }
    this.rate=rate;this.semitones=semitones;
  }
  setGain(id,value){
    value=Number(value);if(!this.gains.has(id)||!Number.isFinite(value))throw Error('Invalid channel level');
    value=clamp(value,0,1);this.levels.set(id,value);this.gains.get(id).gain.setTargetAtTime(value,this.context.currentTime,.01);
  }
  async close(){
    this.destroyed=true;++this.generation;if(this.timer)clearInterval(this.timer);
    if(this.audioNode){try{await this.audioNode.stop()}catch{}this.audioNode.disconnect()}
    this.gains.forEach(g=>g.disconnect());if(this.splitter)this.splitter.disconnect();
    if(this.mergers)this.mergers.forEach(m=>m.disconnect());
    this.gains.clear();this.stems=[];
  }
}
