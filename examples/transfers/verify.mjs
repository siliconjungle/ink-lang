// Exercise the same self-contained file on each browser without a server.
// Use a new scratch directory per run and verify the exact downloaded bytes.
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {join,resolve} from 'node:path';
import {readFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {pathToFileURL} from 'node:url';
import assert from 'node:assert/strict';
const engines=createRequire(join(process.cwd(),'bench/gpu/package.json'))('playwright-core');
const [input,...list]=process.argv.slice(2);
const supported=['chromium','firefox','webkit'];
if(!input || list.some(name=>!supported.includes(name))){
  throw Error('usage: node examples/transfers/verify.mjs PAGE.html [chromium firefox webkit]');
}
if(!list.length)list.push(...supported);
const url=pathToFileURL(resolve(input)).href;

const hash=b=>createHash('sha256').update(b).digest('hex');
const ref=JSON.parse(readFileSync('examples/transfers/reference.json'));
const previousHash='0ebed6528f30b84b1d03a6ae61ed98d1e315228e01049bed6d8dd211de6a6ee4';
for(const name of list){
 const launch={headless:true};
 if(name==='chromium'){
   launch.chromiumSandbox=true;
   launch.executablePath=process.env.INK_CHROME ??
     (process.platform==='darwin'?'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome':undefined);
 }
 const browser=await engines[name].launch(launch);
 const scratch=mkdtempSync(join(tmpdir(),'ink-transfer-test-'));
 try{
  const c=await browser.newContext({viewport:{width:1390,height:910},offline:true,acceptDownloads:true});
  const p=await c.newPage();
  const problems=[],requests=[];
  p.on('pageerror',e=>problems.push(e.message));
  p.on('console',e=>{if(e.type()==='error')problems.push(e.text());});
  p.on('request',r=>{if(!/^(file:|blob:|data:)/.test(r.url()))requests.push(r.url());});
  const q=id=>p.locator('#'+id);
  const value=id=>q(id).textContent();
  const click=id=>q(id).click();
  const wait=async s=>p.waitForFunction(s=>document.body.dataset.state===s,s,{timeout:12000});
  const state=()=>p.evaluate(()=>[document.body.dataset.state,document.querySelector('#status').textContent]);
  const layout=async tag=>{
    await p.evaluate(()=>new Promise(ok=>requestAnimationFrame(()=>requestAnimationFrame(ok))));
    assert(await p.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth &&
      [...document.querySelectorAll('dialog[open]')].every(d=>d.scrollWidth<=d.clientWidth+1)),tag+' overflow');
  };
  p.setDefaultTimeout(5500);
  const download=async id=>{
    const [item]=await Promise.all([p.waitForEvent('download'),click(id)]);
    assert(!(await item.failure()));
    const file=join(scratch,id);
    // Ignore the suggested filename. This test only reads the downloaded bytes.
    await item.saveAs(file);
    return readFileSync(file);
  };
  await p.goto(url);
  await p.waitForFunction(()=>['error','ready','blocked'].includes(document.body.dataset.state),null,{timeout:12000});
  await layout('home');
  assert.equal((await state())[0],'ready',JSON.stringify(await state()));
  assert.equal(await value('total'),'34 records');
  await click('run');await wait('reviewing');await layout('review');
  assert.deepEqual(JSON.parse(await value('before')),{value:1});
  assert.deepEqual(JSON.parse(await value('after')),{total:1,archived:false});
  await q('record').selectOption('tag');
  assert.equal(await value('before'),await value('after'));
  await click('approve');await wait('accepted');await layout('accepted');
  assert.equal(await value('saveHash'),ref.published_sha256);
  {
    const doc=await download('saveDoc');
    assert.equal(hash(doc),ref.published_sha256);
    assert.equal(doc.length,ref.published_bytes);
    const receipt=JSON.parse(await download('saveProof'));
    assert.equal(receipt.document_sha256,ref.published_sha256);
    assert.equal(receipt.source.release.sha256,ref.pack_sha256);
    assert.equal(receipt.converters[0].receipt.release.sha256,ref.archive_sha256);
    assert.equal(receipt.converters[0].package_sha256,ref.package_sha256);
    assert.equal(receipt.items.length,33);
    assert.equal(receipt.upgraded.length,32);
    assert.equal(receipt.previous_sha256,previousHash);
  }
  await click('reset');await wait('ready');
  await p.setViewportSize({width:390,height:844});await layout('mobile');

  await click('less');await wait('blocked');
  assert.equal(await q('run').isEnabled(),false);
  assert.match(await value('status'),/Raise the budget by 1/);
  await q('budget').fill('32');await q('budget').press('Enter');await wait('ready');
  await click('run');await wait('reviewing');await layout('mobile-review');
  await click('revoke');await wait('revoked');await layout('revoked');
  const original=await download('saveDoc');
  const previous=hash(original);
  assert.equal(previous,previousHash);
  assert.equal(await q('saveProof').isVisible(),false);
  await click('details');assert.match(await value('trustText'),/withdrawn/);
  await p.keyboard.press('Escape');
  await click('again');await wait('ready');
  await q('root').selectOption('unselected');await wait('ready');
  assert.equal(await value('total'),'2 records');
  await click('run');await wait('reviewing');
  assert.deepEqual(JSON.parse(await value('after')),{total:900,archived:false});
  await click('decline');await wait('declined');
  assert.equal(await value('saveHash'),previous);
  await click('again');await wait('ready');
  await p.setViewportSize({width:330,height:710});await layout('small');
  await click('plain');await wait('ready');
  assert.equal(await q('budget').isVisible(),false);
  await click('run');await wait('reviewing');
  assert.equal(await value('before'),await value('after'));
  await click('approve');await wait('accepted');
  const raw=await value('saveHash');
  assert.equal(raw,'ec2e7c49b8f6244b7ae94a5ff6c0ea93ddb935264b5e4496dc2513bf52ac33ef');
  await click('again');await wait('ready');
  await p.setViewportSize({width:1240,height:780});
  await q('root').selectOption('all');await wait('blocked');
  assert.equal(await value('total'),'35 records');
  await click('more');await wait('ready');
  await click('run');await wait('reviewing');
  await p.keyboard.press('Escape');await wait('declined');
  assert.equal(await value('saveHash'),previous);
  await click('again');await wait('ready');
  await p.locator('#graph [data-key="tag"]').click();await wait('ready');
  assert.equal(await q('root').inputValue(),'tag');
  await click('run');await wait('reviewing');
  assert.equal(await value('before'),await value('after'));
  await click('approve');await wait('accepted');
  assert.equal(await value('saveHash'),ref.published_sha256);
  await click('source');await layout('ink');
  const src=await download('saveCode');
  assert.deepEqual(src,readFileSync('examples/packages/migrate/migration.ink'));
  const notices=await download('notices');
  assert.equal(notices.toString('ascii',0,2),'PK');
  await p.keyboard.press('Escape');await click('help');
  assert.match(await value('helpPanel'),/temporary checkpoint/);
  await p.keyboard.press('Escape');
  assert.deepEqual(problems,[]);
  assert.deepEqual(requests,[]);
  const result={engine:name,version:browser.version(),offline:true,
    page_sha256:hash(readFileSync(new URL(url))),signed_accepted:ref.published_sha256,
    preserved_on_revoke:previous,preserved_on_reject:previous,without_compiler:raw,
    blocked_step_budgets:[31,32],checked_widths:[1390,390,330,1240],
    signed_source:hash(src),notices_sha256:hash(notices),errors:problems,network_requests:requests};
  console.log(JSON.stringify(result));
 }finally{
   try{await browser.close();}
   finally{rmSync(scratch,{recursive:true,force:true});}
 }
}
