// Decode every mapping with Node's independent version 3 reader. Only reads
// the requested generated artifacts and their adjacent .map files.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {SourceMap} from 'node:module';
import {join,relative,resolve,sep} from 'node:path';

const paths = process.argv.slice(2);
const app = paths[0] === '--app' ? paths.splice(0,2)[1] : null;
if (!paths.length) throw Error('usage: node tools/verify_source_maps.mjs [--app BUNDLE] ARTIFACT ...');
for (const path of paths) {
  const child = app && relative(resolve(app),resolve(path));
  if (app) assert(child && !child.startsWith('..' + sep), 'artifact outside bundle');
  const sidecar = app && !child.startsWith('debug' + sep) ? join(app, 'debug', child) : path;
  const map = JSON.parse(readFileSync(sidecar + '.map', 'utf8'));
  const bytes = readFileSync(path);
  const {artifact_sha256, entries, target} = map.x_ink;
  assert.equal(artifact_sha256, createHash('sha256').update(bytes).digest('hex'), path);
  assert.equal(map.version, 3);
  const reader = new SourceMap(map);
  const sources = map.sourcesContent.map(text => text.split('\n'));
  const lines = ['wasm32','spirv'].includes(target) ? null : bytes.toString('utf8').split('\n');
  assert(entries.length, 'no mappings in ' + path);
  let calls = 0;
  for (const [i, row] of entries.entries()) {
    const name = map.names[row.name];
    const match = reader.findEntry(...row.generated);
    assert.deepEqual([match.generatedLine, match.generatedColumn], row.generated);
    assert.deepEqual([match.originalLine, match.originalColumn], row.original);
    assert.equal(match.originalSource, map.sources[row.source]);
    assert.equal(match.name, name);
    if (row.kind === 'shader') {
      const [y,x] = row.original;
      assert(sources[row.source][y].slice(x).startsWith(name.split('.').at(-1)));
      const [line,col] = row.generated;
      if (target === 'spirv') {
        assert.equal(line, 0);
        assert.equal(bytes.readUInt16LE(col), 54); // OpFunction
      } else {
        const text = lines[line].slice(col);
        if (target === 'wgsl') assert(text.startsWith(row.linked));
        else if (target === 'glsl') assert(text.startsWith('main('));
        else assert.match(text, /^[a-zA-Z_]\w*\s*\(/);
      }
    }
    if (row.kind !== 'call') continue;
    calls++;
    const [line, start] = row.generated;
    const [endLine, end] = row.generated_end;
    assert(line === endLine && end > start);
    const [y, x] = row.original;
    assert.equal(row.original_end[0], y);
    assert.equal(sources[row.source][y].slice(x, row.original_end[1]), name.split('.').at(-1));
    if (lines) {
      assert.equal(lines[line][end], '(');
      const token = lines[line].slice(start, end);
      if (target === 'rust') {
        assert.match(token, /^(?:function|action|keep)_l_/);
        assert(token.endsWith('_l_' + row.linked));
      } else {
        assert.match(token, /^__fn\d+$/);
      }
    } else {
      assert.equal(line, 0);
      assert.equal(bytes[start], 0x10);
      assert(end <= bytes.length && end > start + 1);
      assert(bytes.subarray(start + 1, end - 1).every(b => b & 128));
      assert.equal(bytes[end - 1] & 128, 0);
    }
    const inside = reader.findEntry(line, end - 1);
    assert.deepEqual([inside.originalLine, inside.originalColumn], row.original);
    assert.equal(inside.name, name);
    const next = entries[i + 1]?.generated;
    if (!next || next[0] !== line || next[1] !== end) {
      assert.equal(reader.findEntry(line, end).originalSource, undefined, 'call extends past its end');
    }
  }
  console.log(JSON.stringify({path, target, entries: entries.length, calls}));
}
