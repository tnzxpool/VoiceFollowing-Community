/* Experimental only: not wired into the production LIVE UI. */
import {VFActiveBlockMixer} from './vf-active-block-mixer.mjs';
import {VFLiveStretch} from './vf-live-stretch.mjs';

export class VFExperimentalActivePlayer {
  static async create({context, tracks, sampleRate, length, onPeak, createEngine = options => VFLiveStretch.create(options)}) {
    if (!context || context.sampleRate !== sampleRate) throw Error('Audio sample rate must match the output');
    const mixer = new VFActiveBlockMixer({tracks, sampleRate, length, onPeak});
    // The stretch engine sees a stereo source, independent of track count.
    mixer.numberOfChannels = 2;
    try {
      const engine = await createEngine({context, stems:[{id:'stereo_mix',source:mixer,level:1}],
        blockSeconds:1, aheadSeconds:2, retainedSeconds:1});
      return new VFExperimentalActivePlayer(mixer, engine);
    } catch (error) {
      await mixer.close();
      throw error;
    }
  }

  constructor(mixer, engine) {
    this.mixer = mixer;
    this.engine = engine;
    this.closed = false;
    this.pending = Promise.resolve();
  }

  _perform(action) {
    if (this.closed) return Promise.reject(Error('Player closed'));
    const task = this.pending.catch(()=>{}).then(async()=>{
      if (this.closed) throw Error('Player closed');
      return action();
    });
    this.pending = task;
    return task;
  }

  play(when) { return this._perform(()=>this.engine.play(when)); }
  pause() { return this._perform(()=>this.engine.pause()); }
  seek(seconds) { return this._perform(()=>this.engine.seek(seconds)); }
  setPlayback(speed, key) { return this._perform(()=>this.engine.setPlayback(speed,key)); }
  currentPosition() { return this.engine.currentPosition(); }

  // While playing, apply gains to future mix blocks. Rebuilding at zero
  // would stop the current audio while the worklet and decoders refill.
  // While paused, refresh the queued mix when the active sources change.
  setGain(id, value) {
    return this._perform(async()=>{
      const previous = this.mixer.tracks.get(id)?.gain;
      await this.mixer.setGain(id, value);
      const next = Number(value);
      if (this.engine.playing || (previous === 0) === (next === 0)) {
        const ahead = Number(this.engine.bufferingAheadSeconds);
        return {status:'next_blocks', bufferedSourceSeconds:Number.isFinite(ahead)?Math.max(0,ahead):null};
      }
      const position = this.engine.currentPosition();
      await this.engine.seek(position);
      return {status:'sources_changed', position};
    });
  }

  async close() {
    if (this.closed) return;
    this.closed = true;
    // Abort source reads first, so closing cannot wait indefinitely on a fetch.
    const stopping = this.mixer.close();
    try { await this.pending; } catch {}
    try { await this.engine.close(); } finally { await stopping; }
  }
}
