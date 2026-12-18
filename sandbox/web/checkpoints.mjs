// Hosts may implement the three operations on any trusted store. The compare
// and swap must be atomic across writers. Records contain the signed bytes.
// Catalog scopes are strings. Compound keys keep local documents in the
// same transaction domain without changing an existing v1 database.
function documentKey(scope, slot) {
  if (typeof scope !== 'string' || typeof slot !== 'string' || slot.length < 1 ||
      slot.length > 256 || slot.includes('\0')) throw Error('Invalid document slot');
  return [scope, slot];
}
function recordBytes(record, backup) {
  if (record === undefined) return null;
  const value = backup ? record?.backup : record?.current;
  if (backup && value === null) return null;
  if (!(value instanceof Uint8Array) || !value.length || value.length > 8*1024*1024) {
    throw Error('Invalid stored document');
  }
  return value;
}
function matchesBase(record, expected) {
  const value = recordBytes(record, false);
  if (value === null || expected === null) return value === expected;
  if (value.length !== expected.length) return false;
  for (let i=0; i<value.length; i++) if (value[i] !== expected[i]) return false;
  return true;
}
function admitHead(head, change) {
  if (!head || head.signature !== change.signature) throw Error('Catalog checkpoint changed before saving');
  if (!(head.catalog instanceof Uint8Array) || !head.catalog.length ||
      !Number.isSafeInteger(head.observed) || head.observed < 0 ||
      head.observed > Math.floor(Date.now()/1000)) throw Error('Invalid checkpoint at save');
}

export function memoryCheckpoints() {
  const seen = new Map(), documents = new Map();
  return Object.freeze({
    async loadDocument(scope, slot, backup) {
      const key = JSON.stringify(documentKey(scope, slot));
      return recordBytes(documents.get(key), backup)?.slice() ?? null;
    },
    async commitDocument(scope, slot, change) {
      const key = JSON.stringify(documentKey(scope, slot));
      const record = documents.get(key);
      if (!matchesBase(record, change.previous)) return false;
      const next = {current:change.document.slice(), backup:record?.current ?? null};
      admitHead(seen.get(scope), change);
      change.guard();
      documents.set(key, next);
      return true;
    },
    async load(scope) { return structuredClone(seen.get(scope) ?? null); },
    async current(scope) { return seen.get(scope)?.signature ?? null; },
    async commit(scope, previous, next) {
      if ((seen.get(scope)?.signature ?? null) !== previous) return false;
      if ((next.observed ?? 0) < (seen.get(scope)?.observed ?? 0)) return false;
      seen.set(scope, structuredClone(next));
      return true;
    },
  });
}

export function indexedDBCheckpoints(database) {
  if (typeof database !== 'string' || !database.length) throw Error('Supply a checkpoint database name');
  const open = new Promise((resolve, reject) => {
    const req = indexedDB.open(database, 1);
    req.onupgradeneeded = () => {
      req.result.createObjectStore('catalogs');
      req.result.createObjectStore('signatures');
    };
    req.onerror = () => reject(req.error);
    req.onblocked = () => reject(Error('Checkpoint database is blocked'));
    req.onsuccess = () => {
      const db = req.result;
      db.onversionchange = () => db.close();
      resolve(db);
    };
  });
  async function transaction(scope, update, readCatalog = false) {
    const db = await open;
    return new Promise((resolve, reject) => {
      const tx = db.transaction(['catalogs', 'signatures'], update ? 'readwrite' : 'readonly');
      const signatures = tx.objectStore('signatures'), catalogs = tx.objectStore('catalogs');
      let result;
      tx.oncomplete = () => resolve(result);
      tx.onabort = () => reject(tx.error ?? Error('Checkpoint transaction aborted'));
      const lookup = signatures.get(scope);
      lookup.onsuccess = () => {
        const signature = lookup.result ?? null;
        if (update && signature !== update.previous) { result = false; return; }
        if (update || readCatalog) {
          const blob = catalogs.get(scope);
          blob.onsuccess = () => {
            if ((signature === null) !== (blob.result === undefined)) { tx.abort(); return; }
            // V1 caches contain just the signed bytes.
            const previous = blob.result instanceof Uint8Array ? {catalog:blob.result} : blob.result;
            if (!update) { result = signature === null ? null : {...previous,signature}; return; }
            if ((update.next.observed ?? 0) < (previous?.observed ?? 0)) { result = false; return; }
            signatures.put(update.next.signature, scope);
            catalogs.put({catalog:update.next.catalog,observed:update.next.observed}, scope);
            result = true;
          };
        } else result = signature;
      };
    });
  }
  async function documentTransaction(scope, slot, backup, change) {
    const key = documentKey(scope, slot);
    const db = await open;
    return new Promise((resolve, reject) => {
      const tx = db.transaction(['catalogs','signatures'], change ? 'readwrite' : 'readonly');
      const catalogs = tx.objectStore('catalogs');
      const record = catalogs.get(key);
      let result, failure;
      tx.oncomplete = () => resolve(result);
      tx.onabort = () => reject(failure ?? tx.error ?? Error('Document transaction aborted'));
      // Queue all reads immediately. No await or application review is
      // allowed between the guard and the write in this transaction.
      const signature = change && tx.objectStore('signatures').get(scope);
      const head = change && catalogs.get(scope);
      (head || record).onsuccess = () => {
        try {
          if (!change) {
            result = recordBytes(record.result, backup);
            return;
          }
          if (!matchesBase(record.result, change.previous)) { result = false; return; }
          const next = {current:change.document, backup:record.result?.current ?? null};
          admitHead({...head.result, signature:signature.result}, change);
          change.guard();
          catalogs.put(next, key);
          result = true;
        } catch (error) {
          failure = error;
          tx.abort();
        }
      };
    });
  }
  return Object.freeze({
    loadDocument: (scope, slot, backup) => documentTransaction(scope, slot, backup),
    commitDocument: (scope, slot, change) => documentTransaction(scope, slot, false, change),
    load: scope => transaction(scope, null, true),
    current: scope => transaction(scope, null),
    commit: (scope, previous, next) => transaction(scope, {previous, next}),
    async close() { (await open).close(); },
  });
}
