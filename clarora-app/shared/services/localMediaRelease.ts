import {
  completeListeningRelease, exportVaultData, getListeningAudioFiles, getListeningRelease,
  listLocalVideos, listPendingListeningReleases, prepareListeningRelease, reconnectListeningMedia,
} from '../data/database';
import { availableBackupAttachments, withBackupPin } from './backupPin';
import { listBackups, mapVaultMedia, readBackupManifest } from './librarySync';
import { withLibraryOperation } from './libraryOperation';
import { loadStorageConfig, ObjectStorage, validateStorageConfig } from './objectStorage';
import {
  FileSystem, installManagedMedia, inspectManagedMedia, isManagedMediaPlaying, mediaFileHash, mediaPathIdentity,
} from './platform';

type Proof = {
  id: string;
  uri: string;
  stamp: string;
  bytes: number;
  hash: string;
  scope: string;
  version: string;
  date: string;
  key: string;
};

export type MediaReleasePreview =
  | { state: 'eligible'; proof: Proof }
  | { state: 'released'; date: string }
  | { state: 'missing' | 'protected' | 'playing' | 'unbacked' | 'unverified' | 'cannotPin' };

export function formatMediaBytes(bytes: number): string {
  if (bytes >= 1048576) return `${(bytes / 1048576).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function storageScope(store: ObjectStorage): string {
  const { provider, endpoint, bucket, prefix } = store.config;
  return JSON.stringify([provider, endpoint, bucket, prefix]);
}

async function hasSharedMedia(path: string): Promise<boolean> {
  const data = await exportVaultData();
  const identity = mediaPathIdentity(path);
  const samePath = (uri: string) => mediaPathIdentity(uri) === identity;
  let uses = 0;
  await mapVaultMedia(data, async uri => {
    if (samePath(uri)) uses++;
    return uri;
  });
  const hasVideoReference = (await listLocalVideos()).some(row => samePath(row.video_uri) || samePath(row.subtitle_uri));
  return uses !== 1 || hasVideoReference;
}

async function readAudioAttachment(store: ObjectStorage, version: string, id: string, signal?: AbortSignal) {
  const manifest = await readBackupManifest(store, version, signal);
  const reference = manifest.data.listening_audios.find(row => row.id === id)?.audio_uri;
  const key = typeof reference === 'string' ? manifest.files[reference] : undefined;
  return { key, date: manifest.createdAt };
}

async function reconcilePending(): Promise<void> {
  for (const row of await listPendingListeningReleases()) {
    // A completed unlink leaves no file at the recorded path. If it still
    // exists, this operation was interrupted before unlink and can roll back.
    try {
      const record: Proof = JSON.parse(row.proof);
      const local = await inspectManagedMedia(record.uri);
      if (local && await mediaFileHash(local.path) === record.hash) {
        await reconnectListeningMedia(row.audio_id, record.uri);
      } else if (!local) {
        await completeListeningRelease(row.audio_id);
      }
    } catch {
      // A failed check leaves the recovery row intact for the next attempt.
    }
  }
}

export function resumePendingMediaRelease(): Promise<void> {
  return withLibraryOperation(reconcilePending);
}

export function previewMediaRelease(id: string, signal?: AbortSignal): Promise<MediaReleasePreview> {
  return withLibraryOperation(async () => {
    await reconcilePending();
    const files = await getListeningAudioFiles(id);
    if (!files?.audio_uri) {
      const record = await getListeningRelease(id);
      return record ? { state: 'released', date: (JSON.parse(record.proof) as Proof).date } : { state: 'missing' };
    }
    const uri = files.audio_uri;
    if (isManagedMediaPlaying(uri)) return { state: 'playing' };
    const stat = await inspectManagedMedia(uri).catch(() => undefined);
    if (stat === undefined || (stat && (!stat.canRelease || stat.links !== 1 || stat.bytes <= 0 || await hasSharedMedia(stat.path)))) return { state: 'protected' };
    if (!stat) return { state: 'missing' };
    try {
      const config = await loadStorageConfig();
      if (!config.endpoint || !config.bucket) return { state: 'unbacked' };
      const store = new ObjectStorage(config);
      if (config.provider !== 's3') return { state: 'cannotPin' };
      const available = await availableBackupAttachments(store, signal);
      const hash = await mediaFileHash(uri);
      let hadError = false;
      for (const backup of await listBackups(store, signal)) {
        if (signal?.aborted) return { state: 'unverified' };
        try {
          const { key, date } = await readAudioAttachment(store, backup.key, id, signal);
          if (!key || !available(backup.key, key) || await store.fileHash(key, stat.bytes, signal) !== hash) continue;
          return { state: 'eligible', proof: {
            id, uri, stamp: stat.stamp, bytes: stat.bytes, hash, scope: storageScope(store), version: backup.key, key, date,
          } };
        } catch {
          hadError = true;
        }
      }
      return { state: hadError ? 'unverified' : 'unbacked' };
    } catch {
      return { state: 'unverified' };
    }
  });
}

export function releaseLocalMedia(proof: Proof): Promise<number> {
  return withLibraryOperation(async () => {
    const { id, uri, stamp, version, key, hash } = proof;
    const store = new ObjectStorage(await loadStorageConfig());
    if (storageScope(store) !== proof.scope) throw new Error('存储目标已切换，请重新检查');
    return withBackupPin(store, version, key, async () => {
      const remote = await readAudioAttachment(store, version, id);
      if (remote.key !== key || await store.fileHash(key, proof.bytes) !== hash) {
        throw new Error('暂时无法验证备份，本机文件已保留');
      }
      const stat = await inspectManagedMedia(uri);
      if (!stat || !stat.canRelease || stat.links !== 1 || stat.stamp !== stamp || await hasSharedMedia(stat.path) || await mediaFileHash(uri) !== hash
          || (await getListeningAudioFiles(id))?.audio_uri !== uri || isManagedMediaPlaying(uri)) {
        throw new Error('音频已改变或正在使用，请重新检查');
      }
      if (storageScope(new ObjectStorage(await loadStorageConfig())) !== proof.scope) {
        throw new Error('存储目标已切换，请重新检查');
      }
      await prepareListeningRelease(id, uri, JSON.stringify(proof));
      try {
        if (storageScope(new ObjectStorage(await loadStorageConfig())) !== proof.scope) {
          throw new Error('存储目标已切换，请重新检查');
        }
        await inspectManagedMedia(uri, stamp);
      } catch (error) {
        await reconnectListeningMedia(id, uri);
        throw error;
      }
      // The recovery proof is durable before unlink; a restart can finish the
      // pending record if updating the status here is interrupted.
      await completeListeningRelease(id).catch(() => {});
      return stat.bytes;
    });
  });
}

export function restoreReleasedMedia(id: string): Promise<void> {
  return withLibraryOperation(async () => {
    await reconcilePending();
    const record = await getListeningRelease(id);
    if (!record) throw new Error('未找到该音频的恢复记录');
    const proof: Proof = JSON.parse(record.proof);
    const root = `${await FileSystem.getDocumentDirectoryAsync()}Clarora/RestoreMedia`;
    await FileSystem.makeDirectoryAsync(root);
    // A stable staging name lets a retry remove an interrupted download or
    // the second link remaining after a crash between install and reconnect.
    const staged = `${root}/${proof.hash}`;
    const cleanStage = async () => {
      if (await inspectManagedMedia(staged)) await FileSystem.deleteAsync(staged);
    };
    const existing = await inspectManagedMedia(proof.uri);
    if (existing) {
      if (await mediaFileHash(existing.path) !== proof.hash) throw new Error('原路径已被其他文件占用');
      await cleanStage();
      await reconnectListeningMedia(id, proof.uri);
      return;
    }
    const config = await loadStorageConfig();
    validateStorageConfig(config);
    const store = new ObjectStorage(config);
    if (storageScope(store) !== proof.scope) throw new Error('请切回保存该备份的存储配置');
    const remote = await readAudioAttachment(store, proof.version, id);
    if (remote.key !== proof.key) throw new Error('备份版本已变化或不可用');
    try {
      await store.getFile(proof.key, staged);
      const stat = await inspectManagedMedia(staged);
      if (!stat || await mediaFileHash(stat.path) !== proof.hash) throw new Error('备份附件校验失败');
      await installManagedMedia(proof.uri, stat.path);
    } finally {
      await cleanStage();
    }
    await reconnectListeningMedia(id, proof.uri);
  });
}
