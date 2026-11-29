const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');
const exportsObject = {};
vm.runInNewContext(ts.transpileModule(fs.readFileSync(path.join(__dirname,'../shared/data/subtitles.ts'),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2020}}).outputText,{exports:exportsObject});
const {mergeSubtitleLanguage:merge,serializeSubtitleCues:serialize,parseSubtitleCues:parse}=exportsObject;
const cue=(start,end,text)=>({id:String(start),start,end,text});
test('Chinese import preserves English and replaces previous Chinese',()=>{
 const result=merge([cue(0,3,'Hello\n旧翻译')],[cue(0,3,'你好')],'zh');
 assert.equal(result[0].text,'Hello\n你好'); assert.equal(result[0].start,0);assert.equal(result[0].end,3);
});
test('English import preserves existing Chinese',()=>{
 assert.equal(merge([cue(0,2,'你好')],[cue(0,2,'Hello')],'en')[0].text,'Hello\n你好');
});
test('different cue boundaries align by time rather than line number and retain unmatched text',()=>{
 const result=merge([cue(0,4,'Hello'),cue(5,7,'Bye')],[cue(1,2,'你好'),cue(2,4,'您好')],'zh');
 assert.equal(result.map(c=>`${c.start}-${c.end}:${c.text}`).join('|'),'0-1:Hello|1-2:Hello\n你好|2-4:Hello\n您好|5-7:Bye');
});
test('wrong language and invalid timestamps reject without modifying existing cues',()=>{
 const base=[cue(0,2,'Hello')];
 assert.throws(()=>merge(base,[cue(0,2,'World')],'zh'),/没有可用/);
 assert.throws(()=>merge(base,[cue(2,1,'你好')],'zh'),/没有可用/);
 assert.equal(base[0].text,'Hello');
});
test('merged subtitles round trip to SRT preserving millisecond timestamps',()=>{
 const merged=merge([cue(1.125,3.999,'Hello')],[cue(1.125,3.999,'你好')],'zh');
 const parsed=parse(serialize(merged));assert.equal(parsed[0].text,'Hello\n你好');assert.equal(parsed[0].start,1.125);assert.equal(parsed[0].end,3.999);
});

test('wrapped Spanish stays translation across save, reload and English replacement', () => {
 const spanish = 'Primera línea\nsegunda línea';
 const original = 'Wrapped English\ncontinues here';
 const merged = merge([cue(0, 3, original)], [cue(1, 4, spanish)], 'es');
 const reloaded = parse(serialize(merged));
 assert.equal(reloaded[1].text, `${original}\n${spanish}`);
 assert.equal(exportsObject.cueLanguages(reloaded[0]).translation, '');
 assert.equal(exportsObject.cueLanguages(reloaded[2]).english, '');
 const replaced = merge(reloaded, [cue(0, 4, 'New source')], 'en');
 assert.equal(replaced.map(c => c.text).join('|'), `New source|New source\n${spanish}`);
});

test('explicit bilingual imports retain wrapped source and translation', () => {
 const spanish = merge([], [cue(0, 2, 'First line\nsecond line\n---\nPrimera línea\nsegunda línea')], 'es', 'bilingual');
 assert.equal(exportsObject.cueLanguages(spanish[0]).english, 'First line\nsecond line');
 assert.equal(exportsObject.cueLanguages(spanish[0]).translation, 'Primera línea\nsegunda línea');
 const chinese = merge([], [cue(0, 2, 'First line\nsecond line\n第一行\n第二行')], 'zh', 'bilingual');
 assert.equal(exportsObject.cueLanguages(chinese[0]).english, 'First line\nsecond line');
 assert.equal(exportsObject.cueLanguages(chinese[0]).translation, '第一行\n第二行');
});

test('replacement never treats old Chinese or wrapped English as Spanish', () => {
 assert.equal(merge([cue(0, 2, '旧中文\n第二行')], [cue(0, 2, 'Nuevo texto')], 'es')[0].text, 'Nuevo texto');
 const english = [cue(0, 2, 'I saw a café\nand went home')];
 assert.equal(exportsObject.subtitleTrackStatus(english, 'es').hasTranslation, false);
});
