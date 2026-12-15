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
test('Only the logo links straight to voluntary contributions outside LIVE', () => {
  const page = read('index.html');
  assert.match(page, /<a id="vf-credits"[^>]+href="https:\/\/htnzlab\.it\/voicefollowing\/contributo"[^>]+><svg /);
  assert.doesNotMatch(page+read('app.js'), /vf-about|vf-donate|vf-terms/);
  assert.match(read('app.js'), /#vf-credits'\)\.hidden=view==='live'/);
  assert.match(read('credits.css'), /\.live-mode #vf-credits/);
  assert.match(read('Manuale.html'), /VoiceFollowing-Community/);
});
