const assert = require('node:assert/strict');
const fs = require('node:fs');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(require.resolve('./app.js'), 'utf8');
const beats = Array.from({length: 16}, (_, index) => 0.21 + index * 0.75);
const ready = {status: 'ready', map: {bpm: 80, offset: 0.21, beats}};

function harness(request) {
  const fields = new Map(['#click-bpm', '#click-offset', '#click-beat-status'].map(id => [id, {}]));
  const setting = {click: {enabled: true, auto: true, detected: true, volume: 39, continuous: true}};
  const current = {
    id: 'song-a', sourceDuration: 12, speed: 1.15, abort: new AbortController(),
    setClick(click) { this.click = click; }
  };
  const sandbox = vm.createContext({
    api: request, tr: value => value, $: id => fields.get(id),
    data: {capabilities: {beatMap: true}, library: [{id: 'song-a'}, {id: 'song-b'}]},
    setlistFacts:new Map(), beatPreparationQueue: new Set(), beatPreparationStatus: new Map(),
    vfGate:false,beatPreparationRunning: false, view: 'live', liveIndex: 0, liveSettings: [setting],
    mixer: current, setTimeout: resolve => resolve()
  });
  const methods = vm.runInContext(
    source.slice(source.indexOf('function beatPreparationSongIds'), source.indexOf('function provenanceWarning')) +
    source.slice(source.indexOf('function validatePreparedBeatMap'), source.indexOf('function stopMixer')) +
    '\n({queueBeatPreparation, processBeatPreparation, loadPreparedLiveBeatMap, validatePreparedBeatMap})',
    sandbox
  );
  return {methods, current, fields, sandbox, setting};
}

test('LIVE reads the stored map once with the mixer unchanged', async () => {
  const requests = [];
  const {methods, current, setting, fields} = harness(async (url, options) => {
    requests.push({url, options});
    return ready;
  });
  await Promise.all([methods.loadPreparedLiveBeatMap(current), methods.loadPreparedLiveBeatMap(current)]);
  assert.equal(requests.length, 1);
  assert.equal(requests[0].url, '/api/beat-map?songId=song-a');
  assert.equal(requests[0].options.method, undefined);
  assert.equal(current.beatMap, beats);
  assert.equal(current.click.detected, true);
  assert.equal(setting.click.volume, 39);
  assert.equal(fields.get('#click-beat-status').textContent, '≈ 92 BPM');
});

test('a missing or invalid map keeps manual controls usable and the automatic click silent', async () => {
  for (const result of [{status: 'missing'}, {status: 'ready', map: {...ready.map, beats: beats.slice().reverse()}}]) {
    const {methods, current, fields} = harness(async () => result);
    await methods.loadPreparedLiveBeatMap(current);
    assert.equal(current.beatMap, null);
    assert.equal(current.click.enabled, true);
    assert.equal(current.click.detected, false);
    assert.equal(fields.get('#click-beat-status').textContent, 'Preparazione click');
  }
});

test('an in-flight result cannot replace a timing adjustment the user just entered', async () => {
  let release;
  const {methods, current, setting} = harness(() => new Promise(resolve => { release = resolve; }));
  const pending = methods.loadPreparedLiveBeatMap(current);
  setting.click = {...setting.click, auto: false, bpm: 101, offset: 0.3};
  release(ready);
  await pending;
  assert.equal(current.beatMap, undefined);
  assert.equal(setting.click.bpm, 101);
  assert.equal(setting.click.offset, 0.3);
});

test('preparation defers in LIVE and retries only while the server is busy', async () => {
  const requests = [];
  const responses = [{status:'pending',busy:true},{status:'pending'},ready,{status:'unavailable'}];
  const {methods, sandbox} = harness(async (url, options) => {
    requests.push([url,options?.body]);
    return responses.shift();
  });
  methods.queueBeatPreparation(['song-a','p_missing','song-a','song-b']);
  assert.equal(requests.length,0);
  sandbox.view='songs';
  await methods.processBeatPreparation();
  assert.deepEqual(requests.map(([url,body])=>[url,body&&JSON.parse(body).songId]), [
    ['/api/beat-map','song-a'], ['/api/beat-map','song-a'],
    ['/api/beat-map?songId=song-a',undefined], ['/api/beat-map','song-b']
  ]);
  assert.equal(sandbox.beatPreparationStatus.get('song-a'),'ready');
  assert.equal(sandbox.beatPreparationStatus.get('song-b'),'unavailable');
  assert.equal(sandbox.beatPreparationQueue.size,0);
});

test('prepared click labels are present in every runtime locale and MP3 rows stay aligned', () => {
  const source = fs.readFileSync(require.resolve('./i18n.js'),'utf8');
  const resources = vm.runInNewContext(source.slice(0,source.indexOf('  const languageSelect = document.querySelector'))+'return resources;})();');
  assert.equal(Object.keys(resources).length,30);
  for(const {translation} of Object.values(resources)) {
    for(const label of ['Prepara il click','Preparazione click','Click pronto','Click non disponibile',
      'Prepara il click in Scalette','Usa la mappa del brano','Riproduzione']) {
      assert.equal(typeof translation[label],'string',label);
      assert(translation[label].length>0,label);
    }
  }
  assert.equal(resources.pl.translation['Salva in una sola traccia'],'Zapisz jako jedną ścieżkę');
  assert.equal(resources.pl.translation['Scegli un MP3 e scrivi artista e titolo'],'Wybierz MP3 i wprowadź wykonawcę i tytuł');
});

test('turning Click on during LIVE prepares a missing map without a setlist command',async()=>{
  const results=[{status:'missing'},{status:'pending'},ready,ready],requests=[];
  const {methods,current}=harness(async(url,options)=>{
    requests.push([url,options?.method||'GET']); return results.shift();
  });
  await methods.loadPreparedLiveBeatMap(current,true);
  await current.mapPreparation;
  assert.equal(current.beatMap,beats);
  assert.equal(current.click.detected,true);
  assert.deepEqual(requests.map(r=>r[1]),['GET','POST','GET','GET']);
});