import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const directory = await mkdtemp(path.join(tmpdir(), "paideia-subtitle-arion-"));
const fixture = `
import React from 'react';
import {createRoot} from 'react-dom/client';
import {VttSubtitleEditor} from './src/components/activities/VideoActivity/VttSubtitleEditor';
import {parseVtt, serializeVtt, createInsertedVttCue} from './src/components/activities/VideoActivity/vtt';
import {DesignerActionsPanel} from './src/features/designer-actions/DesignerActionsPanel';
import {createArionConversationSession} from './src/features/designer-actions/arionConversationSession';
import {createTranslator} from './src/i18n';
import './src/styles.css';
const host=document.createElement('div'); document.body.append(host);
const outside=document.createElement('button'); outside.textContent='Outside'; document.body.append(outside);
const result=document.createElement('pre'); result.id='result'; document.body.append(result);
const root=createRoot(host), delay=(ms=30)=>new Promise(resolve=>setTimeout(resolve,ms));
function check(value,label){if(!value)throw Error(label);}
async function until(predicate,label){for(let attempt=0;attempt<80;attempt++){if(predicate())return;await delay();}throw Error(label);}
function change(field,value){Object.getOwnPropertyDescriptor(field instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype,'value').set.call(field,value);field.dispatchEvent(new Event('input',{bubbles:true}));}
const track='WEBVTT\\n\\n00:00:05.000 --> 00:00:07.000\\nOriginal A\\n\\n00:00:10.000 --> 00:00:12.000\\nOriginal B\\n';
const insertButtons=()=>[...host.querySelectorAll('button')].filter(button=>button.getAttribute('aria-label')?.startsWith('Ajouter un segment'));
const cards=()=>[...host.querySelectorAll('article')];
async function run(){
  const original=parseVtt(track).cues;
  const contiguous=[original[0],{...original[1],start:original[0].end}];
  const noGap=createInsertedVttCue(contiguous,1);
  check(noGap.start===''&&noGap.end==='', 'No invented overlap when no gap exists');
  const atEnd=createInsertedVttCue(original,2,12500);
  check(atEnd.start==='00:00:12.000'&&atEnd.end==='00:00:12.500','Media end caps suggested interval');
  check(createInsertedVttCue(original,1).id!==createInsertedVttCue(original,1).id,'Rapid insertion IDs are unique');
  let saved='',closed=0;
  const props={fileName:'review.vtt',videoSrc:null,spellcheckLanguage:'fr',onClose:()=>closed++,onSave:async file=>{saved=await file.text();}};
  root.render(<VttSubtitleEditor {...props} initialVttContent={track}/>); await delay();
  check(insertButtons().length===3,'Plus controls at both ends and between cues');
  const plusWidth=insertButtons()[0].getBoundingClientRect().width;
  check(plusWidth>0&&plusWidth<=32,'Insertion control stays visible and small');
  insertButtons()[1].click(); await delay();
  check(cards().length===3,'Middle insertion creates exactly one cue');
  let field=cards()[1].querySelector('textarea');
  check(document.activeElement===field,'Inserted text field receives focus');
  check([...cards()[1].querySelectorAll('input')].map(el=>el.value).join('|')==='00:00:07.000|00:00:10.000','Gap is used for new interval');
  change(field,'Manual missing speech'); await delay();
  insertButtons()[0].click(); await delay();
  change(cards()[0].querySelector('textarea'),'Before'); await delay();
  insertButtons().at(-1).click(); await delay();
  change(cards().at(-1).querySelector('textarea'),'After'); await delay();
  check(cards().length===5,'Both end insertions work');
  check(cards().map(card=>card.querySelector('strong').textContent).join('|')==='Segment 1|Segment 2|Segment 3|Segment 4|Segment 5','Cue numbers follow insertion order');
  const save=[...host.querySelectorAll('button')].find(el=>el.textContent==='Enregistrer');
  check(!save.disabled,'Inserted valid intervals can be saved'); save.click(); await until(()=>closed===1,'First subtitle save completed');await delay();
  check(closed===1&&saved,'Save returns an actual subtitle file');
  const reopened=parseVtt(saved);
  check(reopened.cues.map(cue=>cue.text).join('|')==='Before|Original A|Manual missing speech|Original B|After','Saved order and text survive');
  for(const cue of original){const same=reopened.cues.find(item=>item.text===cue.text);check(same.start===cue.start&&same.end===cue.end,'Original timestamps preserved');}
  root.render(<VttSubtitleEditor key="reopened" {...props} initialVttContent={serializeVtt(reopened)}/>); await delay();
  check(cards().length===5,'Reopening displays saved additions');
  const deleteButton=()=>cards()[2].querySelector('button[aria-label^="Supprimer le segment"]');
  const confirmation=()=>host.querySelector('[aria-labelledby="subtitle-delete-title"]');
  deleteButton().click();await delay();check(confirmation(),'Trash opens confirmation');
  check(cards().length===5,'Trash alone does not delete');
  check(document.activeElement.textContent==='Annuler','Cancel receives initial focus');
  [...confirmation().querySelectorAll('button')].find(el=>el.textContent==='Annuler').click();await delay();
  check(!confirmation()&&cards().length===5,'Cancel preserves cue');
  deleteButton().click();await delay();document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await delay();
  check(!confirmation()&&cards().length===5,'Escape cancels without closing editor');
  deleteButton().click();await delay();[...confirmation().querySelectorAll('button')].find(el=>el.textContent==='Supprimer').click();await delay();
  check(cards().length===4&&!confirmation(),'Confirmation deletes only requested cue');
  check(cards().map(card=>card.querySelector('strong').textContent).join('|')==='Segment 1|Segment 2|Segment 3|Segment 4','Deletion renumbers remaining cues');
  const deleteSave=[...host.querySelectorAll('button')].find(el=>el.textContent==='Enregistrer');
  check(!deleteSave.disabled&&!deleteSave.closest('[inert]'),'Editor is enabled after confirmation');
  deleteSave.click();await until(()=>closed===2,'Deletion save completed');await delay();
  let deleted=parseVtt(saved);check(!deleted.cues.some(cue=>cue.text==='Manual missing speech'),'Deletion is saved');
  for(const cue of original){const same=deleted.cues.find(item=>item.text===cue.text);check(same.start===cue.start&&same.end===cue.end,'Deletion preserves other timings');}
  root.render(<VttSubtitleEditor key="deleted" {...props} initialVttContent={saved}/>);await delay();
  check(cards().length===4,'Saved deletion persists after reopening');
  root.render(<VttSubtitleEditor key="restore" {...props} initialVttContent={track}/>);await delay();
  cards()[0].querySelector('button[aria-label^="Supprimer le segment"]').click();await delay();
  [...confirmation().querySelectorAll('button')].find(el=>el.textContent==='Supprimer').click();await delay();
  [...host.querySelectorAll('button')].find(el=>el.textContent==='Restaurer la version chargée').click();await delay();
  check(cards().length===2,'Restore brings deleted cues back');
  for(let index=0;index<2;index++){
    cards()[0].querySelector('button[aria-label^="Supprimer le segment"]').click();await delay();
    [...confirmation().querySelectorAll('button')].find(el=>el.textContent==='Supprimer').click();await delay();
  }
  check(cards().length===0&&insertButtons().length===1,'Deleting last cue keeps insertion available');
  insertButtons()[0].click();await delay();check(cards().length===1,'Can insert after deleting all cues');
  root.render(<VttSubtitleEditor key="no-gap" {...props} initialVttContent={serializeVtt({...parseVtt(track),cues:contiguous})}/>); await delay();
  insertButtons()[1].click(); await delay();
  check([...cards()[1].querySelectorAll('input')].every(el=>el.value===''),'No-gap insertion requests manual timing');
  check([...host.querySelectorAll('button')].find(el=>el.textContent==='Enregistrer').disabled,'Invalid new times cannot be saved');
  const manualTimes=cards()[1].querySelectorAll('input');
  change(manualTimes[0],'00:00:06.000'); change(manualTimes[1],'00:00:06.500'); await delay();
  check(![...host.querySelectorAll('button')].find(el=>el.textContent==='Enregistrer').disabled,'Author can enter valid manual timings');
  check(host.textContent.includes('Certains segments se chevauchent'),'Existing overlap warning remains available');
  root.render(<div/>); await delay();
  const conversation=createArionConversationSession(),submitted=[];
  const noop=()=>{},labels=new Proxy({title:'Arion',inputLabel:'Command'},{get:(target,key)=>target[key]||String(key)});
  root.render(<DesignerActionsPanel open actionsAvailable conversation={conversation} busy={false} labels={labels} preview={null} status="idle" error="" feedback="" question="" questionSlot={null} request="" questionControl={null} fontOptions={[]} imageAccept="image/*" translate={createTranslator('fr')} socialEffect={null} destructivePlan={null} usage={{enabled:false,error:'',suggestions:[],clear:noop,toggle:noop,remove:noop}} onClose={noop} onCancel={noop} onAnalyze={command=>submitted.push(command)} onApply={noop} onImageSelect={noop} onUndo={noop} onExamineDestructiveAction={noop} onConfirmDestructiveAction={noop} onCancelDestructiveAction={noop} onUndoDestructiveAction={noop} onResetConversation={noop}/>); await delay();
  const input=host.querySelector('#designer-actions-input'),list=()=>host.querySelector('[role=listbox]');
  input.focus(); change(input,'modifier'); await delay(); check(list(),'Suggestions open for typing');
  await delay(2100); check(list(),'Suggestions survive the former 1.5-second deadline');
  list().dispatchEvent(new Event('scroll')); await delay(1700); check(list(),'Scrolling does not start a closing timer');
  input.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',bubbles:true,cancelable:true})); await delay();
  check(input.getAttribute('aria-activedescendant'),'Keyboard navigation highlights an option');
  input.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true})); await delay(); check(!list(),'Escape closes suggestions');
  change(input,'modifier la couleur'); await delay(); check(list(),'New input updates and reopens suggestions');
  const option=list().querySelector('[role=option]'),command=option.textContent;
  option.dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true})); await delay();
  check(input.value===command&&!list(),'Mouse selection fills the input and closes suggestions');
  change(input,'modifier'); await delay(); outside.focus(); await delay(); check(!list(),'Clicking away closes suggestions');
  input.focus(); await delay();
  input.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',bubbles:true,cancelable:true})); await delay();
  input.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true})); await delay();
  check(submitted.length===1&&input.value===''&&!list(),'Keyboard submission runs once and closes suggestions');
  root.unmount(); result.textContent='PASS subtitle insertion/deletion, confirmation/cancel, restore, timings, save/reopen; Arion persistence, scroll, mouse, Escape, blur and keyboard submission';
}
run().catch(error=>{result.textContent='FAIL '+error.stack;});
`;
try {
  await build({ stdin:{contents:fixture,loader:"tsx",resolveDir:process.cwd()}, bundle:true,
    outfile:path.join(directory,"fixture.js"),jsx:"automatic",define:{"process.env.NODE_ENV":'"production"'},
    external:["/fonts/*"],loader:{".svg":"dataurl",".png":"dataurl",".woff2":"dataurl"},logLevel:"silent" });
  const file=path.join(directory,"fixture.html");
  await writeFile(file,'<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="fixture.css"><script defer src="fixture.js"></script>');
  const {stdout}=await promisify(execFile)("C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",[
    "--headless=new","--disable-gpu","--no-first-run","--allow-file-access-from-files",
    `--user-data-dir=${path.join(directory,"profile")}`,"--window-size=1366,900","--virtual-time-budget=15000","--dump-dom",pathToFileURL(file).href
  ],{timeout:60000,maxBuffer:4*1024*1024,windowsHide:true});
  const result=stdout.match(/<pre id="result">([\s\S]*?)<\/pre>/)?.[1]??stdout.slice(-2000);
  assert.match(result,/^PASS /,result); console.log(result);
} finally {
  assert.equal(path.dirname(directory),path.resolve(tmpdir()));
  assert.ok(path.basename(directory).startsWith("paideia-subtitle-arion-"));
  await rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:200});
}
