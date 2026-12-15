/* Local MP3 decode for the experimental portable mixer. */
export class VFMp3Source {
  static async open(url,{context,signal}={}){
    const target=new URL(url,window.location.href);
    if(target.origin!==window.location.origin||!context)throw Error('Invalid local audio source');
    const response=await fetch(target,{cache:'no-store',signal});
    if(!response.ok)throw Error('MP3 download failed');
    const encoded=await response.arrayBuffer();
    if(signal?.aborted)throw new DOMException('Aborted','AbortError');
    const audio=await context.decodeAudioData(encoded);
    if(signal?.aborted)throw new DOMException('Aborted','AbortError');
    if(!audio.length||audio.numberOfChannels<1||audio.numberOfChannels>2)throw Error('Unsupported MP3 channels');
    return new VFMp3Source(audio);
  }
  constructor(audio){this.buffer=audio;this.sampleRate=audio.sampleRate;this.numberOfChannels=audio.numberOfChannels;this.length=audio.length;this.duration=audio.duration}
  async read(start,end){
    if(!Number.isSafeInteger(start)||!Number.isSafeInteger(end)||start<0||end<=start||end>this.length)throw Error('Invalid audio frame range');
    const left=this.buffer.getChannelData(0).slice(start,end);
    const right=this.buffer.getChannelData(this.numberOfChannels===2?1:0).slice(start,end);
    return [left,right];
  }
}
