const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm');
const s=require('node:fs').readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const ctx={esc:v=>v.replaceAll('<','&lt;')};
vm.runInNewContext(s.slice(s.indexOf('function vfVerse('),s.indexOf('function renderChordPreview(')),ctx);
test('multiple changes below one word and safe labels',()=>{
 const html=ctx.vfVerse('[Am]Ritorne[F]rò [G]da te [<img>]');
 assert.match(html,/vf-text-row.*Ritorne.*rò.*vf-chord-row.*<b>Am.*<b>F/);assert.ok(!html.includes('<img>'));
});
test('instrumental bars do not shift highlighted lines',()=>{
 const html=ctx.vfLiveVerses('{title:Test}\n[Am]Uno\n[F][G]\n[C]Due',['Uno','Due']);
 assert.match(html,/data-line="0".*vf-rest.*data-line="1"/);
 assert.equal(ctx.vfLiveVerses('[C]Uno',['Due']),null);
});

test('spaces after standalone chord labels do not shift words',()=>{
 const html=ctx.vfVerse('[C] Uno [G] due');
 assert.match(html,/data-group="0">Uno.*data-group="1">due.*vf-chord-row.*<b>C.*<b>G/);
});
