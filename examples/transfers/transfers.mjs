(() => {
'use strict';
const $ = id => document.getElementById(id);
const f = __FIXTURE__;
const bytes = value => Uint8Array.from(atob(value), c => c.charCodeAt(0));
const decode = value => JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes(value)));
const digest = async array => Array.from(
  new Uint8Array(await crypto.subtle.digest('SHA-256',array)), b=>b.toString(16).padStart(2,'0')
).join('');
const worker = (boot,id) => URL.createObjectURL(new Blob(
  [boot.replace('__INLINE_WASM__',$(id).textContent)], {type:'text/javascript'}
));
/*CHECKPOINTS*/
const createReader = (() => {
  const workerURL = worker(__READ_BOOT__, 'reader');
  /*READER*/
  return createDataReader;
})();
const makeSandbox = (() => {
  const workerURL = worker(__EXEC_BOOT__, 'executable');
  /*EXECUTABLE*/
  return createSandbox;
})();
const text = (id,value) => {$(id).textContent=value;};
const count = (n,unit) => n+' '+unit+(n===1?'':'s');
const verify = (ok,why) => { if(!ok) throw Error(why); };
const icon = name => '<svg aria-hidden="true"><use href="#'+name+'"/></svg>';
const pack = bytes(f.pack);
const archive = decode(f.archive);
const ink = archive.root.sources['migration.ink'];
const keys = Array.from({length:32}, (_,i)=>'item-'+i).concat('tag','unselected');
const levels = ['root','plain','migrate','less','more','budget'];
const state = {
  active:'loading', convert:true, budget:32, selection:'item-0',
  preview:null, base:null, document:null, receipt:null, review:null,
  reader:null, execution:null, store:null, prepared:0, head:null, reason:'', connected:false,
};
const readSettings = () => ({trust:f.trust,store:state.store,api:bytes(f.input),policy:bytes(f.policy)});
const roots = () => state.selection==='all' ? ['item-0','unselected'] : [state.selection];
const request = () => ({pin:f.expected.pack_sha256,roots:roots(),previous:state.base});
const activeWorker = () => state.convert ? state.execution : state.reader;
const pageState = (mode,message) => {
  state.active=mode;
  document.body.dataset.state=mode;
  const edit=['ready','blocked'].includes(mode);
  for(const id of levels) $(id).disabled=!edit;
  $('less').disabled=!edit||state.budget<=1;
  $('more').disabled=!edit||state.budget>=64;
  $('run').disabled=mode!=='ready';
  $('reset').disabled=['loading','checking','proposing','reviewing','committing'].includes(mode);
  $('status').className=mode==='ready'?'ok':['blocked','error'].includes(mode)?'blocked':'';
  if (message!==undefined) text('status',message);
};
const selectLabel = key => key==='unselected' ? 'Separate counter' : key==='tag' ? 'Tag' : 'Counter';
for(const key of keys){
  $('root').add(new Option(key==='unselected'?'Separate counter':key+' · '+selectLabel(key),key));
}
$('root').add(new Option('All 34 records','all'));
text('code',ink.trim());
const expires = new Date(f.expires*1000).toLocaleDateString('en-GB',{year:'numeric',month:'short',day:'numeric',timeZone:'UTC'});
text('expiry','Expires '+expires+' UTC');

function graph() {
  const preview=state.preview;
  const chosen=new Set(preview?.items.map(item=>item.key)??[]);
  const ring=chosen.has('item-0'), extra=chosen.has('unselected');
  const r=132, cx=238, cy=180;
  const point = u => [cx+r*Math.cos((u+.5)*2*Math.PI/33-Math.PI/2),
                      cy+r*Math.sin((u+.5)*2*Math.PI/33-Math.PI/2)];
  const circle = (x,y,r,attrs) => '<circle cx="'+x+'" cy="'+y+'" r="'+r+'" '+attrs+'/>';
  const label = (x,y,s,cls='')=>'<text x="'+x+'" y="'+y+'" text-anchor="middle" class="'+cls+'">'+s+'</text>';
  const path = (d,attrs)=>'<path d="'+d+'" '+attrs+'/>';
  const ringColor = ring?'#84a7ff':'#496287';
  let html=circle(cx,cy,148,'stroke="#385078" stroke-width=".8" stroke-dasharray="2 5" fill="none"');
  html+=circle(cx,cy,110,'stroke="#314a79" stroke-width="1" fill="#162953"');
  html+=circle(cx,cy,r,'fill="none" stroke="'+ringColor+'" stroke-width="2"');
  const rootIndex=keys.indexOf(state.selection);
  if(rootIndex>=0 && rootIndex<33){
    const [x,y]=point(rootIndex);
    html+=circle(x,y,14,'fill="none" stroke="#fff" stroke-width="1.7"');
  }
  for(const j of [3.5,11.5,20.5,28.5]){
    const [x,y]=point(j);
    const angle=(j+.5)*360/33;
    html+=path('M-4 -3 2 0 -4 3','transform="translate('+x+','+y+') rotate('+angle+')" fill="none" stroke="'+ringColor+'" stroke-width="2" stroke-linejoin="round"');
  }
  html+=label(cx,188,preview?chosen.size:'…','big');
  html+=label(cx,217,state.active==='accepted'?(chosen.size===1?'record added':'records added'):chosen.size===1?'record selected':'records selected','cap');
  const tag=point(32);
  const start=point(0);
  const leader='fill="none" stroke="#7290bc" stroke-width="1.3"';
  html+=path('M'+tag.join(' ')+' 184 21H99',leader)+label(72,26,'tag');
  html+=path('M'+start.join(' ')+' 301 21H365',leader)+label(413,26,'item-0');
  for(let i=0;i<33;i++){
    const [x,y]=point(i);
    const key=keys[i];
    html+='<g class="node" data-key="'+key+'"><title>'+key+'</title>';
    html+=circle(x,y,12,'fill="transparent"');
    if(key==='tag'){
      html+='<rect x="'+(x-7.4)+'" y="'+(y-7.4)+'" width="14.8" height="14.8" rx="2" transform="rotate(45 '+x+' '+y+')" fill="'+
        (ring?'#ffc86b':'#695b48')+'" stroke="#101c36" stroke-width="2"/>';
    } else {
      html+=circle(x,y,8.6,'fill="'+(ring?(i===rootIndex?'#fff':'#91b6ff'):'#172a4d')+'" stroke="'+(ring?'#14264a':'#58719a')+'" stroke-width="2.4"');
    }
    html+='</g>';
  }
  html+='<g class="node" data-key="unselected"><title>Separate counter · no links</title>';
  html+=circle(481,161,26,'fill="#182d53" stroke="#47618e" stroke-dasharray="3 4"');
  html+=circle(481,161,10,'fill="'+(extra?'#91b6ff':'#192e51')+'" stroke="'+(extra?'#ffffff':'#8da5cd')+'" stroke-width="2"');
  html+=label(481,213,'Separate')+label(481,236,'No links','small')+'</g>';
  $('graph').innerHTML=html;
}
function showRules(){
  $('migrate').setAttribute('aria-pressed',String(state.convert));
  $('plain').setAttribute('aria-pressed',String(!state.convert));
  text('profile',state.convert?'Signed converter':'Data only');
  $('plainNote').hidden=state.convert;
  $('budgetBox').hidden=!state.convert;
  $('budget').value=state.budget;
  $('root').value=state.selection;
}
function fail(error) {
  if ($('inspect').open) $('inspect').close();
  let m=error?.message??String(error);
  if (Date.now()>=f.expires*1000) m='The test catalog has expired. Rebuild this demo with the Ink web SDK to issue fresh releases.';
  pageState('error',m);
}
function save(name,value,type='application/octet-stream'){
  const href=URL.createObjectURL(new Blob([value],{type})),link=document.createElement('a');
  link.href=href;link.download=name;link.click();
  setTimeout(()=>URL.revokeObjectURL(href),30000);
}

async function prepare() {
  if(!state.convert) {
    await state.execution?.close();
    state.execution=null;state.prepared=0;
    return;
  }
  if(state.execution&&!state.execution.closed&&state.prepared===state.budget) return;
  await state.execution?.close();
  state.execution=await makeSandbox({trust:f.trust,store:state.store});
  state.prepared=0;
  const client=state.execution;
  verify(client.info.guest_sha256===f.guest,'Wrong compiler guest.');
  await client.refresh();
  const report=await client.openTransfer({...f.config,step_budget:state.budget},
    [bytes(f.input),bytes(f.next)],[{
      type_id:f.id,from:1,archive:bytes(f.archive),
      policy:{package_sha256:f.expected.package_sha256,entries:{upgrade:{}}},
    }]);
  verify(report.converters===1,'Unexpected converter count.');
  state.prepared=state.budget;
}
async function preflight(){
  showRules();
  pageState('checking','Checking signatures, links and rules…');
  try {
    await prepare();
    const preview=await activeWorker().preflightTransfer(pack,request());
    verify(preview.source.release.publisher===f.dataAuthor && preview.previous_sha256===state.original,'Unexpected data origin or revision.');
    if(state.convert){
      const converter=preview.converters[0];
      verify(converter?.receipt.release.publisher===f.codeAuthor &&
        converter.receipt.release.sha256===f.transport && converter.entry==='upgrade' &&
        converter.package_sha256===f.expected.package_sha256,'Unexpected converter.');
    }
    state.preview=preview;
    const n=preview.items.length;
    text('add','+ '+count(n,'record'));
    text('total',count(1+n,'record'));
    const steps=preview.plan?.steps??0;
    const tags=preview.items.filter(r=>r.key==='tag').length;
    text('explain',count(steps,'counter')+' to upgrade'+(tags?' · 1 tag stays unchanged.':'.'));
    if(preview.plan?.blocked.length){
      if(steps>state.budget){
        pageState('blocked','This needs '+steps+' steps. Raise the budget by '+(steps-state.budget)+' to continue.');
      } else { pageState('blocked',preview.plan.blocked[0]); }
    } else {
      pageState('ready',state.convert?'Verified · '+steps+' of '+state.budget+' steps needed':'Verified · No conversion needed');
      state.connected=true;
    }
    graph();
  } catch(e){fail(e);}
}
function update(changes){
  if(!['ready','blocked'].includes(state.active))return;
  Object.assign(state,changes);
  preflight();
}
async function reset(){
  if($('inspect').open||$('info').open)return;
  pageState('loading','Opening the signed catalog…');
  $('settings').hidden=false;$('result').hidden=true;
  $('revision').innerHTML=icon('db')+'Revision 1';
  text('add','—');text('total','—');text('originalHash','Checking…');
  try {
    await state.execution?.close();await state.reader?.close();
    Object.assign(state,{convert:true,budget:32,selection:'item-0',preview:null,execution:null,
      receipt:null,reader:null,prepared:0,store:memoryCheckpoints(),connected:false,
      head:null,review:null,reason:'',document:null});
    showRules();graph();
    state.reader=await createReader(readSettings());
    state.head=await state.reader.refresh(bytes(f.catalog));
    const start=await state.reader.transfer(bytes(f.base),{pin:f.basePin,roots:['local'],previous:null},
      r=>r.records===1 && r.revision==='1' && r.items[0].key==='local' && r.items[0].value.value===0 &&
        r.source.release.publisher===f.dataAuthor);
    state.original=start.receipt.document_sha256;
    text('originalHash',state.original.slice(0,12)+'…'+state.original.slice(-8));
    state.base=start.document;state.document=state.base;
    await preflight();
  } catch(e){fail(e);}
}

function displayItem(){
  const key=$('record').value, r=state.review;
  const a=r.items.find(i=>i.key===key), b=r.upgraded.find(i=>i.key===key)??a;
  text('beforeLabel','Before · v'+a.schema);
  text('afterLabel',b===a?'Unchanged · v'+b.schema:'After · v'+b.schema);
  text('before',JSON.stringify(a.value,null,2));text('after',JSON.stringify(b.value,null,2));
  text('linkInfo',a.links.length?key+' → '+a.links.join(', '):key+' · No links');
}
let decide;
function answer(choice){
  if(!decide)return;
  const done=decide;decide=null;
  $('inspect').close();done(choice);
}
async function hostReview(r,candidate) {
  const originals=new Map(state.preview.items.map(i=>[i.key,i]));
  verify(r.document_sha256===await digest(candidate)&&r.previous_sha256===state.original &&
    r.source.release.sha256===f.expected.pack_sha256 && r.items.length===originals.size &&
    r.records===originals.size+1 && r.revision==='2','Unexpected candidate.');
  const upgrades=new Map(r.upgraded.map(i=>[i.key,i]));
  for(const item of r.items){
    const after=upgrades.get(item.key);
    verify(JSON.stringify(originals.get(item.key))===JSON.stringify(item),'The selected records changed.');
    if(state.convert && item.type_id===f.id){
      verify(after?.schema===2 && after.value.total===item.value.value && after.value.archived===false &&
        JSON.stringify(after.links)===JSON.stringify(item.links),'Conversion changed a value or link.');
    } else { verify(!after,'An inactive record changed.'); }
  }
  if(state.convert && state.selection==='item-0'){
    verify(r.document_sha256===f.expected.published_sha256,'Different result from the native reference.');
  }
  state.review=r;pageState('reviewing','Waiting for host approval…');
  text('summary',count(r.items.length,'incoming record')+' · '+r.upgraded.length+' upgraded · '+
    (r.items.length-r.upgraded.length)+' copied unchanged. The existing record stays in place.');
  const menu=$('record');menu.replaceChildren();
  for(const key of keys) if(originals.has(key))menu.add(new Option(key==='unselected'?'Separate counter':key,key));
  if(originals.has(state.selection))menu.value=state.selection;
  displayItem();
  const choice=await new Promise(resolve=>{
    decide=resolve;$('inspect').showModal();menu.focus();
  });
  state.reason=choice;pageState('committing','Rechecking the signed catalog…');
  if(choice==='revoke'){
    const other=await createReader(readSettings());
    try {
      await other.refresh();
      state.head=await other.refresh(bytes(f.dataRevoked));
      verify(state.head.sequence>f.sequence,'Expected a newer catalog.');
    } finally {await other.close();}
    // Still approve the proposal. The original worker must now reject it.
    return true;
  }
  return choice==='approve';
}
async function showResult(mode,title,message){
  if(mode!=='accepted') verify(await digest(state.document)===state.original,'The original save changed.');
  pageState(mode);graph();
  $('settings').hidden=true;$('result').hidden=false;
  $('revision').innerHTML=icon('db')+(mode==='accepted'?'Revision 2':'Revision 1');
  $('stamp').innerHTML=icon(mode==='accepted'?'check':mode==='revoked'?'shield':'cross');
  text('resultTitle',title);text('resultText',message);
  text('saveHash',await digest(state.document));
  $('saveProof').hidden=mode!=='accepted';
  $('resultTitle').focus({preventScroll:true});
}
async function run(){
  if(state.active!=='ready')return;
  state.reason='';pageState('proposing','Checking the proposed values…');
  try {
    const accepted=await activeWorker().transfer(pack,request(),hostReview);
    verify(state.reason==='approve' && await digest(accepted.document)===accepted.receipt.document_sha256 &&
      await digest(state.document)===accepted.receipt.previous_sha256,'The approved save changed.');
    state.document=accepted.document;state.receipt=accepted.receipt;
    await showResult('accepted','Transfer approved',count(accepted.receipt.records,'record')+
      ' in the new save. The existing counter is unchanged. Download this revision or start a fresh trial.');
  } catch(e) {
    if(state.reason==='decline' && /declined/.test(e.message)){
      await showResult('declined','Transfer declined','The preview was discarded. The original one-record save still has the same SHA-256 digest.');
    } else if(state.reason==='revoke' && /checkpoint changed/i.test(e.message)){
      await showResult('revoked','Transfer blocked','The newer signed catalog withdrew the data publisher during review. The worker refused to release the new save. Revision 1 is intact.');
    } else throw e;
  }
}


function info(panel){
  for(const key of ['source','trust','help'])$(key+'Panel').hidden=panel!==key;
  text('infoTitle',{help:'How it works',source:'The Ink converter',trust:'Signature details'}[panel]);
  if(panel==='trust'){
    const list=$('keys');list.replaceChildren();
    const line=(name,value)=>{
      const dt=document.createElement('dt'),dd=document.createElement('dd');
      dt.textContent=name;dd.textContent=value;list.append(dt,dd);
    };
    text('trustText',state.active==='revoked'?'The data publisher was withdrawn in this trial. The original save is intact.':
      state.connected?'The worker checked the signed catalog and the selected release. These checks use only the bundled test data.':
      'The worker checks the signed test catalog before opening a package.');
    line('Registry',f.trust.registry+' · '+(state.head?'sequence '+state.head.sequence:'checking'));
    line('Original test catalog expires',expires+' UTC');
    line('Data publisher · Ed25519',f.dataAuthor);
    line('Converter publisher · Ed25519',f.codeAuthor);
    line('Data release · SHA-256',f.expected.pack_sha256);
    line('Converter file · SHA-256',f.transport);
    line('Canonical Ink package · SHA-256',f.expected.package_sha256);
    if(state.original)line('Original destination · SHA-256',state.original);
  }
  $('info').showModal();
}
$('help').onclick=()=>info('help');$('details').onclick=()=>info('trust');
$('source').onclick=()=>info('source');
for(const button of document.querySelectorAll('[data-close]')){
  button.onclick=()=>button.dataset.close==='inspect'?answer('decline'):$('info').close();
}
$('inspect').oncancel=e=>{e.preventDefault();answer('decline');};
$('root').onchange=e=>update({selection:e.target.value});
$('graph').onclick=e=>{
  const key=e.target.closest('[data-key]')?.dataset.key;
  if(key)update({selection:key});
};
$('migrate').onclick=()=>update({convert:true});
$('plain').onclick=()=>update({convert:false});
$('less').onclick=()=>update({budget:Math.max(1,state.budget-1)});
$('more').onclick=()=>update({budget:Math.min(64,state.budget+1)});
$('budget').onchange=()=>{
  const n=$('budget').valueAsNumber;
  update({budget:Number.isFinite(n)?Math.max(1,Math.min(Math.round(n),64)):state.budget});
};
$('budget').onkeydown=e=>{if(e.key==='Enter')$('budget').blur();};
$('run').onclick=()=>run().catch(fail);
$('reset').onclick=$('again').onclick=reset;
$('record').onchange=displayItem;
for(const choice of ['approve','decline','revoke'])$(choice).onclick=()=>answer(choice);
$('saveDoc').onclick=()=>save('destination.inkport',state.document);
$('saveProof').onclick=()=>save('transfer-receipt.json',JSON.stringify(state.receipt,null,2)+'\n','application/json');
$('saveCode').onclick=()=>save('migration.ink',ink,'text/plain');
$('notices').onclick=()=>save('ink-notices.zip',bytes($('licenses').textContent),'application/zip');
reset();
})();
