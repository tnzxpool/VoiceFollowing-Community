const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm');
const s=require('node:fs').readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const ctx={esc:v=>v.replaceAll('<','&lt;')};
for(const [a,b] of [['function vfVerse(','function renderChordPreview('],['function parseLrc(','function renderLyricsPanel('],['function vfChart(','const vfCharts=']])
 vm.runInNewContext(s.slice(s.indexOf(a),s.indexOf(b,s.indexOf(a))),ctx);
const time={lrc:'[00:02.00]Canto con te\n[00:08.00]Vieni qui',wordStartsMs:[[2000,2400,5200],[8000,8900]],duration:11};
const text='{title: Prova}\nCanto con te\nVieni qui';
const grid={beats:Array.from({length:24},(_,i)=>i/2),bpm:120};
const chord=(start,label,end=start+.45)=>({start,label,end});
test('irregular word starts, multiple changes, intro and no index drift',()=>{
 const r=ctx.vfChart(text,[chord(0,'G'),chord(2,'C'),chord(2.42,'Am'),chord(5,'F'),chord(5.5,'G7'),chord(8.9,'Dm')],time,grid);
 assert.equal(r.text,'{title: Prova}\n| [G] / / / |\n[C]Canto [Am]con [F][G7]te\nVieni [Dm]qui');
 assert.equal(r.estimated,false);
 const html=ctx.vfLiveVerses(r.text,['Canto con te','Vieni qui']);
 assert.match(html,/vf-rest.*data-line="0".*data-line="1"/);
 assert.equal(ctx.vfChart(r.text,[chord(0,'A')],time,grid).text,r.text);
});
test('LRC alone permits estimates only within the right lyric line',()=>{
 const r=ctx.vfChart(text,[chord(2,'A'),chord(8,'F')],{...time,wordStartsMs:null},grid);
 assert.ok(r.estimated);assert.match(r.text,/\[A\]Canto con te\n\[F\]Vieni qui/);
});
test('instrumental meter and sustained notes',()=>{
 const r=ctx.vfChart('',[chord(0,'C',1.5),chord(1.5,'G',3)],{},grid,3);
 assert.equal(r.text.trim(),'| [C] / / | [G] / / |');
 assert.match(ctx.vfLiveVerses(r.text,[]),/vf-measure/);
});
test('unmatched text, no lyrics or manual chords are never overwritten',()=>{
 const r=ctx.vfChart(text,[chord(0,'Am')],{lrc:'[00:01.00]Other words'},grid);
 assert.equal(r.text,text);assert.ok(r.waiting);assert.ok(r.estimated);
 assert.equal(ctx.vfChart('[G]Ciao',[chord(1,'F')],{},grid).text,'[G]Ciao');
 assert.equal(ctx.vfChart(text,[chord(0,'<img>')],time,grid).text,text);
});
test('dynamic beat map, start phase, escapes, silence',()=>{
 const r=ctx.vfChart('',[chord(.5,'G7'),chord(4.5,'Am')],{},{beats:[0,.5,1.3,2,3,4.5,6]},4,1);
 assert.equal(r.text.trim(),'| [G7] / / / | [Am] / / / |');
 assert.ok(!ctx.vfVerse('| [<img>] / |').includes('<img>'));
});

test('plain text pasted after bars is queued, typed chord edits remain manual',()=>{
 const env={hasLyricsContent:s=>/[a-z]/i.test(s)};
 vm.runInNewContext(s.slice(s.indexOf('function vfVerse('),s.indexOf('function renderChordPreview('))+
   s.slice(s.indexOf('const vfCharts='),s.indexOf('function vfQueuePosition('))+';this.charts=vfCharts',env);
 const bars='| [C] / / / |',id='track';
 env.charts.set(id,{text:bars,base:''});
 env.vfEdits(id,bars,bars+'\nNuovo testo');
 assert.equal(env.charts.get(id).base,'Nuovo testo');
 assert.ok(env.charts.get(id).pending);
 env.vfEdits(id,bars+'\nNuovo testo','[G]Nuovo testo');
 assert.ok(!env.charts.has(id));
});
test('a late change during a rest never jumps to a distant next verse',()=>{
 const result=ctx.vfChart('Qui\nLà',[chord(5,'G')],{lrc:'[00:00.00]Qui\n[00:08.00]Là'},grid);
 assert.match(result.text,/Qui\n\|.*\[G\].*\|\nLà/);
});

test('a late chord during a held vowel stays on the sounding word',()=>{
 const r=ctx.vfChart('Qui resto',[chord(2.7,'F'),chord(3.9,'Am')],{lrc:'[00:00.00]Qui resto',wordStartsMs:[[0,4000]],duration:6},grid);
 assert.equal(r.text,'[F]Qui [Am]resto');
});
