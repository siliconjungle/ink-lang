// Local fixtures only. Generate keys in a fresh private directory. Pass only
// the allowlisted public releases, host configuration and signed heads out.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';

export function publicFixture(binary,expected,ttl=86400) {
  const temp = mkdtempSync(join(tmpdir(),'ink-transfer-'));
  const file = n => join(temp,n);
  const read = n => readFileSync(file(n));
  const readJson = n => JSON.parse(read(n));
  const write = (n,v) => writeFileSync(file(n),JSON.stringify(v),{flag:'wx'});
  const b64 = n => read(n).toString('base64');
  const sha = data => createHash('sha256').update(data).digest('hex');
  try {
    const ink = (...args) => execFileSync(resolve(binary),args,{encoding:'utf8',timeout:90000}).trim();
    const registry = (...args) => ink('registry',...args);
    const origin = file('public'), operator = file('operator'), auth = ['--root',operator];
    registry('keygen',operator);
    registry('init',origin,'--id','example.transfers',...auth,'-o',file('trust'),'--ttl',String(ttl));
    function grant(name,key) {
      const pub = registry('keygen',file(key));
      registry('grant',origin,name,pub,...auth);
      return pub;
    }
    function publish(key,name) {
      const sig = file(name+'.sig');
      registry('sign',file(name),'--key',file(key),'-o',sig);
      registry('publish',origin,file(name),'--signature',sig,...auth);
    }
    const codeAuthor=grant('sample.migrations','code-author');
    const dataAuthor=grant('sample.readings','data-author');
    assert.notEqual(codeAuthor,dataAuthor);
    const metadata=JSON.parse(ink('package','pack','examples/packages/migrate','-o',file('converter')));
    assert.equal(metadata.archive_sha256,expected.package_sha256);
    const transport=sha(read('converter'));
    assert.equal(transport,expected.archive_sha256);
    assert.notEqual(transport,expected.package_sha256);
    publish('code-author','converter');
    for (const [name,dir] of [['old','packages/counter'],['label','transfers/labels'],['new','transfers/next']]) {
      ink('package','api','examples/'+dir,'-o',file(name));
    }
    write('input',[readJson('old'),readJson('label')]);
    const rule = JSON.parse(readFileSync('examples/data/counter-policy.json'));
    const id = rule.types[0].type_id, tag='ink:optional.labels/v1/Tag';
    rule.types.push({type_id:tag,schema:7,role:'component',max_records:1});
    write('policy',rule);
    const counter=(key,value,links=[])=>({key,type_id:id,schema:1,value:{value},links});
    const n=expected.migrations_per_transfer;
    const items=[
      {key:'tag',type_id:tag,schema:7,links:['item-0'],value:{label:12}},
      counter('unselected',900),
      ...Array.from({length:n},(_,i)=>counter('item-'+i,i+1,[i+1===n?'tag':'item-'+(i+1)])),
    ];
    for (const [name,version,content] of [['pack','1.0.0',items],['base','1.0.1',[counter('local',0)]]]) {
      write(name+'.json',content);
      registry('pack-data',file('input'),file('policy'),version,file(name+'.json'),'-o',file(name));
      publish('data-author',name);
    }
    assert.equal(sha(read('pack')),expected.pack_sha256);
    const catalog=b64('public/catalog.json');
    registry('revoke',origin,'publisher',dataAuthor,...auth);
    const dataRevoked=b64('public/catalog.json');
    registry('revoke',origin,'publisher',codeAuthor,...auth);
    return {
      catalog,dataRevoked,transport,codeRevoked:b64('public/catalog.json'),
      trust:readJson('trust'),codeAuthor,dataAuthor,expected,
      config:{data_policy:rule,targets:{[id]:2},required:[id],preserve_unknown:true,step_budget:n},
      input:b64('input'),next:b64('new'),policy:b64('policy'),id,
      archive:b64('converter'),pack:b64('pack'),base:b64('base'),basePin:sha(read('base')),
    };
  } finally {
    rmSync(temp,{recursive:true,force:true});
  }
}
