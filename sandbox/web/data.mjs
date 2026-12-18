// Reader for the standalone data-only build. The application supplies trusted
// local interfaces, limits and checkpoints. No module path comes from a pack.
import {channel, copyBytes, mib} from './channel.mjs';
export {memoryCheckpoints, indexedDBCheckpoints} from './checkpoints.mjs';

export async function createDataReader({trust, store, api, policy, timeoutMs} = {}) {
  const {info, transport, exclusive, refresh, rotate, admission,
    preflightTransfer, transfer, loadDocument, transferAndSave} =
    await channel({trust, store, timeoutMs}, undefined,
      {api:copyBytes(api, 8*mib), policy:copyBytes(policy, mib)});
  const read = (bytes, pin, document) => exclusive(async () => {
    const input = copyBytes(bytes, 16*mib);
    await admission();
    const checked = await transport.send({op:'read_data', pin, document}, input);
    await admission();
    return checked;
  });
  return Object.freeze({
    info: Object.freeze(info),
    refresh: catalog => exclusive(() => refresh(catalog)),
    rotate: (bytes, latest) => exclusive(() => rotate(bytes, latest)),
    read: (bytes, pin) => read(bytes, pin, false),
    document: (bytes, pin) => read(bytes, pin, true),
    preflightTransfer, transfer, loadDocument, transferAndSave,
    get closed() { return transport.closed; },
    close: () => transport.close(),
  });
}
