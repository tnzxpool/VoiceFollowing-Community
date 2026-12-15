// Accumulate 100 ms of 16 kHz PCM. Carry fractional sample boundaries
// across render calls (including 44.1 kHz). Never monitor the input.
class VoiceInput extends AudioWorkletProcessor {
  constructor(){
    super();
    this.ratio=sampleRate/16000;
    this.room=this.ratio;this.sum=0;this.index=0;
    this.buffer=new Int16Array(1600);
  }
  process(inputs){
    const channel=inputs[0]?.[0];
    if(!channel)return true;
    for(let i=0;i<channel.length;i++){
      let weight=1;
      while(weight>1e-8){
        const part=Math.min(weight,this.room);
        this.sum+=part*channel[i];this.room-=part;weight-=part;
        if(this.room<1e-8){
          this.buffer[this.index++]=Math.max(-32768,Math.min(32767,Math.round(this.sum/this.ratio*32768)));
          this.sum=0;this.room=this.ratio;
          if(this.index===this.buffer.length){
            this.port.postMessage(this.buffer.buffer,[this.buffer.buffer]);
            this.buffer=new Int16Array(1600);this.index=0;
          }
        }
      }
    }
    return true;
  }
}
registerProcessor('vf-voice-input',VoiceInput);
