/* Preparation for a bounded stereo mixer. Sources must themselves read in blocks. */
export class VFActiveBlockMixer {
  constructor({tracks, sampleRate, length, maxBlockSeconds = 2, onPeak = null}) {
    if (!Array.isArray(tracks) || tracks.length < 1 || tracks.length > 53 ||
        !Number.isSafeInteger(length) || length < 1 || !Number.isFinite(sampleRate) || sampleRate <= 0 ||
        !Number.isFinite(maxBlockSeconds) || maxBlockSeconds <= 0 || maxBlockSeconds > 5)
      throw Error('Invalid mixer configuration');
    this.sampleRate = sampleRate;
    this.length = length;
    this.maxBlockFrames = Math.floor(sampleRate * maxBlockSeconds);
    this.closed = false;
    this.abort = new AbortController();
    this.onPeak = typeof onPeak === 'function' ? onPeak : null;
    this.reading = false;
    this.readDone = null;
    this.tracks = new Map();
    for (const track of tracks) {
      if (!track?.id || this.tracks.has(track.id) || typeof track.open !== 'function')
        throw Error('Invalid track');
      const gain = Number(track.gain ?? 0);
      if (!Number.isFinite(gain) || gain < 0 || gain > 1) throw Error('Invalid gain');
      this.tracks.set(track.id, {open: track.open, gain, source: null});
    }
  }

  async _release(track) {
    const source = track.source;
    track.source = null;
    if (source && typeof source.close === 'function') await source.close();
  }

  async setGain(id, gain) {
    const track = this.tracks.get(id);
    gain = Number(gain);
    if (!track || !Number.isFinite(gain) || gain < 0 || gain > 1 || this.closed)
      throw Error('Invalid gain');
    track.gain = gain;
    // A block already being read owns its sources until the read finishes.
    if (gain === 0 && !this.reading) await this._release(track);
  }

  async read(start, end) {
    if (this.closed || this.reading || !Number.isSafeInteger(start) || !Number.isSafeInteger(end) ||
        start < 0 || end <= start || end > this.length || end - start > this.maxBlockFrames)
      throw Error('Invalid audio frame range');
    this.reading = true;
    this.readDone = new Promise(resolve => { this.finishRead = resolve; });
    const left = new Float32Array(end - start), right = new Float32Array(end - start);
    // Snapshot gains per block so changes take effect at a defined boundary.
    const levels = [...this.tracks.values()].map(track => [track, track.gain]);
    try {
      for (const [track, gain] of levels) {
        if (gain === 0 || this.closed) continue;
        if (!track.source) {
          const source = await track.open({signal:this.abort.signal});
          if (!source || typeof source.read !== 'function' || source.length !== this.length ||
              source.sampleRate !== this.sampleRate) {
            if (source && typeof source.close === 'function') await source.close();
            throw Error('Track is not aligned');
          }
          track.source = source;
        }
        if (this.closed) throw new DOMException('Aborted', 'AbortError');
        const pair = await track.source.read(start, end, {signal:this.abort.signal});
        if (!Array.isArray(pair) || pair.length !== 2 || pair.some(x => !(x instanceof Float32Array) || x.length !== end - start))
          throw Error('Incomplete audio frame data');
        for (let i = 0; i < left.length; i++) {
          left[i] += pair[0][i] * gain;
          right[i] += pair[1][i] * gain;
        }
      }
      if (this.onPeak) {
        let peak = 0;
        for (let i=0; i<left.length; i++) peak = Math.max(peak, Math.abs(left[i]), Math.abs(right[i]));
        this.onPeak({peak, clipping:peak>1});
      }
      return [left, right];
    } finally {
      try {
        for (const track of this.tracks.values()) if (this.closed || track.gain === 0) await this._release(track);
      } finally {
        this.reading = false;
        this.finishRead();
      }
    }
  }

  async close() {
    this.closed = true;
    this.abort.abort();
    if (this.reading) await this.readDone;
    else for (const track of this.tracks.values()) await this._release(track);
  }
}
