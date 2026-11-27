import assert from 'node:assert/strict';
import {readFile, mkdtemp, writeFile, rm} from 'node:fs/promises';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {build} from 'esbuild';

const directory=await mkdtemp(path.join(tmpdir(),'paideia-dialogue-framing-'));
const commands=await readFile('src-tauri/src/commands.rs','utf8');
const start=commands.indexOf('        function updateSituationalDialogueCharacterPose(node, state)');
const end=commands.indexOf('        function getSituationalDialoguePendingResponseId',start);
assert.ok(start>=0&&end>start);
const scormFunction=commands.slice(start,end).replaceAll('{{','{').replaceAll('}}','}');
const fixture=`
import React from 'react';
import {createRoot} from 'react-dom/client';
import {SituationalDialogueActivity} from './src/components/activities/SituationalDialogueActivity/SituationalDialogueActivity';
import {resolveDialogueFraming} from './src/components/activities/SituationalDialogueActivity/characterFraming';
const host=document.createElement('div');document.body.append(host);const root=createRoot(host);
const result=document.createElement('pre');result.id='result';document.body.append(result);
const delay=()=>new Promise(resolve=>setTimeout(resolve,40));
const check=(value,message)=>{if(!value)throw Error(message);};
const image='data:image/svg+xml,'+encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="200" height="400"><rect width="200" height="400" fill="navy"/></svg>');
const nodes=[{id:'intro',nodeType:'introduction'},{id:'q1',nodeType:'question'},{id:'q2',nodeType:'question'},{id:'end',nodeType:'conclusion'}].map(node=>({...node,title:'Titre',contentHtml:'<p>Texte</p>',responses:[],assetRefs:['pose.png']}));
let frames=[],layout,active=nodes[0],authoring=true,pose='pose.png',commits=[];
const noop=()=>{};
function draw(){root.render(<SituationalDialogueActivity authoringMode={authoring} layout={layout} bannerTitleHtml="Titre" displaySummary="" items={nodes} activeNode={active} activeNodeIndex={nodes.indexOf(active)} responses={[]} pendingResponse={null} selectedResponse={null} resolveCharacterImage={()=>({image,imageRef:pose})} characterFraming={frames} onCharacterFramingChange={frame=>{commits.push(frame);frames=[...frames.filter(old=>!(old.layout===frame.layout&&(frame.isDefault?old.isDefault:!old.isDefault&&old.nodeId===frame.nodeId))),frame];draw();}} situationalDialogueCharacters={[]} hasSituationalDialogueCardContent hasCustomBackground={false} hasBackgroundImage={false} rounded wide={false} normalizeHtml={value=>value} onActiveNodeChange={noop} onPendingResponseChange={noop} onSelectedResponseChange={noop}/>);}
function visibleImage(){return host.querySelector('figure img');}
function expected(x,y,zoom,label){const img=visibleImage();check(img&&img.style.translate===x+'% '+y+'%'&&Number(img.style.scale)===zoom,label+': '+img?.style.cssText);}
function scormExpected(x,y,zoom,label){
 const article=document.createElement('article');article.setAttribute('data-node-id',active.id);article.innerHTML='<figure class="situational-dialogue-character"><img data-dialogue-asset="'+pose+'"></figure>';
 const parent=document.createElement('div');parent.setAttribute('data-dialogue-layout',layout);
 const update=new Function('dialogueFraming','situationalDialogue','SituationalDialogueCharacterPoseSource',${JSON.stringify(scormFunction+';return updateSituationalDialogueCharacterPose;')})(frames.filter(frame=>frame.layout===layout),parent,()=>({assetRef:pose,src:image}));
 update(article,'question');const img=article.querySelector('img');check(img.style.translate===x+'% '+y+'%'&&Number(img.style.scale)===zoom,label+' SCORM');
}
async function run(){
 for(layout of ['responses-below','compact-portrait']){
  frames=[];authoring=true;active=nodes[0];pose='pose.png';draw();await delay();
  host.querySelector('figure').dispatchEvent(new MouseEvent('dblclick',{bubbles:true,cancelable:true}));await delay();
  document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'+',ctrlKey:true,bubbles:true,cancelable:true}));await delay();
  document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await delay();
  check(commits.at(-1).nodeId==='intro'&&commits.at(-1).isDefault,'Real introduction adjustment stores common default');
  const common={layout,asset:pose,nodeId:'intro',isDefault:true,x:12,y:-4,zoom:1.2};frames=[common];draw();await delay();expected(12,-4,1.2,'Intro common');scormExpected(12,-4,1.2,'Intro');
  for(active of nodes.slice(1)){pose='different-pose.png';draw();await delay();expected(12,-4,1.2,'Inheritance across screens and assets');scormExpected(12,-4,1.2,'Inherited');}
  active=nodes[1];pose='pose.png';draw();await delay();
  host.querySelector('figure').dispatchEvent(new MouseEvent('dblclick',{bubbles:true,cancelable:true}));await delay();
  document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'+',ctrlKey:true,bubbles:true,cancelable:true}));await delay();
  document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await delay();
  check(commits.at(-1).nodeId==='q1'&&!commits.at(-1).isDefault,'Real adjustment stores screen override');
  const custom=frames.find(frame=>frame.nodeId==='q1');check(custom.zoom===1.25,'Manual zoom works');
  frames=frames.map(frame=>frame.isDefault?{...frame,x:22,y:8,zoom:1.4}:frame);draw();await delay();expected(12,-4,1.25,'Override survives common change');scormExpected(12,-4,1.25,'Override');
  pose='feedback-pose.png';draw();await delay();expected(12,-4,1.25,'Override spans feedback pose');scormExpected(12,-4,1.25,'Feedback');
  active=nodes[2];pose='pose.png';draw();await delay();expected(22,8,1.4,'Untouched screen sharing same image follows updated default');scormExpected(22,8,1.4,'Updated default');
  frames.push({layout,asset:pose,x:-10,y:3,zoom:0.9});draw();await delay();expected(-10,3,0.9,'Legacy asset framing is preserved');scormExpected(-10,3,0.9,'Legacy');
  frames=JSON.parse(JSON.stringify(frames));authoring=false;draw();await delay();expected(-10,3,0.9,'Saved framing in LMS preview');
  check(!host.querySelector('[data-dialogue-character-positionable]'),'LMS preview cannot change framing');
  check(!resolveDialogueFraming(frames,layout==='responses-below'?'compact-portrait':'responses-below','q1',pose),'Layouts stay independent');
 }
 root.unmount();result.textContent='PASS both layouts: intro inheritance, per-screen adjustments, feedback poses, legacy frames, serialization, LMS preview and actual SCORM runtime';
}
run().catch(error=>{result.textContent='FAIL '+error.stack;});
`;
try{
 await build({stdin:{contents:fixture,loader:'tsx',resolveDir:process.cwd()},bundle:true,outfile:path.join(directory,'fixture.js'),jsx:'automatic',define:{'process.env.NODE_ENV':'"production"'},external:['/fonts/*'],loader:{'.svg':'dataurl','.png':'dataurl','.webp':'dataurl','.woff2':'dataurl'},logLevel:'silent'});
 const file=path.join(directory,'fixture.html');await writeFile(file,'<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="fixture.css"><script defer src="fixture.js"></script>');
 const {stdout}=await promisify(execFile)('C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',['--headless=new','--disable-gpu','--no-first-run','--allow-file-access-from-files','--user-data-dir='+path.join(directory,'profile'),'--window-size=1366,900','--virtual-time-budget=15000','--dump-dom',pathToFileURL(file).href],{timeout:60000,maxBuffer:4*1024*1024,windowsHide:true});
 const result=stdout.match(/<pre id="result">([\s\S]*?)<\/pre>/)?.[1]??stdout.slice(-2000);assert.match(result,/^PASS /,result);console.log(result);
}finally{assert.equal(path.dirname(directory),path.resolve(tmpdir()));assert.ok(path.basename(directory).startsWith('paideia-dialogue-framing-'));await rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:200});}
