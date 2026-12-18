// Exercise only locally built pages. Do not point a browser test at an upload.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

const [html, engine, out] = process.argv.slice(2);
assert(['chromium', 'firefox', 'webkit'].includes(engine));
const engines = createRequire(new URL('../../../bench/gpu/package.json', import.meta.url))('playwright-core');
const launch = {headless: true};
if (engine === 'chromium') {
  launch.chromiumSandbox = true;
  launch.executablePath = process.env.INK_CHROME ??
    (process.platform === 'darwin' ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : undefined);
}

const browser = await engines[engine].launch(launch);
try {
  const context = await browser.newContext({offline: true, acceptDownloads: true});
  const page = await context.newPage();
  const errors = [], network = [];
  page.on('console', message => {
    if (message.type() === 'error') errors.push(message.text().slice(0, 256));
  });
  page.on('pageerror', err => errors.push(err.message.slice(0, 256)));
  page.on('request', request => {
    if (/^https?:/.test(request.url())) network.push(request.url());
  });
  page.setDefaultTimeout(60000);
  const el = selector => page.locator(selector);
  const click = selector => el(selector).click();
  async function settle(state = 'Complete') {
    await page.waitForFunction(s => [s, 'Error'].includes(document.getElementById('state').textContent), state);
    assert.equal(await el('#state').textContent(), state, await el('#error').textContent());
    return page.evaluate(() => ({
      work: Number(document.getElementById('count').textContent),
      values: [...document.querySelectorAll('.tile')].map(b => Number(b.dataset.value)),
    }));
  }
  async function save(name) {
    await click('#save');
    const next = page.waitForEvent('download');
    await page.getByRole('link', {name: 'Project .zip'}).click();
    await (await next).saveAs(join(out, name + '.zip'));
    await click('#close');
  }
  async function preview(rejection) {
    await click('#runCode');
    await page.waitForFunction(() => !document.getElementById('panel').open ||
      document.getElementById('editMessage').dataset.bad === 'true');
    const message = await el('#editMessage').textContent();
    assert.equal(await el('#panel').isVisible(), !!rejection, message);
    if (rejection) assert.match(message, rejection);
    return settle();
  }

  await page.goto(pathToFileURL(resolve(html)).href);
  const first = await settle();
  assert.equal(first.values.length, 70);
  assert.equal(first.work, 157);
  assert.equal(first.values[34], 77);
  assert.notEqual(first.values[35], 0);
  await save('start');
  await click('[aria-label="Pine"]');
  await click('[data-cell="2,1"]');
  const pinned = await settle();
  assert.equal(pinned.work, 4);
  assert.equal(pinned.values[46], 3);
  await click('[data-mode="ban"]');
  await click('[data-cell="2,1"]');
  assert.notEqual((await settle()).values[46], 3);
  await click('#undoBtn');
  assert.deepEqual((await settle()).values, pinned.values);
  await click('[data-move="1,0"]');
  assert.equal((await settle()).work, 15);
  await save('moved');
  await click('#reset');
  assert.deepEqual(await settle(), first);

  // No intermediate rows may leak on a pause, a cancellation or rejection.
  await click('#step');
  assert.deepEqual(await settle('Paused'), {...first, work: 12});
  await click('#step');
  assert.deepEqual(await settle('Paused'), {...first, work: 24});
  await click('#pause');
  assert.deepEqual(await settle(), first);
  await click('#step');
  await settle('Paused');
  await click('#restartBtn');
  assert.deepEqual(await settle(), first);
  await click('#viewCode');
  const editor = el('#editor');
  const mosaic = await editor.inputValue();
  assert.match(mosaic, /fn best\(/);
  const recipe = el('#recipe');
  async function load(name, buffer, expected) {
    await el('#file').setInputFiles({name, mimeType:'text/plain', buffer});
    await page.waitForFunction(() => !document.getElementById('loadCode').disabled);
    assert.match(await el('#editMessage').textContent(), expected);
    assert.deepEqual(await settle(), first);
  }
  await load('wrong.txt', Buffer.from('wrong'), /\.ink source/);
  await load('large.ink', Buffer.alloc(32769, 97), /32 KiB/);
  await load('partial.ink', Buffer.from([0xc3]), /UTF-8/);
  assert.equal(await editor.inputValue(), mosaic);
  // The picker keeps drafts for both versions. A rejected replacement
  // must not displace the existing algorithm or the visible board.
  await editor.fill(mosaic+'// draft\n');
  await recipe.selectOption('2');
  const ranking=await editor.inputValue();
  assert.match(ranking,/gen.search/);
  await recipe.selectOption('1');
  assert.equal(await editor.inputValue(),mosaic+'// draft\n');
  await editor.fill(mosaic);
  await recipe.selectOption('2');
  await editor.fill(ranking+'broken');
  assert.deepEqual(await preview(/Mosaic failed/), first);
  await editor.fill(ranking);
  assert.deepEqual(await preview(), first);
  await save('ranked');
  await click('#viewCode');
  await recipe.selectOption('1');
  assert.deepEqual(await preview(), first);
  await save('restored');
  await click('#viewCode');
  await editor.fill(mosaic + 'broken');
  assert.deepEqual(await preview(/Mosaic failed/), first);
  await editor.fill(mosaic.replace('return authored;', 'return [Row{key:1,words:[1]}];'));
  assert.deepEqual(await preview(/Pin at/), first);
  await editor.fill(mosaic.replace('k!=excluded', 'true').replace('words:[k]', 'words:[0]'));
  assert.deepEqual(await preview(/excluded at/), first);
  await editor.fill(mosaic);
  await page.getByRole('button', {name: 'Fill', exact: true}).click();
  const fill = await editor.inputValue();
  const changed = fill.replace('[50,30,15,5]', '[5,10,15,70]');
  await load('local.ink', Buffer.from(changed), /Loaded local source/);
  assert.equal(await editor.inputValue(),changed);
  page.once('dialog', dialog => dialog.dismiss());
  await el('#file').setInputFiles({name:'second.ink', mimeType:'text/plain', buffer:Buffer.from(fill)});
  await page.waitForFunction(() => !document.getElementById('loadCode').disabled);
  assert.equal(await editor.inputValue(),changed);
  const edited = await preview();
  assert.notDeepEqual(edited.values, first.values);
  assert.equal(edited.values[34], 77);
  await save('edited');
  await click('#viewCode');
  await click('#restoreCode');
  assert.deepEqual(await preview(), first);
  await page.setViewportSize({width: 390, height: 845});
  assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth));
  await click('#viewCode');
  assert(await page.evaluate(() => {
    const dialog = document.getElementById('panel');
    return dialog.scrollWidth <= dialog.clientWidth && dialog.getBoundingClientRect().width <= innerWidth;
  }));
  await click('#close');
  assert.deepEqual(errors, []);
  assert.deepEqual(network, []);
  console.log(JSON.stringify({engine, version: browser.version(), requests: network.length,
    cells: first.work, pin: pinned.work, denied: 4, filesRejected: 3, upgrades: 2}));
} finally {
  await browser.close();
}
