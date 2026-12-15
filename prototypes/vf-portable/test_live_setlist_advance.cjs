const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, 'app.js'), 'utf8');
const transport = source.slice(source.indexOf('function cancelLiveTransition()'), source.indexOf('function parseLrc('));

function liveTest(songs, transitionSeconds = 3) {
  const starts = [];
  const notices = [];
  const status = {};
  const button = {};
  let wake;
  const context = {
    view: 'live',
    liveTransition: null,
    liveWidgetLayout: { transitionSeconds },
    liveIndex: 0,
    liveEntries: songs,
    liveSong: songs[0],
    liveSettings: songs.map(song => ({ base: song.base !== false })),
    $: selector => selector === '#live-play' ? button : status,
    playButton: playing => { button.playing = playing; button.disabled = false; },
    tr: key => key,
    showToast: notice => notices.push(notice),
    setTimeout: (callback, ms) => { wake = callback; context.delay = ms; return callback; },
    clearTimeout: callback => { if (wake === callback) wake = null; },
    loadLiveSong: async () => {
      const song = songs[context.liveIndex];
      context.liveSong = song.detailFailed ? null : song;
      context.mixer = song.available === false || song.base === false || song.decodeFailed || song.detailFailed ? null : makeMixer(song);
      if (song.detailFailed) throw new Error('Cannot open song details');
    },
  };
  function makeMixer(song) {
    return { async play() { if (song.playFailed) throw new Error('Cannot start audio'); this.playing = true; starts.push(song.title); } };
  }
  context.mixer = makeMixer(songs[0]);
  vm.createContext(context);
  vm.runInContext(transport, context);
  return { context, starts, notices, status, button, elapse: () => wake?.() };
}

test('natural ends continue through the ordered setlist with a three-second gap', async () => {
  const { context, starts, status, button, elapse } = liveTest([{ title: 'One' }, { title: 'Two' }, { title: 'Three' }]);
  for (const expected of ['Two', 'Three']) {
    const advance = context.advanceLiveSetlist(context.mixer);
    await Promise.resolve();
    assert.equal(context.delay, 3000);
    assert.equal(button.playing, true);
    assert.notEqual(starts.at(-1), expected);
    elapse();
    await advance;
    assert.equal(starts.at(-1), expected);
  }
  await context.advanceLiveSetlist(context.mixer);
  assert.deepEqual(starts, ['Two', 'Three']);
  assert.equal(button.playing, false);
  assert.equal(status.textContent, 'Fine scaletta');
});

test('pausing during a custom gap keeps the next song ready for manual start', async () => {
  const { context, starts, elapse } = liveTest([{ title: 'One' }, { title: 'Two' }], 8);
  const advance = context.advanceLiveSetlist(context.mixer);
  assert.equal(context.delay, 8000);
  context.cancelLiveTransition();
  elapse();
  await advance;
  assert.deepEqual(starts, []);
  await context.playLiveMixer();
  assert.deepEqual(starts, ['Two']);
});

test('uses a zero-second gap and skips missing audio without starting the mic', async () => {
  const { context, starts, notices, elapse } = liveTest([
    { title: 'One' }, { title: 'Missing', available: false }, { title: 'Voice only', base: false }, { title: 'Four' },
  ], 0);
  const advance = context.advanceLiveSetlist(context.mixer);
  assert.equal(context.delay, 0);
  elapse();
  await advance;
  assert.equal(context.liveIndex, 2);
  assert.equal(notices.length, 1);
  assert.deepEqual(starts, []);
});

test('skips unreadable and unstartable songs without changing the saved order', async () => {
  const songs = [
    { title: 'One' }, { title: 'Missing details', detailFailed: true },
    { title: 'Broken file', decodeFailed: true }, { title: 'Failed to play', playFailed: true },
    { title: 'Next song' },
  ];
  const { context, starts, notices, elapse } = liveTest(songs);
  const advance = context.advanceLiveSetlist(context.mixer);
  elapse();
  await advance;
  assert.deepEqual(starts, ['Next song']);
  assert.equal(notices.length, 3);
  assert.deepEqual(context.liveEntries, songs);
});

test('closing a failed result leaves its warning visible in the setlist', () => {
  const notices = source.slice(source.indexOf('const jobHistoryKey='), source.indexOf('function defaultLevels('));
  const jobs = [{ id: 'failed-job', status: 'failed', pendingIds: ['p_missing'] }, { id: 'active', status: 'running' }];
  const context = {
    data: { jobs }, songById: () => undefined,
    localStorage: { getItem: () => null, setItem: () => {} },
  };
  vm.createContext(context);
  vm.runInContext(notices, context);
  context.dismissJobResult('failed-job');
  context.dismissJobResult('active');
  assert.equal(context.visibleJobs().length, 1);
  assert.equal(context.visibleJobs()[0].id, 'active');
  assert.match(context.setlistAudioIssue('p_missing'), /non ha indicato la causa/);
  jobs[0].message = 'Memoria insufficiente';
  assert.equal(context.setlistAudioIssue('p_missing'), jobs[0].message);
  assert.equal(jobs.length, 2);
});
