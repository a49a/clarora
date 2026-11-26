const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const loader = require('./helpers/load-ts.cjs');
const ROOT = path.join(__dirname, '..');

function setup() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'clarora-video-import-'));
  const native = new DatabaseSync(path.join(dir, 'clarora.db'));
  // Simulate the pre-feature videos table and a legacy local row.
  native.exec("CREATE TABLE videos (id TEXT PRIMARY KEY, name TEXT NOT NULL, video_uri TEXT NOT NULL UNIQUE, subtitle_uri TEXT NOT NULL DEFAULT '', opened_at TEXT NOT NULL DEFAULT (datetime('now')), created_at TEXT NOT NULL DEFAULT (datetime('now')))");
  native.exec("INSERT INTO videos(id,name,video_uri) VALUES('legacy','Legacy','file:///Documents/videos/legacy.mp4')");
  const executeSql = (sql, params = []) => {
    const head = sql.trim().slice(0, 6).toUpperCase();
    if (head === 'SELECT' || head === 'PRAGMA') {
      return [{ rows: { raw: () => native.prepare(sql).all(...params) } }];
    }
    native.prepare(sql).run(...params);
    return [{ rows: { raw: () => [] } }];
  };
  const sqlite = {
    enablePromise: () => {},
    openDatabase: async () => ({
      executeSql,
      async transaction(fn) {
        native.exec('BEGIN');
        const tx = { executeSql };
        try { await fn(tx); native.exec('COMMIT'); } catch (error) { native.exec('ROLLBACK'); throw error; }
      },
    }),
  };
  const api = loader({
    'react-native': { Platform: { OS: 'ios' } },
    '../services/sqlite': { default: sqlite, ...sqlite },
  })(path.join(ROOT, 'shared', 'data', 'database.ts'));
  const rows = (sql, params = []) => native.prepare(sql).all(...params).map(row => ({ ...row }));
  return { api, rows, dir };
}

test('legacy videos table migrates in place and keeps local rows playable', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const columns = s.rows('PRAGMA table_info(videos)').map(row => row.name);
  for (const name of ['source_platform', 'source_id', 'source_part', 'source_url', 'import_state', 'source_key']) {
    assert.ok(columns.includes(name), `missing ${name}`);
  }
  const legacy = await s.api.getLocalVideo('legacy');
  assert.equal(legacy.import_state, 'ready');
  assert.equal(legacy.video_uri, 'file:///Documents/videos/legacy.mp4');
});

test('pending link rows dedupe by source key and become ready only after association', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const input = {
    source_key: 'bilibili:BV1xx411c7mD:2',
    source_platform: 'bilibili',
    source_id: 'BV1xx411c7mD',
    source_part: 2,
    source_url: 'https://www.bilibili.com/video/BV1xx411c7mD?p=2',
    name: '测试 · 第二部分',
  };
  const first = await s.api.savePendingVideo(input);
  const second = await s.api.savePendingVideo({ ...input, source_url: 'https://b23.tv/short', name: '同名分享文案' });
  assert.equal(second.id, first.id);
  assert.equal(s.rows("SELECT COUNT(*) AS n FROM videos WHERE source_key = ?", [input.source_key])[0].n, 1);
  assert.equal(first.import_state, 'pending');
  assert.equal(first.video_uri, 'pending://bilibili:BV1xx411c7mD:2');

  const otherPart = await s.api.savePendingVideo({ ...input, source_key: 'bilibili:BV1xx411c7mD:1', source_part: 1, name: '第一部分' });
  assert.notEqual(otherPart.id, first.id);

  const ready = await s.api.markLocalVideoImported(first.id, '本地第二部分.mp4', 'file:///Documents/videos/part2.mp4');
  assert.equal(ready.import_state, 'ready');
  assert.equal(ready.video_uri, 'file:///Documents/videos/part2.mp4');
  const repeated = await s.api.savePendingVideo(input);
  assert.equal(repeated.id, first.id, 'a ready row must not be downgraded or duplicated');
  assert.equal(repeated.import_state, 'ready');
  const listed = await s.api.listLocalVideos();
  assert.equal(listed.filter(row => row.source_key === input.source_key).length, 1);
});

test('invalid local association is rejected and pending row remains', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const pending = await s.api.savePendingVideo({
    source_key: 'bilibili:BV1xx411c7mD:1',
    source_platform: 'bilibili',
    source_id: 'BV1xx411c7mD',
    source_part: 1,
    source_url: 'https://www.bilibili.com/video/BV1xx411c7mD',
    name: 'P1',
  });
  await assert.rejects(() => s.api.markLocalVideoImported(pending.id, 'bad', 'pending://still-pending'), /本地视频文件无效/);
  assert.equal((await s.api.getLocalVideo(pending.id)).import_state, 'pending');
});

test('playback failure demotes a sourced ready row and removes an unsourced local row', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const pending = await s.api.savePendingVideo({
    source_key: 'bilibili:BV1xx411c7mD:1',
    source_platform: 'bilibili',
    source_id: 'BV1xx411c7mD',
    source_part: 1,
    source_url: 'https://www.bilibili.com/video/BV1xx411c7mD',
    name: 'P1',
  });
  const ready = await s.api.markLocalVideoImported(pending.id, 'P1.mp4', 'file:///Documents/videos/p1.mp4');
  assert.equal(ready.import_state, 'ready');
  const reverted = await s.api.revertUnplayableLocalVideo(ready.id);
  assert.equal(reverted.import_state, 'pending');
  assert.equal(reverted.video_uri, 'pending://bilibili:BV1xx411c7mD:1');

  const local = await s.api.saveLocalVideo('local.mp4', 'file:///Documents/videos/local.mp4');
  assert.equal(await s.api.revertUnplayableLocalVideo(local.id), null);
  assert.equal(await s.api.getLocalVideo(local.id), null);
});

test('a pending row with a Sheet save claim can still be associated', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const pending = await s.api.savePendingVideo({
    source_key: 'bilibili:BV1xx411c7mD:7',
    source_platform: 'bilibili',
    source_id: 'BV1xx411c7mD',
    source_part: 7,
    source_url: 'https://www.bilibili.com/video/BV1xx411c7mD?p=7',
    name: 'P7',
  }, '0000000000001-000001');
  const ready = await s.api.markLocalVideoImported(pending.id, 'p7.mp4', 'file:///Documents/videos/p7.mp4');
  assert.equal(ready.import_state, 'ready');
  assert.equal(ready.video_uri, 'file:///Documents/videos/p7.mp4');
});

test('pending save distinguishes a newly created row from a refreshed one', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const input = {
    source_key: 'bilibili:BV1xx411c7mD:9',
    source_platform: 'bilibili',
    source_id: 'BV1xx411c7mD',
    source_part: 9,
    source_url: 'https://www.bilibili.com/video/BV1xx411c7mD?p=9',
    name: 'P9',
  };
  const first = await s.api.savePendingVideo(input, '100');
  assert.equal(first.created, true);
  const second = await s.api.savePendingVideo(input, '200');
  assert.equal(second.created, false);
  assert.equal(second.id, first.id);
});

test('pending deletion cannot remove a confirmed pending link', async () => {
  const s = setup();
  await s.api.getSetting('bootstrap');
  const input = {
    source_key: 'bilibili:BV1xx411c7mD:11',
    source_platform: 'bilibili',
    source_id: 'BV1xx411c7mD',
    source_part: 11,
    source_url: 'https://www.bilibili.com/video/BV1xx411c7mD?p=11',
    name: 'Confirmed',
  };
  const confirmed = await s.api.savePendingVideo(input, '110', true);
  await s.api.deletePendingLocalVideo(confirmed.id);
  assert.ok(await s.api.getLocalVideo(confirmed.id));
  const reclaimed = await s.api.savePendingVideo({ ...input, source_part: 12, source_key: 'bilibili:BV1xx411c7mD:12', source_url: 'https://www.bilibili.com/video/BV1xx411c7mD?p=12' }, '111', false);
  await s.api.deletePendingLocalVideo(reclaimed.id);
  assert.equal(await s.api.getLocalVideo(reclaimed.id), null);
});
