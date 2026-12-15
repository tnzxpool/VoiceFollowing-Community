/* PCM integer/float WAV reader over byte ranges. Same-origin only. */
const four=(view,offset)=>String.fromCharCode(...new Uint8Array(view.buffer,view.byteOffset+offset,4));

export class VFWavRangeSource {
  static async open(url,{signal}={}){
    const target=new URL(url,window.location.href);
    if(target.origin!==window.location.origin)throw Error('Audio source must be local');
    const response=await fetch(target,{headers:{Range:'bytes=0-65535'},cache:'no-store',signal});
    if(response.status!==206)throw Error('Audio server does not support byte ranges');
    const range=response.headers.get('Content-Range')||'';
    const match=/^bytes\s+0-(\d+)\/(\d+)$/i.exec(range);
    if(!match)throw Error('Invalid audio range');
    const bytes=await response.arrayBuffer(),view=new DataView(bytes);
    if(view.byteLength<44||four(view,0)!=='RIFF'||four(view,8)!=='WAVE')throw Error('Unsupported WAV file');
    let offset=12,format=null,data=null;
    while(offset+8<=view.byteLength){
      const type=four(view,offset),size=view.getUint32(offset+4,true),body=offset+8;
      if(type==='fmt '&&size>=16&&body+16<=view.byteLength){
        format={encoding:view.getUint16(body,true),channels:view.getUint16(body+2,true),sampleRate:view.getUint32(body+4,true),
          blockAlign:view.getUint16(body+12,true),bits:view.getUint16(body+14,true)};
        if(format.encoding===65534&&size>=40&&body+40<=view.byteLength)format.encoding=view.getUint16(body+24,true);
      }
      if(type==='data'){data={offset:body,size};break}
      offset=body+size+(size&1);
    }
    if(!format||!data||!((format.encoding===1&&[8,16,24,32].includes(format.bits))||(format.encoding===3&&[32,64].includes(format.bits)))||![1,2].includes(format.channels)||
       format.blockAlign!==format.channels*(format.bits/8)||format.sampleRate<8000||format.sampleRate>192000||
       data.offset+data.size>Number(match[2])||data.size%format.blockAlign!==0)
      throw Error('Unsupported WAV format');
    return new VFWavRangeSource(target.href,format,data,signal);
  }
  constructor(url,format,data,signal){
    this.url=url;this.sampleRate=format.sampleRate;this.numberOfChannels=format.channels;
    this.blockAlign=format.blockAlign;this.encoding=format.encoding;this.bits=format.bits;this.bytesPerSample=format.bits/8;this.dataOffset=data.offset;this.length=data.size/format.blockAlign;this.signal=signal;
    this.duration=this.length/this.sampleRate;
  }
  async read(start,end){
    if(!Number.isSafeInteger(start)||!Number.isSafeInteger(end)||start<0||end<=start||end>this.length)throw Error('Invalid audio frame range');
    const first=this.dataOffset+start*this.blockAlign,last=this.dataOffset+end*this.blockAlign-1;
    const response=await fetch(this.url,{headers:{Range:`bytes=${first}-${last}`},cache:'no-store',signal:this.signal});
    if(response.status!==206)throw Error('Audio range request failed');
    const range=response.headers.get('Content-Range')||'';
    if(!range.startsWith(`bytes ${first}-${last}/`))throw Error('Audio range mismatch');
    const bytes=await response.arrayBuffer(),frames=end-start;
    if(bytes.byteLength!==frames*this.blockAlign)throw Error('Incomplete audio range');
    const data=new DataView(bytes),left=new Float32Array(frames),right=new Float32Array(frames);
    const sample=offset=>{
      let value;
      if(this.encoding===3)value=this.bits===32?data.getFloat32(offset,true):data.getFloat64(offset,true);
      else if(this.bits===8)value=(data.getUint8(offset)-128)/128;
      else if(this.bits===16)value=data.getInt16(offset,true)/32768;
      else if(this.bits===24)value=((data.getUint8(offset)|data.getUint8(offset+1)<<8|data.getUint8(offset+2)<<16)<<8>>8)/8388608;
      else value=data.getInt32(offset,true)/2147483648;
      return Number.isFinite(value)?value:0;
    };
    for(let i=0;i<frames;i++){
      left[i]=sample(i*this.blockAlign);
      right[i]=this.numberOfChannels===2?sample(i*this.blockAlign+this.bytesPerSample):left[i];
    }
    return [left,right];
  }
}
