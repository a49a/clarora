import { newVaultId } from '../data/vault';
import type { ObjectStorage } from './objectStorage';

type Pin = { expires_at: string; objects: string[]; snapshot: string };
type Catalog = {
  format_version: number;
  vault_id: string;
  epoch: number;
  snapshots: Record<string, unknown>;
  blobs: Record<string, unknown>;
  pins: Record<string, Pin>;
  sync_head: unknown;
  retired_legacy: string[];
  garbage: Record<string, unknown>;
};

async function readCatalog(store: ObjectStorage, signal?: AbortSignal) {
  const result = await store.requestObject('GET', store.key('v3/catalog.json'), {}, undefined, undefined, signal);
  if (result.status === 404) return null;
  if (result.status !== 200 || !result.etag) throw new Error('无法读取备份目录');
  const catalog = JSON.parse(result.text) as Catalog;
  const record = (value: unknown) => value && typeof value === 'object' && !Array.isArray(value);
  if (![3, 4].includes(catalog.format_version) || !/^[a-z0-9-]{1,128}$/.test(catalog.vault_id) ||
      !Number.isSafeInteger(catalog.epoch) || catalog.epoch < 0 ||
      !record(catalog.snapshots) || !record(catalog.blobs) || !record(catalog.pins) || !record(catalog.garbage) ||
      !Array.isArray(catalog.retired_legacy)) {
    throw new Error('备份目录格式不受支持');
  }
  return { catalog, etag: result.etag };
}

function active(catalog: Catalog, snapshot: string, object: string): boolean {
  return !catalog.retired_legacy.includes(snapshot) &&
    ![snapshot, object].some(key => Object.prototype.hasOwnProperty.call(catalog.garbage, key));
}

export async function availableBackupAttachments(store: ObjectStorage, signal?: AbortSignal) {
  if (store.config.provider !== 's3') throw new Error('当前存储无法锁定备份版本');
  const result = await readCatalog(store, signal);
  return (snapshot: string, object: string) => !result || active(result.catalog, snapshot, object);
}

/** Honor the same catalog lease that desktop retention uses for v2 snapshots. */
export async function withBackupPin<T>(store: ObjectStorage, snapshot: string, object: string, action: () => Promise<T>): Promise<T> {
  if (store.config.provider !== 's3') throw new Error('当前存储无法锁定备份版本');

  const key = store.key('v3/catalog.json');
  const id = newVaultId();
  const probe = store.key(`v3/probes/${id}`);
  const create = await store.requestObject('PUT', probe, {}, '{}', { name: 'if-none-match', value: '*' });
  if (create.status < 200 || create.status >= 300) throw new Error('无法锁定备份版本');
  try {
    const duplicate = await store.requestObject('PUT', probe, {}, '{}', { name: 'if-none-match', value: '*' });
    const stale = await store.requestObject('PUT', probe, {}, '{}', { name: 'if-match', value: '"clarora-invalid-etag"' });
    if (duplicate.status !== 412 || stale.status !== 412) throw new Error('存储不支持安全锁定备份版本');
  } finally {
    await store.requestObject('DELETE', probe).catch(() => {});
  }

  const mutate = async (acquire: boolean) => {
    for (let attempt = 0; attempt < 8; attempt++) {
      const result = await readCatalog(store);
      if (!result && !acquire) return;
      const catalog: Catalog = result?.catalog ?? {
        // This is the desktop v3 catalog schema, including its initial epoch.
        // Desktop v4 also accepts it and can publish either snapshot format.
        format_version: 3, vault_id: newVaultId(), epoch: 0, snapshots: {},
        blobs: {}, pins: {}, sync_head: null, retired_legacy: [], garbage: {},
      };
      for (const [key, pin] of Object.entries(catalog.pins)) {
        if (Date.parse(pin.expires_at) <= Date.now()) delete catalog.pins[key];
      }
      if (acquire) {
        if (!active(catalog, snapshot, object)) throw new Error('该备份版本已清理，请重新检查');
        catalog.pins[id] = { expires_at: new Date(Date.now() + 24 * 60 * 60 * 1000).toISOString(), objects: [object], snapshot };
      } else {
        if (!catalog.pins[id]) return;
        delete catalog.pins[id];
      }
      const condition = result ? { name: 'if-match', value: result.etag } : { name: 'if-none-match', value: '*' };
      const updated = await store.requestObject('PUT', key, {}, JSON.stringify(catalog), condition);
      if (updated.status >= 200 && updated.status < 300) return;
      if (![409, 412].includes(updated.status)) throw new Error('无法更新备份目录');
    }
    throw new Error('其他设备正在更新备份，请稍后重试');
  };

  await mutate(true);
  try {
    return await action();
  } finally {
    await mutate(false).catch(() => {});
  }
}
