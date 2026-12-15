// Work on 10 ms onset envelopes, offline. Keep the metrical level across windows.
// No waveform, FFT or model is retained by the live player.
const STRIDE: usize = 200;

fn peaks(env: &[f32]) -> Vec<f32> {
    let mut out=vec![0f32;env.len()];
    for (i,p) in env.windows(3).enumerate() {
        if p[1] > 0.06 && p[1] >= p[0] && p[1] > p[2] {
            let v=p[1].min(2.);
            for (j,w) in [0.55,1.,0.55].iter().enumerate() {
                out[i+j]=out[i+j].max(v*w);
            }
        }
    }
    out
}

fn estimate(x:&[f32], period:f32) -> Option<(f32,f32)> {
    if x.len()<400 {return None}
    let lo=(period*0.81).round().max(28.) as usize;
    let hi=(period*1.22).round().min(133.) as usize;
    let power=x.iter().map(|a|a*a).sum::<f32>();
    if power<3. {return None}
    let mut best=(period,0.);
    let mut ac=[0.0;270];
    for lag in lo-1..=hi*2+2 {
        ac[lag]=x.iter().zip(&x[lag..]).map(|(a,b)|a*b).sum::<f32>()/power;
    }
    for i in lo..=hi {
        let c=ac[i]+0.45*(ac[i-1]+ac[i+1])+0.58*ac[2*i]+0.35*(ac[2*i-1]+ac[2*i+1]);
        let score=c/(1.+12.*(i as f32/period-1.).powi(2));
        if score>best.1 {best=(i as f32,score)}
    }
    (best.1>0.21).then_some(best)
}

pub(super) fn track(drums:&[f32], mix:&[f32], nominal:f64)->Option<Vec<f64>> {
    let n=drums.len().min(mix.len());
    if n<1200 || drums.len().abs_diff(mix.len())>10 || !(27.0..=134.0).contains(&nominal){return None}
    let d=peaks(&drums[..n]);
    let m=peaks(&mix[..n]);
    let base=nominal as f32;
    let mut windows=Vec::new();
    let mut regular=0;
    let mut slower=0;
    for center in (0..n).step_by(STRIDE) {
        let w=&d[center.saturating_sub(500)..(center+500).min(n)];
        let fast=estimate(w,base);
        let slow=if base<40. {estimate(w,base*2.)}else{None};
        if fast.is_some(){regular+=1}
        if slow.is_some_and(|(_,v)|v>fast.map_or(0.25,|(_,s)|s*0.82)){slower+=1}
        windows.push((fast,slow));
    }
    // A uniform fast pulse also correlates at its octave. Require positive
    // evidence to halve a tightly repeating fast beat. For weaker pulses, allow adjacent subdivisions to contribute.
    let steady = windows.iter().filter(|(a,_)|a.is_some_and(|(_,v)|v>1.45)).count();
    let half=slower>=4 && slower*2>regular && steady*2<regular.max(1);
    let target=if half {base*2.}else{base};
    let values:Vec<_>=windows.iter().map(|&(a,b)|if half{b}else{a}).collect();
    let strong=values.iter().filter(|v|v.is_some()).count();
    if strong<4||strong*4<values.len(){return None}
    let mut tempo=Vec::new();
    for i in 0..values.len(){
        let mut local:Vec<_>=values[i.saturating_sub(1)..(i+2).min(values.len())].iter().flatten().map(|x|x.0).collect();
        local.sort_by(f32::total_cmp);
        let center=if local.is_empty(){target}else{(local[local.len()/2]+local[(local.len()-1)/2])*0.5};
        tempo.push(center);
    }
    // Choose a path across the whole recording, including future evidence.
    // Penalise changes in beat length as well as deviation from the local pulse.
    let mut path=vec![0u16;n];
    let mut scores=[0f32;256];
    let mut periods=[target;256];
    let mut end=0;
    let mut high=0.;
    for i in 0..n {
        let k=i/STRIDE;
        let period=tempo[k]+(tempo[(k+1).min(tempo.len()-1)]-tempo[k])*(i%STRIDE) as f32/STRIDE as f32;
        let mut best=0.;
        let mut history=period;
        for gap in (period*0.80) as usize..=((period*1.22) as usize).min(i){
            let j=(i-gap)%256;
            let g=gap as f32;
            let cost=35.*(g/period-1.).powi(2)+50.*(g/periods[j]-1.).powi(2);
            let candidate=scores[j]-cost;
            if candidate>best {best=candidate;path[i]=gap as u16;history=0.6*periods[j]+0.4*g}
        }
        let support=if values[k].is_some(){d[i]+0.08*m[i]}else{0.6*d[i]+0.45*m[i]};
        scores[i%256]=best+support-0.045;
        periods[i%256]=history;
        if scores[i%256]>high{high=scores[i%256];end=i}
    }
    let mut beats=Vec::new();
    loop{
        beats.push(end as f64/100.);
        if path[end]==0{break}
        end-=path[end] as usize;
    }
    beats.reverse();
    if beats.len()<12 || beats.last()? - beats[0] < n as f64*0.007 {return None}
    // Dampen isolated early/late hits, while leaving a steady ramp unchanged.
    let mut previous=beats[0];
    for i in 1..beats.len()-1 {
        let raw=beats[i];
        let adjustment=(previous+beats[i+1])*0.5-raw;
        beats[i]+=0.4*adjustment.clamp(-0.035,0.035);
        previous=raw;
    }
    Some(beats)
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drums_outweigh_a_fast_mix_and_keep_phase_across_a_fill() {
        let mut d=vec![0.;6000];let mut m=vec![0.;6000];
        for i in (15..6000).step_by(36){m[i]=1.7}
        for i in (40..6000).step_by(72){if !(2200..2600).contains(&i){d[i]=1.5}}
        let b=track(&d,&m,36.).unwrap();
        assert!(b.len()>=80 && b.len()<=85);
        for t in b {assert!(((t-0.4)/0.72-((t-0.4)/0.72).round()).abs()<0.045)}
    }
    #[test]
    fn retains_a_sustained_slowdown() {
        let mut d=vec![0.;7300];
        for i in (25..3025).step_by(60).chain((3025..7300).step_by(70)){d[i]=1.6}
        let b=track(&d,&d,62.).unwrap();
        for (lo,hi,p) in [(3.,26.,0.60),(36.,68.,0.70)]{
            let gaps:Vec<_>=b.windows(2).filter(|a|a[0]>lo&&a[1]<hi).map(|a|a[1]-a[0]).collect();
            assert!(gaps.len()>25 && gaps.iter().all(|v|(v-p).abs()<0.025));
        }
    }
    #[test]
    fn does_not_halve_an_even_fast_beat() {
        let mut d=vec![0.;4800];
        for i in (10..4800).step_by(35) {d[i]=1.4}
        let b=track(&d,&d,35.).unwrap();
        assert!(b.len()>130);
    }
    #[test]
    fn ignores_silence_and_truncated_stems() {
        assert!(track(&vec![0.;1600],&vec![1.;1600],50.).is_none());
        assert!(track(&vec![1.;1600],&vec![1.;1700],50.).is_none());
    }
}

// A steady subdivision can be stronger than the quarter (e.g. syncopated
// sixteenths). Test independent drum tempos before following the mix.
pub(super) fn locked(high: &[f32]) -> Option<Vec<f64>> {
    const WINDOW: usize = 2400; // 12 seconds at 200 Hz
    if high.len() < WINDOW*3 || high.len()>200*1200 { return None }
    let mut hits=vec![0.0; high.len()];
    for (i,w) in high.windows(3).enumerate() {
        if w[1]>=w[0] && w[1]>w[2] { hits[i+1]=(w[1] as f64).powi(2); }
    }
    let windows:Vec<_>=hits.chunks_exact(WINDOW).collect();
    let power=windows.iter().map(|w|w.iter().sum::<f64>()).sum::<f64>();
    if power<1e-6 {return None}
    let coherence=|bpm:f64| {
        let c=2.0*(std::f64::consts::TAU*bpm/12000.).cos();
        windows.iter().map(|w|{
            let (mut a,mut b)=(0.,0.);
            for &x in *w { (a,b)=(x+c*a-b,a); }
            (a*a+b*b-c*a*b).max(0.).sqrt()
        }).sum::<f64>()/power
    };
    let mut best=(0.,0.);
    for step in 260..=720 {
        let bpm=step as f64/4.;
        let fundamental=coherence(bpm);
        if fundamental<0.20 {continue}
        let fourth=coherence(4.*bpm);
        if fourth<0.60 {continue}
        let score=(fundamental+0.45*coherence(2.*bpm)+fourth)/
            (1.+0.8*(bpm/110.).ln().powi(2));
        if score>best.0 { best=(score,bpm); }
    }
    if best.0<1.05 {return None}
    let mut bpm=best.1;
    let mut quality=0.;
    for i in -15..=15 {
        let candidate=best.1+i as f64/100.;
        let score=coherence(4.*candidate);
        if score>quality {quality=score;bpm=candidate;}
    }
    let period=12000./bpm;
    // Fold short sections onto the quarter. Carry phase across quiet passages
    // and only change subdivisions when sustained accents outweigh continuity.
    const BINS:usize=80;
    const STEP:usize=400;
    let mut score=[0.;BINS];
    let mut back=Vec::new();
    let avg=power/(windows.len()*WINDOW) as f64;
    let mut reliable=0;
    let mut changed_windows=0;
    let mut subdivision_phase=Vec::new();
    for center in (0..hits.len()).step_by(STEP) {
        let mut hist=[0.;BINS];
        let left=center.saturating_sub(800);
        let right=(center+800).min(hits.len());
        let mut sum=0.;
        for (i,&hit) in hits[left..right].iter().enumerate() {
            if hit==0. {continue}
            let bin=(((left+i) as f64/period).fract()*BINS as f64).round() as usize;
            hist[bin%BINS]+=hit;
            sum+=hit;
        }
        // The fourth harmonic follows sixteenth-note timing even when
        // the loudest instrument alternates between beat and offbeat.
        let (mut x,mut y)=(0.,0.);
        for (i,&weight) in hist.iter().enumerate() {
            let angle=std::f64::consts::TAU*4.*i as f64/BINS as f64;
            x+=weight*angle.cos();
            y+=weight*angle.sin();
        }
        let coherent=sum>avg*320. && x.hypot(y)>0.62*sum;
        // A short ritardando can disappear in the whole-song score. Require
        // repeated local evidence of a different quarter, not just a fill.
        let alternate = !coherent && sum>avg*320. && right-left==1600 && {
            let at = |ratio:f64| {
                let mut re=0.;
                let mut im=0.;
                for (i,&hit) in hits[left..right].iter().enumerate() {
                    if hit==0. {continue}
                    let (sin,cos)=(std::f64::consts::TAU*i as f64*ratio/period).sin_cos();
                    re+=hit*cos;
                    im+=hit*sin;
                }
                re.hypot(im)/sum
            };
            let baseline=at(1.);
            (82_i32..=118).filter(|r|r.abs_diff(100)>=4).any(|r| {
                let ratio=r as f64/100.;
                at(ratio)>0.58_f64.max(baseline+0.25) && at(2.*ratio)>0.55
            })
        };
        changed_windows=if alternate {changed_windows+1} else {0};
        if changed_windows>=3 {return None}
        subdivision_phase.push(coherent.then(||y.atan2(x)/(4.*std::f64::consts::TAU)));
        let mut next=[0.;BINS];
        let mut links=[0u8;BINS];
        let mut strongest=0f64;
        for j in 0..BINS {
            let strength=(0..=8).map(|k| hist[(j+BINS+k-4)%BINS]*(-0.15*(k as f64-4.).powi(2)).exp()).sum::<f64>()/
                sum.max(avg*320.);
            strongest=strongest.max(strength);
            let mut value=f64::NEG_INFINITY;
            for (prev,&s) in score.iter().enumerate() {
                let delta=j.abs_diff(prev);
                let dist=delta.min(BINS-delta) as f64;
                let candidate=s-0.032*dist-0.002*dist*dist;
                if candidate>value {value=candidate;links[j]=prev as u8;}
            }
            next[j]=value+strength;
        }
        if strongest>0.22 { reliable+=1; }
        score=next;
        back.push(links);
    }
    if reliable*2<back.len(){return None}
    let mut bin=(0..BINS).max_by(|&a,&b|score[a].total_cmp(&score[b]))?;
    let mut phase=Vec::new();
    for row in back.iter().rev(){phase.push(bin as f64/BINS as f64);bin=row[bin] as usize;}
    phase.reverse();
    // Choose the quarter once. On a steady grid, a change of accent
    // must not move the metronome by one or two sixteenths.
    let anchor=subdivision_phase.iter().position(Option::is_some)?;
    let align=|raw:f64, near:f64|raw+((near-raw)*4.).round()/4.;
    let mut last=align(subdivision_phase[anchor]?,phase[anchor]);
    phase[..=anchor].fill(last);
    let mut prev=anchor;
    for (i,raw) in subdivision_phase.iter().enumerate().skip(anchor+1){
        let Some(raw)=raw else {continue};
        let now=align(*raw,last);
        let span=(i-prev) as f64;
        for j in prev+1..=i {
            phase[j]=last+(now-last)*(j-prev) as f64/span;
        }
        prev=i;
        last=now;
    }
    phase[prev..].fill(last);
    let mut beats=Vec::new();
    for n in -1..=(hits.len() as f64/period).ceil() as i32+2 {
        let k=(n as f64*period/STEP as f64).max(0.);
        let at=|i:usize|phase[i.min(phase.len()-1)];
        let offset=at(k as usize)+(at(k as usize+1)-at(k as usize))*k.fract();
        let pos=(n as f64+offset)*period;
        if pos>=0. && pos<hits.len() as f64 {beats.push(pos/200.);}
    }
    Some(beats)
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    #[test]
    fn stable_quarters_survive_syncopated_sixteenths() {
        for bpm in [88., 95., 112.] {
            let mut attacks = vec![0f32; 24000];
            for i in 0..700 {
                let index = (18. + i as f64 * 3000. / bpm).round() as usize;
                if index>=attacks.len(){break}
                attacks[index]=[1.,0.05,0.28,0.6,0.58,0.15,0.5,0.65][i%8];
            }
            let beats=locked(&attacks).unwrap();
            assert!(beats.windows(2).all(|pair| (pair[1]-pair[0]-60./bpm).abs()<0.015));
        }
    }
    #[test]
    fn shifting_accents_do_not_shift_the_quarter() {
        let mut d=vec![0.;24000];
        for i in 0..800 {
            let t=16+i*30;
            let accent=if i<320 {0} else if i<540 {1} else {2};
            d[t]=if i%4==accent {1.0} else {0.24};
        }
        let b=locked(&d).unwrap();
        assert_eq!(b.len(),200);
        for (i,t) in b.iter().enumerate(){
            assert!((t-(0.08+i as f64*0.6)).abs()<0.012,"{i}: {t}");
        }
    }
    #[test]
    fn short_slow_section_is_not_flattened_by_long_steady_sections() {
        let mut d=vec![0.;24000];
        for i in (16..9616).step_by(120).chain((9616..12916).step_by(132))
            .chain((12916..24000).step_by(120)) {d[i]=1.;}
        assert!(locked(&d).is_none());
        let env:Vec<_>=d.iter().step_by(2).copied().collect();
        let b=track(&env,&env,60.).unwrap();
        for (start,end,expected) in [(8.,44.,0.60),(51.,62.,0.66),(70.,110.,0.60)] {
            let gaps:Vec<_>=b.windows(2).filter(|w|w[0]>start&&w[1]<end).collect();
            assert!(gaps.len()>12 && gaps.iter().all(|w|(w[1]-w[0]-expected).abs()<0.025));
        }
    }
    #[test]
    fn quiet_or_unstable_drums_leave_tracking_to_the_adaptive_detector() {
        assert!(locked(&vec![0.;24000]).is_none());
        let mut d=vec![0.;24000];
        for i in (0..12000).step_by(120).chain((12000..24000).step_by(143)){d[i]=1.;}
        assert!(locked(&d).is_none());
    }
}
