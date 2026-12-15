const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const read = file => fs.readFileSync(__dirname+'/'+file,'utf8');
test('No registration, activation or delayed support notice', () => {
  for (const file of ['app.js','index.html','model-download.css','credits.css']) {
    assert.doesNotMatch(read(file), /registration-dialog|support-reminder|vf-support-session|open-registration|api\/registration|scheduleRegistration/);
  }
  assert.ok(!('registration' in JSON.parse(read('portable.json'))));
  assert.match(read('app.js'), /window\.vfRequestClose=\(\)=>true/);
});
test('Credits are voluntary and closed in LIVE', () => {
  assert.match(read('app.js'), /if\(view!=='live'\)\$\('#vf-about'\)\.showModal/);
  assert.match(read('app.js'), /if\(view==='live' && .*vf-about.*close/);
  assert.match(read('index.html'), /VoiceFollowing-Community/);
  assert.match(read('index.html'), /Daniele Nencini/);
});
