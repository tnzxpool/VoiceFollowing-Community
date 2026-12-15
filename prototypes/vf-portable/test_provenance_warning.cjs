const test=require('node:test');const assert=require('node:assert/strict');const fs=require('node:fs');const vm=require('node:vm');
const js=fs.readFileSync(require('node:path').join(__dirname,'app.js'),'utf8');
const source=js.slice(js.indexOf('function provenanceWarning(song){'),js.indexOf('function pendingIds('));
const context={tr:x=>x};vm.createContext(context);vm.runInContext(source,context);
test('warning only where the backend declares conflict or unverified provenance',()=>{
  assert.match(context.provenanceWarning({provenanceStatus:'conflict'}),/sorgente diversa/);
  assert.match(context.provenanceWarning({provenanceStatus:'unverified'}),/non è verificabile/);
  for(const value of ['verified','none','unknown',undefined])assert.equal(context.provenanceWarning({provenanceStatus:value}),'');
  assert.equal(context.provenanceWarning(null),'');
});
