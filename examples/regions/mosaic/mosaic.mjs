// The builder inlines the trusted browser SDK and its digest-checked runtime.
const byId = id => document.getElementById(id);
const query = selector => [...document.querySelectorAll(selector)];
const bootstrap = __BOOT__;
const workerURL = URL.createObjectURL(new Blob([
  bootstrap.replace('__INLINE_WASM__', byId('runtime').textContent)
], {type:'text/javascript'}));
/*SDK*/
const bound = __BINDINGS__;
const graph = __PLAN__;
const guest = __COMPILER__;
const bundled = ({layer, archive, policy}) => ({
  layer, archive:Uint8Array.from(atob(archive), c => c.charCodeAt(0)), policy,
});
let version=1;
let members = [bound[0],bound[version]].map(bundled);
let sources = [bound[0].source,bound[version].source];
const width = 10, height = 7, slice = 12;
const fieldSize = width * height * 2 + width + height;
const copy = value => structuredClone(value);
const names = ['Indigo','Coral','Gold','Pine'];
const colors = ['#33489b','#ed6745','#f7bd46','#245849'];
const initial = {seed:graph.seed, x:-4, y:-3, marks:new Map(
  graph.writes.map(({layer,cell,rows}) => [cell[0]+','+cell[1], {layer,rows}])
)};
const tiles = byId('tiles');
const keyOf = (x,y) => x+','+y;
const nameOf = v => names[v] ?? (v===77?'Sunburst':String(v));
const signed = n => String(n).replace('-','−');
const icon = id => '<svg aria-hidden="true"><use href="#'+id+'"/></svg>';
let worker, preparedSeed, last, job, retry, active = false, frozen = false;
let layer = 2, mode = 'pin', ink = 1, cursor = 34;
const history = [];
const urls = [];

// Ink supplies the values. The viewer maps each word to a printed motif.
// Orientation is just a coordinate-dependent property of the drawing.
function art(index, rotation=0) {
  const fills = [
    '<path fill="#b5c6fa" d="M0 0h100A100 100 0 0 1 0 100Z"/><path fill="#33489b" d="M0 0h62A62 62 0 0 1 0 62Z"/><path fill="#f8efd6" d="M0 0h22A22 22 0 0 1 0 22Z"/>',
    '<path fill="#ffc8af" d="M0 100Q0 0 100 0Q100 100 0 100Z"/><path fill="#b83427" d="M0 100C20 60 53 32 100 0C65 42 42 75 0 100Z"/>',
    '<circle fill="#fff1bf" cx="50" cy="50" r="47"/><path fill="#f3b637" d="M3 50A47 47 0 0 0 97 50Z"/><circle fill="#333525" cx="50" cy="50" r="20"/>',
    '<g fill="#b6d099"><ellipse cx="50" cy="50" rx="18" ry="49"/><ellipse cx="50" cy="50" rx="49" ry="18"/></g><circle fill="#245849" cx="50" cy="50" r="10"/>',
  ];
  let symbol = fills[index];
  if (!symbol) {
    symbol = '<g fill="#282e33">' + Array.from({length:6},(_,n)=>
      '<rect transform="rotate('+(n*30)+' 50 50)" x="44" y="6" width="12" height="88"/>').join('')+
      '</g><circle fill="#f7efcf" cx="50" cy="50" r="9"/>';
  }
  return '<svg class="art" aria-hidden="true" viewBox="0 0 100 100" preserveAspectRatio="none">'+
    '<rect x="-2" y="-2" width="104" height="104" fill="'+ (colors[index] ?? '#f8edd0') +'"/>'+
    '<g transform="rotate('+rotation+' 50 50)">'+symbol+'</g></svg>';
}

function choose() {
  query('[data-mode]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.mode===mode)));
  query('.sample').forEach((b,i)=>{
    b.setAttribute('aria-pressed',String(i===ink && mode!=='clear'));
    b.disabled=mode==='clear';
  });
  byId('guide').textContent = mode==='clear' ?
    'Click a tile to remove its pin or exclusion and let Ink fill it in.' : mode==='pin' ?
    'Click a tile to pin '+names[ink].toLowerCase()+'. It will stay fixed when the seed changes.' :
    'Click a tile to rule out '+names[ink].toLowerCase()+'. This replaces any pin and shows the constrained layer.';
}

function paint() {
  byId('finalLayer').setAttribute('aria-pressed',String(layer===2));
  byId('baseLayer').setAttribute('aria-pressed',String(layer===1));
  if (!last) return;
  const {x:ox,y:oy,marks} = last.scene;
  const rows = new Map();
  for (const row of last.receipt.output.rows) {
    const {layer:l,cell:[x,y]} = row.id.address;
    if (l===layer) rows.set(keyOf(x,y),row);
  }
  for (let i=0;i<width*height;i++) {
    const x = ox + i%width, y = oy + Math.floor(i/width);
    const key=keyOf(x,y);
    const row=rows.get(key);
    if (!row || row.words.length!==1) throw Error('Incomplete tile data at '+key);
    const v=row.words[0];
    const mark=marks.get(key);
    const b=tiles.children[i];
    const label=mark?.layer===0 ? 'pinned' : mark ? 'excludes '+nameOf(mark.rows[0].words[0]) : '';
    const text = '('+signed(x)+', '+signed(y)+') · '+nameOf(v)+(label?' · '+label:'');
    b.setAttribute('aria-label',text);
    b.dataset.cell=key;
    b.dataset.value=String(v);
    b.dataset.changed=String(row.changed);
    b.tabIndex=i===cursor?0:-1;
    const angle = 90 * (((x & 1) ^ (y & 1)) + 2 * (y & 1));
    b.innerHTML=art(v,angle)+(mark ?
        '<span class="mark">'+icon(mark.layer===0?'pin':'block')+
        (mark.layer===9 ? '<small style="background:'+colors[mark.rows[0].words[0]]+'"></small>' : '')+
        '</span>' : '');
  }
  byId('bounds').textContent='x '+signed(ox)+'…'+signed(ox+width-1)+'   y '+signed(oy)+'…'+signed(oy+height-1);
  tiles.classList.toggle('focus',byId('highlight').checked);
  updateHover();
}

function updateHover(index) {
  const el=index===undefined ? tiles.querySelector(':focus, :hover')?.closest('.tile') : tiles.children[index];
  byId('hover').textContent=el?.getAttribute('aria-label') ?? (layer===1?'Weighted fill':'Constrained')+' · 70 tiles';
}
function switchLayer(n) {
  layer=n;
  paint();
}
function meter(evaluated,total) {
  byId('count').textContent=evaluated;
  byId('total').textContent='/ '+total;
  byId('meter').setAttribute('aria-valuenow',String(evaluated));
  byId('meter').setAttribute('aria-valuemax',String(total));
  byId('meter').firstElementChild.style.width=(100*evaluated/total)+'%';
}
function syncControls() {
  const pending = !!job, busy = active || pending;
  const blocked = busy || !last || !!retry;
  for (const b of query('[data-move],#seed,#random,#applySeed,#home,#reset,#restartBtn')) b.disabled=blocked;
  for (const t of tiles.children) {
    t.setAttribute('aria-disabled',String(blocked));
    t.style.cursor=blocked?'wait':'crosshair';
  }
  byId('save').disabled=blocked;
  byId('viewCode').disabled=blocked;
  byId('restartBtn').textContent=pending && last?'Discard':'Rebuild';
  byId('restartBtn').disabled=!last || !!retry || !!job?.cancelled;
  byId('undoBtn').disabled=blocked || !history.length;
  byId('pause').disabled=!pending || !!retry || (active && frozen) || !!job?.cancelled;
  byId('pause').textContent=frozen && pending?(active?'Pausing…':'Resume'):'Pause';
  byId('pause').classList.toggle('live',frozen && pending);
  byId('step').disabled=active || (!pending && !last) || !!retry;
  byId('step').title=pending?'Evaluate the next twelve cells':'Start a fresh rebuild and pause after twelve cells';
  byId('dot').classList.toggle('ready',!busy && !!last && !retry);
  byId('state').textContent=retry?'Error':busy?(active?(frozen?'Pausing':'Working'):'Paused'):'Complete';
  byId('state').dataset.phase=retry?'failed':busy?(active?'working':'paused'):'done';
  byId('cover').hidden=!!last;
  byId('error').hidden=!retry;
  byId('dismiss').hidden=!last;
  if (!last && pending && !active) byId('startStatus').textContent='Paused · resume or take a step';
}

function planFor(scene, fresh) {
  const {seed,x,y,marks}=scene;
  const writes=[];
  const old=fresh ? new Map() : last.scene.marks;
  for (const key of new Set([...old.keys(),...marks.keys()])) {
    const before=old.get(key), now=marks.get(key);
    if (JSON.stringify(before)===JSON.stringify(now)) continue;
    const cell=[...key.split(',').map(Number),0];
    if (before && before.layer!==now?.layer) writes.push({layer:before.layer,cell,rows:[]});
    if (now) writes.push({layer:now.layer,cell,rows:now.rows});
  }
  return {...graph, seed, writes, demand:[{layer:2,low:[x,y,0],high:[x+width-1,y+height-1,0]}]};
}

// Ink checks the package contract and execution limits. The host checks
// the meaning of the proposed rows before accepting the new checkpoint.
function review(scene, result) {
  const r=result.receipt;
  if (r.status!=='complete' || r.guest_sha256!==guest || r.demanded!==fieldSize ||
      r.output?.rows?.length!==fieldSize) {
    throw Error('Return exactly one row per cell in both stages.');
  }
  const expected=new Set();
  for (let y=scene.y;y<scene.y+height;y++) for (let x=scene.x;x<scene.x+width;x++) {
    expected.add('2/'+keyOf(x,y));
    for(const [a,b] of [[x,y],[x-1,y],[x,y-1]]) expected.add('1/'+keyOf(a,b));
  }
  for (const row of r.output.rows) {
    const {layer,cell:[x,y,z]}=row.id.address;
    const key=keyOf(x,y), mark=scene.marks.get(key), word=row.words[0];
    if (z!==0 || !expected.delete(layer+'/'+key) || row.words.length!==1)
      throw Error('Unexpected tile at ('+key+'). Return one word per cell.');
    if (mark?.layer===0) {
      if (word!==mark.rows[0].words[0] || row.id.key!==mark.rows[0].key)
        throw Error('Pin at ('+key+') was overwritten. Keep the original row.');
    } else if (row.id.key!==1 || !Number.isInteger(word) || word<0 || word>3) {
      throw Error('Invalid tile at ('+key+'). Use key 1 and one color from 0 to 3.');
    } else if (layer===2 && mark?.layer===9 && mark.rows[0].words[0]===word) {
      throw Error(nameOf(word)+' is excluded at ('+key+'). Keep the hard constraint.');
    }
  }
  if (expected.size) throw Error('The generated field omitted required cells.');
}

async function prepare(plan) {
  if (worker && !worker.closed && preparedSeed===plan.seed) return;
  await worker?.close();
  worker=await createSandbox({local:true,timeoutMs:120000});
  if (worker.info.guest_sha256!==guest) throw Error('Unexpected compiler image');
  await worker.openField(plan,members);
  preparedSeed=plan.seed;
}

function fail(err) {
  const state=job;
  retry=()=>begin(state?.scene ?? copy(initial),state?.action ?? 'initial',true,false);
  job=undefined;
  frozen=false;
  worker?.close();
  worker=undefined;
  preparedSeed=undefined;
  byId('startStatus').textContent='Could not start a local worker';
  byId('error').querySelector('span').textContent=String(err.message ?? err).replace(/[.]$/,'')+'. Try opening this file in a current browser.';
  byId('note').textContent='No changes were applied.';
}

function keepBoard() {
  job=retry=undefined;
  frozen=false;
  byId('note').textContent='Edit discarded. The last completed board is intact.';
  byId('seed').value=String(last.scene.seed);
  meter(last.receipt.evaluated,last.receipt.demanded);
  draftSeed();
  syncControls();
}

async function advance(one=false) {
  if (active || !job) return;
  const work=job;
  active=true;
  frozen=one;
  syncControls();
  try {
    await prepare(work.plan);
    do {
      if (work.cancelled) return;
      const prior=work.prior;
      const result=await worker.generate(work.plan,{
        budget:slice,
        ...(prior?{resume:prior.checkpoint,sha256:prior.receipt.checkpoint_sha256}:{}),
      });
      if (work.cancelled) return;
      const r=result.receipt;
      if (r.guest_sha256!==guest || r.status==='pending' && r.output!==null) throw Error('Unexpected generation receipt');
      work.prior=result;
      meter(r.evaluated,r.demanded);
      if (r.status==='complete') {
        review(work.scene,result);
        const visible = r.output.rows.filter(row=>row.changed && row.id.address.layer===2).length;
        if (work.action==='undo') history.pop();
        else if (last && !['initial','rebuild'].includes(work.action)) {
          history.push(last.scene);
          if (history.length>50) history.shift();
        }
        last={scene:work.scene,...result};
        job=undefined;
        frozen=false;
        paint();
        const label=work.action==='rebuild'?'Rebuilt':work.action==='pan'?'Window moved':
          work.action==='seed'?'New seed':work.action==='undo'?'Undone':work.action==='reset'?'Reset':
          work.action==='initial'?'Ready':'Edited';
        byId('note').textContent=label+' · '+visible+' output tile'+(visible===1?'':'s')+' changed. '+
          (r.demanded-r.evaluated)+' cells reused.';
        byId('seed').value=String(work.scene.seed);
        draftSeed();
        break;
      }
      if (r.status!=='pending') throw Error('Pending checkpoint required');
      byId('note').textContent='No partial changes are shown. Resume to finish this request.';
      byId('startStatus').textContent='Generating '+r.evaluated+' of '+r.demanded+' cells';
      await new Promise(ok=>setTimeout(ok,0));
    } while (!one && !frozen);
  } catch (err) { if (!work.cancelled) fail(err); }
  finally {
    active=false;
    if (work.cancelled) keepBoard();
    else syncControls();
  }
}

function begin(scene,action='edit',fresh=false,one=false) {
  if (job || active) return;
  retry=undefined;
  fresh=fresh || !last || last.scene.seed!==scene.seed;
  job={scene,action,plan:planFor(scene,fresh),prior:fresh?undefined:last};
  meter(0,fieldSize);
  byId('note').textContent=fresh?'Generating 70 output tiles and 87 upstream cells.':'Checking which cells depend on the edit…';
  advance(one);
}

function draftSeed() {
  const el=byId('seed');
  const valid=/^[0-9]{1,10}$/.test(el.value) && Number(el.value)<=0xffffffff;
  el.setCustomValidity(valid?'':'Choose a whole number from 0 to 4294967295.');
  byId('applySeed').hidden=valid && Number(el.value)===(last?.scene ?? initial).seed;
  byId('random').hidden=!byId('applySeed').hidden;
}
function editTile(b) {
  if (job || active || !last || retry) return;
  const scene=copy(last.scene);
  const key=b.dataset.cell;
  const old=scene.marks.get(key);
  if (mode==='clear') {
    if (!scene.marks.delete(key)) {
      byId('note').textContent='This tile is already generated. Choose a tile marked with a pin or exclusion.';
      return;
    }
  } else {
    const mark={layer:mode==='pin'?0:9,rows:[{key:1,words:[ink]}]};
    if (JSON.stringify(old)===JSON.stringify(mark)) {
      byId('note').textContent='This rule is already in place. Use Clear to remove it.';
      return;
    }
    scene.marks.set(key,mark);
    if (mode==='ban') switchLayer(2);
  }
  begin(scene);
}
function point(i) {
  tiles.children[cursor].tabIndex=-1;
  cursor=i;
  tiles.children[i].tabIndex=0;
  updateHover(i);
}
for (let i=0;i<width*height;i++) {
  const b=document.createElement('button');
  b.type='button';
  b.className='tile';
  b.setAttribute('aria-label','Awaiting tile '+(i+1));
  b.tabIndex=-1;
  b.addEventListener('click',()=>{point(i);editTile(b);});
  b.addEventListener('focus',()=>point(i));
  b.addEventListener('pointerenter',()=>updateHover(i));
  b.addEventListener('keydown',e=>{
    const dest={ArrowLeft:i%width?i-1:i,ArrowUp:Math.max(i-width,i%width),
      ArrowRight:(i+1)%width ? i+1 : i,ArrowDown:i+width<width*height?i+width:i,
      Home:i-i%width,End:i-i%width+width-1}[e.key];
    if (!Number.isInteger(dest)) return;
    e.preventDefault();
    tiles.children[dest].focus();
  });
  tiles.append(b);
}
tiles.addEventListener('pointerleave',()=>updateHover());
tiles.addEventListener('focusout',()=>updateHover());
for (let i=0;i<names.length;i++) {
  const b=document.createElement('button');
  b.type='button';
  b.className='sample';
  b.setAttribute('aria-label',names[i]);
  b.title=names[i];
  b.innerHTML=art(i)+icon('check');
  b.onclick=()=>{ink=i;choose();};
  byId('palette').append(b);
}
query('[data-mode]').forEach(b=>b.onclick=()=>{mode=b.dataset.mode;choose();});
byId('baseLayer').onclick=()=>switchLayer(1);
byId('finalLayer').onclick=()=>switchLayer(2);
byId('highlight').onchange=()=>tiles.classList.toggle('focus',byId('highlight').checked);
byId('undoBtn').onclick=()=>{if(history.length)begin(copy(history.at(-1)),'undo');};
byId('reset').onclick=()=>{
  mode='pin';ink=1;choose();
  byId('highlight').checked=false;
  switchLayer(2);
  begin(copy(initial),'reset',true);
};
function pan(x,y) {
  if (!last || job || active || retry) return;
  if (x===last.scene.x && y===last.scene.y) return;
  if (x<=-2147483648 || y<=-2147483648 || x+width>2147483648 || y+height>2147483648) return;
  begin({...copy(last.scene),x,y},'pan');
}
byId('home').onclick=()=>pan(initial.x,initial.y);
query('[data-move]').forEach(b=>b.onclick=()=>{
  const [dx,dy]=b.dataset.move.split(',').map(Number);
  pan(last.scene.x+dx,last.scene.y+dy);
});
byId('seed').oninput=draftSeed;
byId('seed').onkeydown=e=>{
  if(e.key==='Escape') {byId('seed').value=String(last.scene.seed);draftSeed();}
};
byId('seedForm').onsubmit=e=>{
  e.preventDefault();
  if (!last || active || job || !byId('seed').reportValidity()) return;
  const seed=Number(byId('seed').value);
  if (seed===last.scene.seed) {byId('seed').value=String(seed);draftSeed();return;}
  begin({...copy(last.scene),seed},'seed',true);
};
byId('random').onclick=()=>begin({...copy(last.scene),
  seed:crypto.getRandomValues(new Uint32Array(1))[0]},'seed',true);
byId('restartBtn').onclick=()=>{
  if (!last) return;
  if (!job) return begin(copy(last.scene),'rebuild',true);
  job.cancelled=true;
  if (active) {worker?.close();syncControls();}
  else keepBoard();
};
byId('step').onclick=()=>job?advance(true):begin(copy(last.scene),'rebuild',true,true);
byId('pause').onclick=()=>{
  if (!job) return;
  if (!active) advance(false);
  else {frozen=true;syncControls();}
};
byId('retry').onclick=()=>retry?.();
byId('dismiss').onclick=()=>{if(last && !job && !active)keepBoard();};

const panel=byId('panel');
function clearLinks() {
  byId('downloads').replaceChildren();
  for (const u of urls) URL.revokeObjectURL(u);
  urls.length=0;
}
function display(title,info,sections=[]) {
  clearLinks();
  byId('recipeTools').hidden=byId('editor').hidden=byId('editActions').hidden=true;
  byId('panelTitle').textContent=title;
  byId('info').textContent=info;
  const bar=byId('tabs'), source=byId('source');
  bar.replaceChildren();
  source.textContent='';
  bar.hidden=source.hidden=!sections.length;
  for (const [label,code] of sections) {
    const b=document.createElement('button');
    b.type='button';
    b.textContent=label;
    b.onclick=()=>{
      for (const item of bar.children) item.setAttribute('aria-pressed',String(item===b));
      source.textContent=code;
      source.scrollTop=0;
      source.scrollLeft=0;
    };
    bar.append(b);
  }
  bar.firstElementChild?.click();
  if (!panel.open) panel.showModal();
}
const editor=byId('editor'), runCode=byId('runCode'), restoreCode=byId('restoreCode');
const examples=()=>bound.map(v=>v.source);
const recipe=byId('recipe'), loadCode=byId('loadCode'), codeFile=byId('file');
let draft=examples(), chosen=version, selected=1, trial, opening;
const currentDraft=()=>[draft[0],draft[chosen]];
const changedDraft=()=>chosen!==version || different(currentDraft(),sources);
function different(a,b) { return a.some((s,i)=>s!==b[i]); }
function editMessage(text,bad=false) {
  byId('editMessage').textContent=text;
  byId('editMessage').dataset.bad=bad;
}
function syncEditor() {
  const changed=changedDraft();
  const busy=!!trial || !!opening;
  recipe.disabled=loadCode.disabled=busy;
  for (const tab of byId('tabs').children) tab.disabled=busy;
  runCode.disabled=busy || !changed;
  restoreCode.disabled=busy || (chosen===1 && !different(draft,examples()));
  editor.readOnly=busy;
  if (!busy) editMessage(changed?
    'Ctrl or ⌘ + Enter runs this local draft. Successful code changes clear tile undo history.':
    'Source stays in this tab. Export the project to keep your edits.');
}
function showEdit(which) {
  selected=which;
  const plan=which===2;
  byId('recipeTools').hidden=plan;
  recipe.hidden=which!==1;
  recipe.value=String(chosen);
  const bar=byId('tabs');
  for (const item of bar.children) item.setAttribute('aria-pressed',String(Number(item.dataset.index)===which));
  editor.hidden=plan;
  byId('source').hidden=!plan;
  if (plan) byId('source').textContent=JSON.stringify(planFor(last.scene,true),null,2);
  else {
    editor.value=draft[which===1?chosen:0];
    editor.setAttribute('aria-label',(which?'Mosaic':'Fill')+' Ink source');
    editor.scrollTop=editor.scrollLeft=0;
  }
  byId('info').textContent=plan?'Read-only request for the last completed board, including authored tiles and exclusions.':
    which===1?(chosen===1?
      'Best match keeps the winning color. Edit points to change the scores, or switch to Full ranking to inspect the rules.':
      'Full ranking scores every candidate with std:generation. Each version keeps its own draft. Check & run rebuilds the board.'):
    'Try [5,10,15,70] for the sample weights. This favors pine over indigo. Keep the same public input and output types.';
}
recipe.onchange=()=>{
  if (trial || opening) return;
  chosen=Number(recipe.value);
  showEdit(1);
  syncEditor();
};
editor.oninput=()=>{draft[selected===1?chosen:0]=editor.value;syncEditor();};
loadCode.onclick=()=>{codeFile.value='';codeFile.click();};
codeFile.onchange=async()=>{
  const file=codeFile.files[0];
  if (!file || opening || trial || !panel.open || editor.hidden) return;
  const token=opening={};
  syncEditor();
  try {
    if (!/\.ink$/i.test(file.name) || file.size>32768)
      throw Error('Choose a single .ink source file of at most 32 KiB.');
    const text=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer());
    if (opening!==token) return;
    if (text.includes('\0')) throw Error('Expected plain Ink source.');
    // A local file can only supply text. Keep the package, plan, grants
    // and identity fixed. Wait for a separate Check & run before compiling.
    const i=selected===1?chosen:0;
    if (draft[i]!==bound[i].source && draft[i]!==text &&
        !confirm('Replace the current draft with this file?')) {
      opening=undefined;
      syncEditor();
      return;
    }
    editor.value=text;
    draft[i]=editor.value;
    editor.scrollTop=editor.scrollLeft=0;
    opening=undefined;
    syncEditor();
    editMessage('Loaded local source. Review it here before running. The board is unchanged.');
  } catch (err) {
    if (opening!==token) return;
    opening=undefined;
    syncEditor();
    editMessage(err instanceof TypeError?'Expected UTF-8 Ink source.':String(err.message),true);
  }
};
editor.onkeydown=e=>{
  if (e.key==='Enter' && (e.metaKey || e.ctrlKey)) {
    e.preventDefault();
    if (!runCode.disabled) runCode.click();
  }
};
restoreCode.onclick=()=>{draft=examples();chosen=1;showEdit(selected);syncEditor();};
byId('viewCode').onclick=()=>{
  if (!last || job || active || retry) return;
  display('Edit Ink','');
  const bar=byId('tabs');
  bar.hidden=false;
  for(const i of [1,0,2]) {
    const b=document.createElement('button');
    b.textContent=['Fill','Mosaic','Plan'][i];
    b.dataset.index=i;
    b.onclick=()=>showEdit(i);
    bar.append(b);
  }
  byId('editActions').hidden=false;
  showEdit(1);
  syncEditor();
};
const encodeText=text=>new TextEncoder().encode(text);
const unpack=bytes=>JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));
const jsonText=value=>JSON.stringify(value,null,2)+'\n';
const packageNames=['fill','mosaic'];
async function author(sandbox,i,text,base) {
  if (encodeText(text).length>32768) throw Error('Keep each source under 32 KiB.');
  // Only replace a source string inside the sample manifest. No supplied
  // script, import URL, policy, identity or declaration can replace the host.
  const template=unpack(Uint8Array.from(atob(base.archive),c=>c.charCodeAt(0)));
  template.root.sources['lib.ink']=text;
  const archive=encodeText(jsonText(template));
  const {report}=await sandbox.inspect(archive);
  const entry=report.entries.generate;
  if (report.name!=='sample.'+packageNames[i] || entry?.kind!=='fn' ||
      ['emits','reads','writes'].some(k=>entry.requires[k]?.length!==0))
    throw Error('Keep a pure generate function with no effects.');
  // An explicit local preview pins these exact compiler-inspected bytes.
  // It creates no signed authorization and is never used for remote inputs.
  return {layer:i+1,archive,policy:{package_sha256:report.package_sha256,entries:{generate:{}}}};
}
runCode.onclick=async()=>{
  if (trial || opening || !last || active || job || !changedDraft()) return;
  const attempt={};
  const next=currentDraft(), nextVersion=chosen;
  const scene=last.scene;
  const plan=planFor(scene,true);
  trial=attempt;
  syncEditor();
  let location='Worker';
  try {
    editMessage('Starting a separate worker…');
    const candidate=attempt.worker=await createSandbox({local:true,timeoutMs:15000});
    if (candidate.info.guest_sha256!==guest) throw Error('Unexpected compiler image');
    if (trial!==attempt) return;
    const proposed=[];
    for(const i of [0,1]) {
      const base=bound[i===1?nextVersion:0];
      if (next[i]===base.source) proposed.push(bundled(base));
      else if (next[i]===sources[i] && (i===0 || nextVersion===version)) proposed.push(members[i]);
      else {
        location=i===0?'Fill':'Mosaic';
        editMessage('Checking '+location+'…');
        proposed.push(await author(candidate,i,next[i],base));
        if (trial!==attempt) return;
      }
    }
    location='Generation';
    await candidate.openField(plan,proposed);
    let result;
    do {
      if (trial!==attempt) return;
      const count=result?.receipt.evaluated ?? 0;
      editMessage('Testing '+count+' of '+fieldSize+' cells. The current board is untouched.');
      result=await candidate.generate(plan,{budget:slice,...(result?{
        resume:result.checkpoint,sha256:result.receipt.checkpoint_sha256}:{}),
      });
      if (result.receipt.status==='pending' && (result.receipt.output!==null || result.receipt.evaluated<=count))
        throw Error('Expected a private checkpoint with progress.');
    } while(result.receipt.status==='pending');
    if (trial!==attempt) return;
    location='Host check';
    review(scene,result);
    worker?.close();
    worker=candidate;
    attempt.worker=undefined;
    members=proposed;
    preparedSeed=scene.seed;
    sources=next;
    version=nextVersion;
    history.length=0;
    last={scene,...result};
    layer=2;
    paint();
    meter(result.receipt.evaluated,result.receipt.demanded);
    byId('note').textContent='New rules accepted. All 157 cells passed the host checks.';
    byId('help').querySelector('summary').textContent=different([bound[0].source,bound[version].source],sources)?'How the original rules work':'How the rules work';
    syncControls();
    panel.close();
  } catch(err) {
    if (trial!==attempt) return;
    if (location==='Fill' || location==='Mosaic') showEdit(location==='Fill'?0:1);
    const message=String(err.message??err).slice(0,640);
    trial=undefined;
    syncEditor();
    editMessage(location+' failed. '+message+' The previous board is intact.',true);
    const at=message.match(/lib\.ink:(\d+):(\d+):/);
    if (at && !editor.hidden) {
      const lines=editor.value.split('\n');
      const line=Number(at[1])-1;
      if (line>=0 && line<lines.length) {
        const start=lines.slice(0,line).reduce((n,s)=>n+s.length+1,0);
        const index=start+Math.min(lines[line].length,Math.max(0,Number(at[2])-1));
        editor.focus();
        editor.setSelectionRange(index,start+lines[line].length);
        editor.scrollTop=line*parseFloat(getComputedStyle(editor).lineHeight)-editor.clientHeight/3;
      }
    }
  } finally {
    attempt.worker?.close();
    if (trial===attempt) {trial=undefined;syncEditor();}
  }
};
function closePanel() {
  opening=undefined;
  codeFile.value='';
  trial?.worker?.close();
  trial=undefined;
  clearLinks();
}
panel.addEventListener('cancel',closePanel);
panel.onclose=()=>{if (!panel.open) closePanel();};
byId('close').onclick=()=>{closePanel();panel.close();};
// A small uncompressed ZIP with a fixed set of names. No path is taken
// from an archive, from user-authored text or from a generated row.
function zipProject(files) {
  const body=[],directory=[];
  const u16=n=>[n&255,n>>>8&255];
  const u32=n=>[...u16(n),...u16(n>>>16)];
  const bytes=parts=>new Uint8Array(parts.flat());
  let offset=0, size=0;
  for (const [name,content] of Object.entries(files)) {
    const data=typeof content==='string'?encodeText(content):content;
    const label=encodeText(name);
    let crc=-1;
    for (const n of data) {
      crc^=n;
      for(let i=0;i<8;i++)crc=(crc>>>1)^((crc&1)?0xedb88320:0);
    }
    const shared=[u16(20),u16(0x800),u16(0),u16(0),u16(33),u32(~crc),u32(data.length),u32(data.length),u16(label.length),u16(0)];
    const front=bytes([u32(0x04034b50),...shared]);
    const back=bytes([u32(0x02014b50),u16(20),...shared,u16(0),u16(0),u16(0),u32(0),u32(offset)]);
    body.push(front,label,data);
    directory.push(back,label);
    offset+=front.length+label.length+data.length;
    size+=back.length+label.length;
  }
  const n=u16(Object.keys(files).length);
  const end=bytes([u32(0x06054b50),u16(0),u16(0),n,n,u32(size),u32(offset),u16(0)]);
  return new Blob([...body,...directory,end],{type:'application/zip'});
}
function project() {
  const files={
    'README.md':[
      '# Mosaic project','',
      'This export contains your last accepted local Ink packages and their field. The packages are unsigned.',
      'The included policies describe the local preview only. Review any new source independently before approving it.',
      'Keep a trusted copy of the field digest separately. A receipt beside an unknown field cannot establish trust.','',
      'With the corresponding Ink CLI on PATH, run the following from the extracted folder.','',
      '    ink sandbox generate plan.json --bind 1 fill.inkpkg fill/host-policy.json --bind 2 mosaic.inkpkg mosaic/host-policy.json --isolated --save rebuilt.field','',
      'The fresh field should match board.field. Evaluation counts and change flags can differ on a full rebuild.',
      'For an edit, use a new request with only the changed writes and pass --resume board.field followed by the trusted digest.',
      'Use a new output path for every run. If you change a package, inspect and pin it again and regenerate from scratch.','',
      'Compiler guest SHA-256','',
      guest,'','Field SHA-256','',last.receipt.checkpoint_sha256,'',
      'The file LICENSE-Ink covers the original sample code.','',
    ].join('\n'),
    'LICENSE-Ink':__LICENSE__,
    'board.field':last.checkpoint,
    'receipt.json':jsonText(last.receipt),
    'plan.json':jsonText(planFor(last.scene,true)),
  };
  members.forEach(({archive,policy},i)=>{
    const pkg=unpack(archive), label=packageNames[i];
    files[label+'.inkpkg']=archive;
    files[label+'/ink.json']=jsonText(pkg.root.manifest);
    files[label+'/ink.lock']=jsonText(pkg.lock);
    files[label+'/lib.ink']=pkg.root.sources['lib.ink'];
    files[label+'/host-policy.json']=jsonText(policy);
  });
  return zipProject(files);
}
function download(label,name,contents,type='application/json') {
  const link=document.createElement('a');
  const url=URL.createObjectURL(new Blob([contents],{type}));
  urls.push(url);
  link.href=url;
  link.download=name;
  link.textContent=label;
  byId('downloads').append(link);
}
byId('save').onclick=()=>{
  if (!last || job || active || retry) return;
  const digest=last.receipt.checkpoint_sha256;
  const prefix='mosaic-'+last.scene.seed+'-'+digest.slice(0,8);
  display('Export this field','The project includes both accepted Ink packages, source, the plan, the field and a CLI example. Draft changes are excluded. Keep a separate trusted copy of the digest. It checks integrity and cannot identify a publisher.\n\nField SHA-256\n'+digest);
  download('Project .zip',prefix+'.zip',project(),'application/zip');
  download('Plan .json',prefix+'.plan.json',JSON.stringify(planFor(last.scene,true),null,2)+'\n');
  download('Field .field',prefix+'.field',last.checkpoint,'application/octet-stream');
  download('Receipt .json',prefix+'.receipt.json',JSON.stringify(last.receipt,null,2)+'\n');
};
byId('licenses').onclick=async()=>{
  display('Licenses','Loading bundled notices…');
  try {
    const bytes=Uint8Array.from(atob(byId('legal').textContent),c=>c.charCodeAt(0));
    const docs=await new Response(new Response(bytes).body.pipeThrough(new DecompressionStream('gzip'))).json();
    if (panel.open && byId('panelTitle').textContent==='Licenses') display('Licenses',
      'License texts and notices are included with this file. The Rust notices are shown as plain HTML source.',[
        ['Ink',docs.LICENSE],['Math',docs['notices/LIBM-NOTICE.md']],['Dependencies',docs['notices/dependencies.txt']],
        ['Crates',docs['notices/crates.json']],['Rust',docs['notices/rust-library.html']],
      ]);
  } catch { byId('info').textContent='The notices could not be read. See the notices folder in the Ink kit.'; }
};
choose();
begin(copy(initial),'initial',true);
