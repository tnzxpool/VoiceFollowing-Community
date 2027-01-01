const assert = require('node:assert/strict');
const fs = require('node:fs');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(require.resolve('./app.js'), 'utf8');
function section(first, next) {
  const start = source.indexOf(first);
  const end = source.indexOf(next, start + first.length);
  assert.ok(start >= 0 && end > start, first);
  return source.slice(start, end);
}
const mapping = section('function mapTempoPosition(', 'function unloadSongTempo(')
  + section('function fixedLiveClick(', 'async function requestTempoStems(');
const song = { id: 'song', duration: 9, tracks: [{ id: 'bass' }, { id: 'drums' }] };
const fixed = {
  status: 'ready', bpm: 120, sampleRate: 44100, frames: 441000, duration: 10,
  inputTimes: [0, 3, 5, 9], outputTimes: [0, 4, 6, 10], beats: [.2, .7, 1.2],
  tracks: { bass: '/audio/bass', drums: '/audio/drums' }
};
function harness(script, values = {}) {
  const context = vm.createContext({ ...values, tr: key => key });
  vm.runInContext(mapping + script, context);
  return context;
}

test('LIVE B requires a complete aligned manifest and never falls back to original audio', () => {
  const ctx = harness('');
  assert.equal(ctx.validateTempoStems(fixed, 120, song), fixed);
  for (const invalid of [
    { bpm: 119 }, { frames: 440000 }, { tracks: { bass: '/audio/bass' } },
    { beats: [.1, .2, .15] }, { beats: [.1, .6, 1.15] },
    { tracks: { bass: '//other.invalid/bass', drums: '/audio/drums' } },
    { tracks: { bass: '/audio/drums', drums: '/audio/drums' } }, { outputTimes: [0, 1, 2, 9] },
    { inputTimes: [0, 2, 3, 6] }, { inputTimes: [0, 2, 9] },
    { tracks: { bass: 'https://other.invalid/bass', drums: '/audio/drums' } }
  ]) assert.throws(() => ctx.validateTempoStems({ ...fixed, ...invalid }, 120, song));
});

test('A to B and back keeps a musical instant even between anchors', () => {
  const ctx = harness('');
  for (const time of [0, 2.45, 3, 3.5, 8.999, 9]) {
    const target = ctx.liveClockPosition(time, null, fixed);
    assert.ok(Math.abs(ctx.liveClockPosition(target, fixed, null) - time) < 1e-8);
  }
  assert.equal(ctx.liveClockPosition(3, null, fixed), 4);
  const other = { inputTimes: [0, 3, 9], outputTimes: [0, 2.5, 8] };
  assert.equal(ctx.liveClockPosition(4, fixed, other), 2.5);
});

test('LIVE click follows B after changing the click volume or phase', () => {
  const ctx = harness('');
  const original = { auto: false, continuous: true, bpm: 98, doubleTime: true, volume: 39, phaseTrimMs: -30 };
  const effective = ctx.fixedLiveClick(original, fixed);
  assert.equal(effective.bpm, 120);
  assert.equal(effective.offset, .2);
  assert.equal(effective.volume, 39);
  assert.equal(effective.phaseTrimMs, -30);
  assert.equal(effective.auto, true);
  assert.equal(effective.doubleTime, false);
  assert.equal(original.bpm, 98);
  assert.equal(ctx.fixedLiveClick(original, null), original);
});

test('Timed lyrics follow the B transport and use the inverse map after seeking', () => {
  const shown = [];
  let delay;
  const ctx = harness(section('function updateLyrics(time,transport)', 'async function findSong('), {
    activeLyric: -1, liveSettings: [{ base: true }], liveIndex: 0, liveSong:song,
    lrcLines: [{ time: 1.5 }, { time: 3 }, { time: 6 }],
    clearTimeout() {}, setTimeout(fn, ms) { delay = ms; },
    highlightLyricLine(line) { shown.push(line); }
  });
  const transport = { fixed, speed: 1, playing: true };
  ctx.updateLyrics(3.8, transport);
  assert.deepEqual(shown, [0]);
  assert.ok(delay >= 199 && delay <= 201);
  ctx.updateLyrics(4, transport);
  ctx.updateLyrics(9.25, transport);
  ctx.updateLyrics(2.5, transport);
  assert.deepEqual(shown, [0, 1, 2, 0]);
  ctx.updateLyrics(3.1, { speed: 1, playing: false });
  assert.equal(shown.at(-1), 1);
});

test('Bass shortcut mutes and restores the previous level separately for each setlist slot', () => {
  const levels = [];
  const slider = { value: '62', dispatchEvent(event) { assert.equal(event.type, 'input'); levels.push(Number(this.value)); } };
  const ctx = harness(section('function toggleLiveBass(', 'let voicePlan='), {
    Event, liveBassLevels: new Map(), liveEntries: [song.id, song.id], liveSong: song,
    liveIndex: 0, $: selector => selector === '#mix-bass' ? slider : null
  });
  ctx.toggleLiveBass();
  ctx.liveIndex = 1;
  slider.value = '85';
  ctx.toggleLiveBass();
  ctx.toggleLiveBass();
  slider.value = '0';
  ctx.liveIndex = 0;
  ctx.toggleLiveBass();
  assert.deepEqual(levels, [0, 0, 85, 62]);
});

test('Selecting a setlist entry cancels the queued transition and opens the exact slot paused', async () => {
  const slots = [];
  let cancelled = 0;
  const ctx = harness(section('async function selectLiveSlot(', 'function initLiveSetlistWidget('), {
    view: 'live', liveEntries: [song.id, song.id, 'other'], liveSong: song,
    liveIndex: 0, mixer: { playing: false }, voicePlaying: false, $: () => ({}),
    cancelLiveTransition() { cancelled++; }, setLiveQueue() {}, playButton() {},
    async loadLiveSong() { slots.push(ctx.liveIndex); }
  });
  await ctx.selectLiveSlot(9);
  await ctx.selectLiveSlot(1);
  await ctx.selectLiveSlot(1);
  assert.equal(cancelled, 2);
  assert.deepEqual(slots, [1]);
});

test('Leaving B during preparation cannot overwrite a later song', async () => {
  const status = {};
  let send, swaps = 0;
  const ctx = harness(section('function cancelLiveTempo(', 'function updateLiveTools('), {
    liveTempoPending: null, liveTempoBySlot: new Map(),
    view: 'live', liveTransition: null, liveSong: song, liveIndex: 0,
    liveEntries: [song.id, 'next'], liveSettings: [{ base: true }], mixer: {},
    $: () => status, AbortController, data: { capabilities: { tempoLive: true } },
    updateLiveTools() {}, stopMixer() { swaps++; },
    requestTempoStems: () => new Promise(resolve => { send = resolve; })
  });
  const preparing = ctx.switchLiveTempo('b', 120);
  ctx.cancelLiveTempo();
  ctx.liveIndex = 1;
  send(fixed);
  await preparing;
  assert.equal(swaps, 0);
  assert.equal(ctx.liveTempoBySlot.size, 0);
  assert.equal(status.textContent, '');
});

test('Launching LIVE from a song uses a temporary list, respects Original/A/B and does not change saved levels', async () => {
  const saved = { id: 'list', title: 'Rehearsal', songIds: ['one', song.id], settings: [
    { base: true }, { base: false, speed: .85, levels: { bass: 36 }, click: { volume: 0, enabled: true } }
  ] };
  const ctx = harness(section('function defaultLevels(', 'function replacementLevels(')
    + section('async function openLiveForSong(', '// B is a different set'), {
    data: {}, view: 'live', liveTempoBySlot: new Map(), liveBassLevels: new Map(),
    currentSetlist: () => saved, songById: () => song,
    async navigate(view, request) { assert.equal(view, 'live'); await ctx.openLive(request.list, request); },
    cancelLiveTempo() {}, cancelLiveTransition() {}, $: () => ({}), loadLiveSong() {},
    switchLiveTempo(mode, target) { assert.equal(mode, 'b'); assert.equal(target, 114); ctx.target = target; }
  });
  const snapshot = JSON.stringify(saved);
  for (const mode of ['original','a','b']) {
    await ctx.openLiveForSong(song.id, mode, 114);
    assert.ok(ctx.livePreviewList.livePreview);
    assert.equal(ctx.liveIndex, 1);
    const setting = ctx.liveSettings[1];
    assert.equal(setting.speed, 1);
    assert.equal(setting.base, true);
    assert.equal(setting.click.enabled, mode !== 'original');
    assert.equal(setting.click.volume, mode === 'original' ? 0 : 35);
    assert.equal(setting.levels.bass, 36);
    assert.equal(ctx.target, mode === 'b' ? 114 : undefined);
    setting.levels.bass = 0;
    assert.equal(JSON.stringify(saved), snapshot);
  }
  await ctx.openLiveForSong('other', 'a');
  assert.equal(ctx.liveIndex, 0);
  assert.deepEqual([...ctx.liveEntries], ['other']);
});

test('Switching transports during playback resumes at the same musical instant with bass still muted', async () => {
  const status = {}, seeks = [], starts = [];
  const ctx = harness(section('function cancelLiveTempo(', 'function updateLiveTools('), {
    view: 'live', liveTempoPending: null, liveTempoBySlot: new Map(), liveTransition: null,
    liveSong: song, liveIndex: 0, liveEntries: [song.id],
    liveSettings: [{ base: true, speed: .8, levels: { bass: 0 }, click: { enabled: true, volume: 45 } }],
    mixer: { playing: true, engine: { currentPosition: () => 3 } }, $: () => status,
    AbortController, data: { capabilities: { tempoLive: true } },
    updateLiveTools() {}, playButton() {}, requestTempoStems: async () => fixed, renderLive() {},
    stopMixer() { ctx.mixer = null; },
    primeLiveAudio() {
      const current = ctx.liveTempoBySlot.get(0);
      ctx.mixer = {
        engine: { currentPosition: () => current ? 4 : 3 }, speed: current ? 1 : .8,
        async seek(value) { seeks.push(value); }
      };
    },
    playLiveMixer() { starts.push(ctx.liveSettings[0].levels.bass); ctx.mixer.playing = true; }
  });
  await ctx.switchLiveTempo('b', 120);
  assert.equal(ctx.liveTempoBySlot.get(0), fixed);
  assert.equal(ctx.liveTempoPending, null);
  await ctx.switchLiveTempo('a');
  assert.deepEqual(seeks, [4, 3 / .8]);
  assert.deepEqual(starts, [0, 0]);
  assert.equal(ctx.liveTempoBySlot.size, 0);
  assert.equal(status.textContent, '');
});

test('Click B remains locked through a long unmeasured instrumental ending', () => {
  const hits = [];
  const ctx = harness('class Mixer {' + section('  scheduleClickTrain(clock,position,end){', '  setClick(click){') + '}\nthis.player=new Mixer();');
  const player = ctx.player;
  const gate = { gain: { setValueCurveAtTime(curve, start) { hits.push(start); } }, connect() {} };
  const source = { connect() {}, start() {}, stop() {} };
  const context = { currentTime: 0, createGain: () => gate, createBufferSource: () => source };
  const config = ctx.fixedLiveClick({ enabled: true, volume: 52, continuous: true }, fixed);
  Object.assign(player, { context, fixed, click: config, beatMap: fixed.beats, playing: true, stopClickTrain() {} });
  player.scheduleClickTrain({ anchorTime: 0, anchorPosition: 0, rate: 1 }, 0, 329);
  assert.equal(hits.length, 658);
  assert.equal(hits.at(-1), 328.7);
  for (let i=1;i<hits.length;i++) assert.ok(Math.abs(hits[i]-hits[i-1]-.5)<1e-10);
});

test('A long instrumental tail replaces the final highlight without adding lyrics to the song', () => {
  const shown = [];
  const ctx = harness(section('function updateLyrics(time,transport)', 'async function findSong('), {
    activeLyric: -1, liveSettings: [{ base: true }], liveIndex: 0, liveSong: { duration:329 },
    lrcLines: [{ time: 20.09 }, { time: 226.81 }], clearTimeout() {},
    highlightLyricLine(line,pause) { shown.push(pause || line); }
  });
  const transport = { fixed: { inputTimes: [0, 329], outputTimes: [0, 300] }, speed: 1, playing: false };
  for (const time of [226.82, 234.8, 234.82, 318, 230, 100]) ctx.updateLyrics(time * 300 / 329, transport);
  assert.deepEqual(shown, [1, 1, 'Coda strumentale', 'Coda strumentale', 1, 0]);
  assert.equal(ctx.lrcLines.length, 2);
});

test('A cold B preparation reports individual stems and clears its polling timer', async () => {
  const status = {};
  let send, timer;
  const ctx = harness(section('async function requestTempoStems(', 'function cancelLiveTempo('), {
    $: () => status, AbortController, beatMapUrl: () => '/api/beat-map', validatePreparedBeatMap: response => response.map,
    setTimeout(fn) { timer = fn; return fn; }, clearTimeout(fn) { assert.equal(fn, timer); timer = null; },
    api(path, options) {
      if(path === '/api/beat-map')return { status: 'ready', map: { bpm: 120.3 } };
      if(path === '/api/tempo-live'){
        assert.equal(JSON.parse(options.body).bpm,120);
        return new Promise(resolve => { send = resolve; });
      }
      assert.equal(path, '/api/tempo-live/status?songId=song&bpm=120');
      return { status: 'preparing', total: 2, completed: 1, track: 'drums' };
    }
  });
  const pending = ctx.requestTempoStems({ ...song, tracks: [song.tracks[0], { id: 'drums', label: 'Drums' }] }, null, new AbortController().signal);
  await new Promise(resolve => setImmediate(resolve));
  await timer();
  assert.match(status.textContent, /1 \/ 2 · Drums/);
  send(fixed);
  await pending;
  assert.equal(timer, null);
});

test('Empty LRC markers clear lines, reveal the long interlude and restore the next line', () => {
  const cues=[];
  const ctx=harness(section('function parseLrc(','function renderLyricsPanel(')
    +section('function updateLyrics(time,transport)','async function findSong('),{
      activeLyric:-1,liveSettings:[{base:true}],liveIndex:0,liveSong:{duration:329},
      clearTimeout(){}, highlightLyricLine(line,pause){cues.push([line,pause]);}
  });
  ctx.lrcLines=ctx.parseLrc('[00:54.63]A\n[01:00.24]\n[01:04.78]B\n[02:47.56]\n[03:43.12]C\n[03:51.78]');
  assert.equal(ctx.lrcLines.length,3);
  assert.equal(ctx.lrcLines[0].until,60.24);
  for(const time of [55,61,65,167.56,223.14,232,220])ctx.updateLyrics(time,{speed:1,playing:false});
  assert.deepEqual(cues,[[0,null],[0,''],[1,null],[1,'Interludio'],[2,null],[2,'Coda strumentale'],[1,'Interludio']]);
});

test('LIVE B refuses unsupported track counts before any stem is rendered', async () => {
  const status = {};
  let attempted = false;
  const ctx = harness(section('function cancelLiveTempo(', 'function updateLiveTools('), {
    view: 'live', liveTempoPending: null, liveTempoBySlot: new Map(), liveTransition: null,
    liveSong: { ...song, tracks: Array.from({length:13},(_,i)=>({id:String(i)})) },
    liveIndex: 0, liveEntries: [song.id], liveSettings: [{base:true}], mixer: {},
    $: () => status, requestTempoStems() { attempted = true; }
  });
  await ctx.switchLiveTempo('b', 120);
  assert.match(status.textContent,/12 tracce/);
  assert.equal(attempted, false);
});

test('Editing fixed BPM does not start a batch until Enter or the B button, Escape discards the change', () => {
  const calls = [];
  const field = { value:'121', valueAsNumber:121, dataset:{}, reportValidity: () => true };
  const button = { classList: { toggle() {} } };
  const controls = { '#live-mode-b':button, '#live-fixed-bpm':field, '#live-tempo-status':{} };
  const ctx=harness(section('function paintLiveTempoTarget()', "$('#live-tempo-cancel').onclick=discardLiveTempoTarget;"), {
    $: key => controls[key] ?? {}, liveTempoPending:null,liveIndex:0, liveTempoBySlot:new Map([[0,fixed]]),
    switchLiveTempo(...args){calls.push(args)},cancelLiveTempo(){},updateLiveTools(){ctx.paintLiveTempoTarget()}
  });
  const event={target:field,preventDefault(){},stopPropagation(){}};
  field.oninput(event);
  assert.equal(button.textContent,'B · Applica');
  assert.equal(calls.length,0);
  assert.equal(field.onchange,undefined);
  field.onkeydown({...event,key:'Escape'});
  assert.equal(field.value,'120');
  assert.equal(button.textContent,'B · Tempo fisso');
  assert.equal(calls.length,0);
  field.value='121';
  field.oninput(event);
  field.onkeydown({...event,key:'Enter'});
  button.onclick();
  assert.deepEqual(calls,[['b',121],['b',121]]);
});
