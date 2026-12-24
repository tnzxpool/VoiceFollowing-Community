/* Estimates a steady beat from the drum stem already loaded for playback. */
(function(root){
  function detect(buffer,includeOnsets=false){
    if(!buffer||!Number.isFinite(buffer.sampleRate)||buffer.sampleRate<=0||!buffer.length)return null;
    const sampleRate=buffer.sampleRate, hop=Math.max(1,Math.round(sampleRate*.01));
    const limit=Math.min(buffer.length,Math.round(sampleRate*90));
    const channels=Array.from({length:Math.min(buffer.numberOfChannels||1,2)},(_,i)=>buffer.getChannelData(i));
    if(!channels.length||limit<hop*800)return null;
    const energy=[];
    for(let start=0;start<limit;start+=hop){
      let sum=0,count=0;
      for(let i=start;i<Math.min(start+hop,limit);i+=2){
        let value=0;for(const channel of channels)value+=channel[i]||0;
        value/=channels.length;sum+=value*value;count++;
      }
      energy.push(Math.sqrt(sum/Math.max(1,count)));
    }
    const novelty=energy.map((value,i)=>i?Math.max(0,value-energy[i-1]):0);
    const mean=novelty.reduce((sum,value)=>sum+value,0)/novelty.length;
    const variance=novelty.reduce((sum,value)=>sum+(value-mean)**2,0)/novelty.length;
    const threshold=mean+Math.sqrt(variance)*.6;
    const peaks=[];
    for(let i=1;i<novelty.length-1;i++){
      const strength=novelty[i];
      if(strength<=threshold||strength<novelty[i-1]||strength<novelty[i+1])continue;
      const peak={time:i*hop/sampleRate,strength};
      if(peaks.length&&peak.time-peaks[peaks.length-1].time<.08){
        if(strength>peaks[peaks.length-1].strength)peaks[peaks.length-1]=peak;
      }else peaks.push(peak);
    }
    if(peaks.length<12)return null;
    const total=peaks.reduce((sum,peak)=>sum+peak.strength,0);
    let best=null;
    for(let bpm=40;bpm<=240;bpm++){
      const period=60/bpm,tolerance=Math.min(.025,period*.06);
      let matched=0,eligible=0,j=0;
      for(const peak of peaks){
        const target=peak.time+period;
        if(target>peaks[peaks.length-1].time+tolerance)break;
        eligible+=peak.strength;
        while(j<peaks.length&&peaks[j].time<target-tolerance)j++;
        const nearby=[peaks[j],peaks[j+1]].filter(Boolean).filter(other=>Math.abs(other.time-target)<=tolerance);
        if(nearby.length){
          const error=Math.min(...nearby.map(other=>Math.abs(other.time-target)));
          matched+=peak.strength*(1-error/tolerance);
        }
      }
      if(eligible<total*.35)continue;
      const fit=matched/eligible;
      const preference=1-.08*Math.min(1,Math.abs(bpm-115)/115);
      const score=fit*preference;
      if(!best||score>best.score)best={bpm,period,score,fit};
    }
    if(!best||best.fit<.28)return null;
    // Refine the coarse integer BPM over the whole sample. A one-BPM rounding
    // error is large enough for a metronome to drift several beats per song.
    let refined=null;
    for(let candidate=Math.max(40,best.bpm-1);candidate<=Math.min(240,best.bpm+1)+1e-8;candidate+=.02){
      const period=60/candidate;let re=0,im=0;
      for(const peak of peaks){const angle=2*Math.PI*peak.time/period;re+=peak.strength*Math.cos(angle);im+=peak.strength*Math.sin(angle)}
      const strength=Math.hypot(re,im);
      if(!refined||strength>refined.strength)refined={bpm:candidate,period,re,im,strength};
    }
    if(!refined)return null;
    const angle=(Math.atan2(refined.im,refined.re)+2*Math.PI)%(2*Math.PI);
    let bpm=refined.bpm,offset=angle/(2*Math.PI)*refined.period;
    while(bpm<80)bpm*=2;
    while(bpm>160)bpm/=2;
    const normalizedPeriod=60/bpm;
    offset=((offset%normalizedPeriod)+normalizedPeriod)%normalizedPeriod;
    const result={bpm:Math.round(bpm*100)/100,offset:Math.round(offset*1000)/1000,confidence:Math.round(best.fit*100)/100};
    if(includeOnsets)result.onsets=peaks.map(peak=>({time:peak.time,strength:peak.strength}));
    return result;
  }
  // Build a gently varying beat grid from overlapping local tempo estimates.
  // Half/double-tempo estimates describe the same pulse. Use the first
  // reliable window to choose the subdivision, then reject actual outliers.
  function mapFromWindows(windows,duration){
    if(!Array.isArray(windows)||windows.length<2||!Number.isFinite(duration)||duration<=0)return null;
    const candidates=windows.filter(w=>w.beat&&w.beat.confidence>=.28&&w.beat.bpm>=40&&w.beat.bpm<=240&&Number.isFinite(w.beat.offset));
    if(candidates.length<Math.ceil(windows.length*.65))return null;
    const reference=candidates[0].beat.bpm;
    const normalized=candidates.map(window=>{
      let bpm=window.beat.bpm;
      while(bpm<reference/Math.SQRT2)bpm*=2;
      while(bpm>reference*Math.SQRT2)bpm/=2;
      return {...window,beat:{...window.beat,bpm}};
    });
    const ordered=normalized.map(w=>w.beat.bpm).sort((a,b)=>a-b),median=ordered[Math.floor(ordered.length/2)];
    const consistent=normalized.filter(w=>Math.abs(w.beat.bpm/median-1)<.12);
    if(consistent.length<Math.ceil(windows.length*.65)||consistent[0].start>30||duration-(consistent.at(-1).start+consistent.at(-1).length)>30)return null;
    const anchors=[];
    for(const w of consistent){
      const d=w.beat;
      const period=60/d.bpm,center=w.start+w.length/2,base=w.start+d.offset;
      let time=base+Math.round((center-base)/period)*period;
      if(!anchors.length){anchors.push({time,index:0,period});continue}
      const previous=anchors[anchors.length-1],count=Math.round((time-previous.time)/((period+previous.period)/2));
      if(count<1||center-previous.time>50||Math.abs(period/previous.period-1)>.12)return null;
      const actual=(time-previous.time)/count;
      if(Math.abs(actual/((period+previous.period)/2)-1)>.08)return null;
      anchors.push({time,index:previous.index+count,period});
    }
    let first=anchors[0];while(first.time>0){first={time:first.time-first.period,index:first.index-1,period:first.period};}
    const beats=[];let cursor=first.time,idx=first.index;
    while(cursor<0){cursor+=first.period;idx++}
    for(;cursor<=duration&&beats.length<100000;idx++){
      beats.push(cursor);
      let left=anchors[0],right=anchors[anchors.length-1];
      for(let j=0;j<anchors.length-1;j++)if(idx>=anchors[j].index&&idx<anchors[j+1].index){left=anchors[j];right=anchors[j+1];break}
      if(idx<anchors[0].index)cursor+=anchors[0].period;
      else if(idx>=anchors[anchors.length-1].index)cursor+=anchors[anchors.length-1].period;
      else cursor=left.time+(idx+1-left.index)*(right.time-left.time)/(right.index-left.index);
    }
    if(beats.length<8)return null;
    // As in established beat trackers, align an interpolated beat to a nearby
    // onset, with a narrow search window to avoid snapping to another subdivision.
    const onsets=[];
    for(const w of consistent)for(const peak of (w.beat.onsets||[]))onsets.push({time:w.start+peak.time,strength:peak.strength});
    onsets.sort((a,b)=>a.time-b.time);
    if(onsets.length){
      let left=0;const refined=beats.slice();
      for(let i=0;i<beats.length;i++){
        const t=beats[i];while(left<onsets.length&&onsets[left].time<t-.085)left++;
        let best=null,score=0;
        for(let j=left;j<onsets.length&&onsets[j].time<=t+.085;j++){
          const peak=onsets[j],distance=Math.abs(peak.time-t),weight=peak.strength*Math.exp(-.5*(distance/.045)**2);
          if(weight>score){best=peak;score=weight}
        }
        if(best)refined[i]=best.time;
      }
      for(let i=1;i<refined.length-1;i++){
        const expected=(beats[i+1]-beats[i-1])/2;
        if(Math.abs(refined[i]-refined[i-1]-expected)>expected*.18||Math.abs(refined[i+1]-refined[i]-expected)>expected*.18)refined[i]=beats[i];
      }
      return refined;
    }
    return beats;
  }
  // Don't lock a whole performance to a quiet or syncopated introduction.
  function consensus(windows){
    const hits=windows.filter(w=>w.beat&&w.beat.confidence>=.28);
    if(windows.length<2)return hits[0]?.beat||null;
    const groups=hits.map(w=>hits.filter(x=>Math.abs(x.beat.bpm/w.beat.bpm-1)<.035));
    groups.sort((a,b)=>b.length-a.length||b[0].beat.confidence-a[0].beat.confidence);
    const group=groups[0];
    if(!group||group.length<Math.max(2,Math.ceil(windows.length*.5)))return null;
    const bpms=group.map(x=>x.beat.bpm).sort((a,b)=>a-b);
    const bpm=bpms[Math.floor(bpms.length/2)],period=60/bpm;
    const first=group[0],phase=first.start+first.beat.offset;
    return {bpm,offset:((phase%period)+period)%period,confidence:first.beat.confidence};
  }
  const api={detect,mapFromWindows,consensus};
  if(typeof module!=='undefined'&&module.exports)module.exports=api;
  root.VFBeatDetector=api;
})(typeof window!=='undefined'?window:globalThis);
