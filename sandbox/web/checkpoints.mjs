// Hosts may implement the three operations on any trusted store. The compare
// and swap must be atomic across writers. Records contain the signed bytes.
export function memoryCheckpoints() {
  const seen = new Map();
  return Object.freeze({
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
  return Object.freeze({
    load: scope => transaction(scope, null, true),
    current: scope => transaction(scope, null),
    commit: (scope, previous, next) => transaction(scope, {previous, next}),
    async close() { (await open).close(); },
  });
}
