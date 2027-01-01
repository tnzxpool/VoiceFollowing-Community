const assert = require('node:assert/strict');
const fs = require('node:fs');
const {test} = require('node:test');
const vm = require('node:vm');
const source = fs.readFileSync(require.resolve('./app.js'),'utf8');
function section(from,to){
  const start=source.indexOf(from),end=source.indexOf(to,start+1);
  assert.ok(start>=0&&end>start);
  return source.slice(start,end);
}

function queues(){
  const nodes={'#save-state':{dataset:{}}},events=[];
  const old={id:'a',title:'Venerdì',songIds:['uno'],settings:[{key:2}]};
  const second={id:'b',title:'Sabato',songIds:['due'],settings:[{key:-1}]};
  const ctx=vm.createContext({
    $:id=>nodes[id],data:{setlists:[old,second],selectedSetlist:'a'},
    selectedId:'a',tr:s=>s,view:'songs',saveQueue:Promise.resolve(),saveTimer:null,
    currentSetlist:()=>old,allSettings:x=>x.settings||[],defaultLevels:()=>({bass:75}),
    clearTimeout,showToast:message=>events.push(message),
    api:async(url,{body})=>{
      assert.equal(url,'/api/setlists');
      const list=JSON.parse(body);
      return {...list,id:list.id||'new'};
    },
  });
  vm.runInContext(section('async function saveSetlist(list','function changeSetlist('),ctx);
  return {ctx,nodes,events};
}
test('from Songs a chosen setlist receives one new occurrence without losing individual settings',async()=>{
  const {ctx,events}=queues();
  const original=JSON.stringify(ctx.data.setlists[0]);
  await ctx.addSong('tre','b');
  assert.equal(JSON.stringify(ctx.data.setlists[0]),original);
  assert.deepEqual(ctx.data.setlists[1].songIds,['due','tre']);
  assert.equal(ctx.data.setlists[1].settings[0].key,-1);
  assert.equal(ctx.data.setlists[1].settings[1].levels.bass,75);
  assert.equal(ctx.selectedId,'b');
  assert.match(events[0],/Sabato/);
});
test('a failed setlist write never reports success or changes selection and a retry is possible',async()=>{
  const {ctx,nodes,events}=queues();
  const original=JSON.stringify(ctx.data),api=ctx.api;
  ctx.api=async()=>{throw new Error('test failure')};
  await assert.rejects(ctx.addSong('tre','b'),/test failure/);
  assert.equal(JSON.stringify(ctx.data),original);
  assert.equal(ctx.selectedId,'a');
  assert.equal(nodes['#save-state'].dataset.state,'unsaved');
  assert.equal(events.length,0);
  ctx.api=api;
  await ctx.addSong('tre','b');
  assert.equal(nodes['#save-state'].dataset.state,'saved');
  assert.equal(events.length,1);
});
test('a missing destination cannot silently create a list, a new name saves the first song atomically',async()=>{
  const {ctx,events}=queues();
  await assert.rejects(ctx.addSong('tre','eliminata'),/Seleziona/);
  assert.equal(events.length,0);
  await ctx.addSong('tre','','Anteprima');
  assert.equal(ctx.data.setlists.length,3);
  assert.equal(ctx.data.setlists[2].title,'Anteprima');
  assert.deepEqual(ctx.data.setlists[2].songIds,['tre']);
});

test('the file title follows the selected filename until edited, then stays untouched',()=>{
  const nodes={'#mp3-title':{value:'',dataset:{}},'#mp3-file':{files:[{name:'Prima_prova.MP4'}]},
    '#mp3-status':{classList:{contains:()=>false}}};
  const ctx=vm.createContext({$:id=>nodes[id],renderMp3Availability:()=>{}});
  vm.runInContext(section('function chooseLocalSong()', 'async function uploadMp3()'),ctx);
  ctx.chooseLocalSong();
  const title=nodes['#mp3-title'];
  assert.equal(title.value,'Prima prova');
  nodes['#mp3-file'].files[0].name='Seconda.webm';
  ctx.chooseLocalSong();
  assert.equal(title.value,'Seconda');
  title.value='Mia modifica';
  nodes['#mp3-file'].files[0].name='Di_nuovo.mp3';
  ctx.chooseLocalSong();
  assert.equal(title.value,'Mia modifica');
});
