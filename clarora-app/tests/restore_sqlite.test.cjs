// 恢复与回退的真实 SQLite 集成验证:真实 database.ts + restoreCoordinator.ts +
// librarySync.mapVaultMedia,经 node:sqlite 适配器驱动临时数据库与临时附件文件。
// 故障注入在适配器层按 SQL 片段命中,保证事务原子性与标识阶段可以被断言。

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const loader = require('./helpers/load-ts.cjs');

const ROOT = path.join(__dirname, '..');

function emptyVault() {
  return {
    words: [], listening_practices: [], listening_audios: [], clip_cards: [],
    ai_cards: [], video_clips: [], review_schedule: [], study_stats: [],
    discover_favorites: [], ai_records: [],
  };
}

const BACKUP_DATA = (() => {
  const data = emptyVault();
  data.words.push({ id: 7, word: 'beta', meaning: 'from backup', source: 'directory', created_at: 't0' });
  data.listening_practices.push({ id: 'p1', name: 'Backup Practice', created_at: 't0' });
  data.listening_audios.push({ id: 'a1', practice_id: 'p1', name: 'sample', audio_uri: 'media:0', subtitle_uri: 'media:1', created_at: 't0' });
  data.ai_cards.push({ id: 'c1', question: 'q', answer: 'a', context_text: '', created_at: 't0' });
  data.review_schedule.push({ card_kind: 'word', card_id: '7', ease: 2.6, interval_days: 1, due_at: 't2', reps: 1, lapses: 0, suspended: 0, last_graded_at: 't2', created_at: 't0' });
  return data;
})();

const BACKUP_FILES = {
  'media:0': 'snapshots/bk1/a/0.bin',
  'media:1': 'snapshots/bk1/b/0.bin', // 与 media:0 同 basename、不同内容
};
const FILE_CONTENTS = { 'snapshots/bk1/a/0.bin': 'AUDIO-BYTES', 'snapshots/bk1/b/0.bin': 'SUBTITLE-BYTES' };

function setup(options = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'clarora-sqlite-'));
  const documents = path.join(dir, 'Documents') + path.sep;
  fs.mkdirSync(documents, { recursive: true });
  const native = new DatabaseSync(path.join(dir, 'clarora.db'));
  let failOnSql = null;
  // 同步抛错:database.ts 的 tx.executeSql 不经 await,故障必须像生产驱动
  // 一样在调用点同步抛出,事务回调才能捕获并回滚。
  const executeSql = (sql, params = []) => {
    if (failOnSql && sql.toUpperCase().includes(failOnSql.toUpperCase())) throw new Error(`注入失败: ${failOnSql}`);
    const head = sql.trim().slice(0, 6).toUpperCase();
    if (head === 'SELECT' || head === 'PRAGM') {
      return [{ rows: { raw: () => native.prepare(sql).all(...params) } }];
    }
    native.prepare(sql).run(...params);
    return [{ rows: { raw: () => [] } }];
  };
  const sqliteMock = {
    enablePromise: () => {},
    openDatabase: async () => ({
      executeSql,
      async transaction(fn) {
        native.exec('BEGIN');
        const tx = { executeSql };
        try { await fn(tx); native.exec('COMMIT'); }
        catch (error) { try { native.exec('ROLLBACK'); } catch { /* 已回滚 */ } throw error; }
      },
    }),
  };
  let manifest = options.manifest ?? { version: 2, id: 'bk1', createdAt: 't0', data: BACKUP_DATA, files: BACKUP_FILES };
  let contents = options.contents ?? FILE_CONTENTS;
  const fakeStorage = {
    request: async (method, key) => {
      if (method === 'GET' && key.endsWith(`${manifest.id}.json`)) return JSON.stringify(manifest);
      throw new Error('意外的对象存储请求:' + key);
    },
    getFile: async (key, target) => {
      if (!Object.hasOwn(contents, key)) throw new Error('未知附件:' + key);
      fs.writeFileSync(target, contents[key]);
    },
    key: suffix => `${options.prefix ?? 'clarora'}/${suffix}`,
  };
  const mocks = {
    'react-native': { Platform: { OS: 'macos', select: options => options.macos } },
    // database.ts 使用 default 导入(TS 转译后取 .default),同时保留具名访问。
    '../services/sqlite': { default: sqliteMock, ...sqliteMock },
    './platform': { FileSystem: {
      getDocumentDirectoryAsync: async () => documents,
      makeDirectoryAsync: target => fs.mkdirSync(target, { recursive: true }),
      writeFileAsync: (target, contents) => fs.writeFileSync(target, contents),
      deleteAsync: async target => { fs.rmSync(target, { recursive: true, force: true }); },
    } },
    './objectStorage': { ObjectStorage: function () { return fakeStorage; }, loadStorageConfig: async () => ({}) },
  };
  // restoreCoordinator 真实模块;librarySync 不 mock(mapVaultMedia 为真实实现);
  // '../data/database' 与 '../data/vault' 均为真实模块,经由同一 sqlite 适配器落盘。
  const load = loader(mocks);
  const api = load(path.join(ROOT, 'shared', 'services', 'restoreCoordinator.ts'));
  // 同一 loader 实例下再次加载即得到协调器所用的同一数据库模块实例。
  const database = load(path.join(ROOT, 'shared', 'data', 'database.ts'));
  const db = { executeSql };
  const rows = async (sql, params = []) => (await db.executeSql(sql, params))[0].rows.raw().map(row => ({ ...row }));
  const attachmentsDirs = () => fs.readdirSync(path.join(documents, 'Clarora', 'Restore'));
  return {
    api, database, db, rows, documents, attachmentsDirs, dir,
    backupKey: `${options.prefix ?? 'clarora'}/snapshots/bk1.json`,
    cleanup: () => {
      try { native.close(); } catch { /* already closed */ }
      fs.rmSync(dir, { recursive: true, force: true });
    },
    setManifest: (next, nextContents) => { manifest = next; if (nextContents) contents = nextContents; },
    setFailOnSql: sql => { failOnSql = sql; },
    async seed() {
      await database.getSetting('bootstrap'); // 触发惰性建表
      // 原生 SQL 播种:importVaultData 会在空库上重映射 id,拿不到精确的 id=42。
      await db.executeSql("INSERT INTO words (id, word, meaning, source, created_at) VALUES (42, 'alpha', 'old', 'manual', 't0')");
      await db.executeSql("INSERT INTO review_schedule (card_kind, card_id, ease, interval_days, due_at, reps, lapses, suspended, last_graded_at, created_at) VALUES ('word', '42', 2.5, 3, 't1', 2, 0, 0, 't1', 't0')");
      await db.executeSql("INSERT INTO study_stats (day, listen_seconds, review_count, pomodoro_count) VALUES ('2026-09-24', 60, 5, 0)");
      await database.setSetting('vault_token', 'secret-token'); // 凭证类设置,不应进快照
    },
  };
}

test('merge into real SQLite remaps ids, pairs same-basename attachments and clears the marker', async () => {
  const s = setup();
  await s.seed();
  const preview = await s.api.inspectBackup(s.backupKey);
  await s.api.runRestore(s.backupKey, preview);
  const words = await s.rows('SELECT id, word, meaning FROM words ORDER BY word');
  const alpha = words.find(w => w.word === 'alpha');
  const beta = words.find(w => w.word === 'beta');
  assert.ok(alpha && beta, '合并后应同时有 alpha 与 beta');
  assert.equal(alpha.id, 42, '本机已有词条 id 不变');
  assert.equal(alpha.meaning, 'old', '合并时本机释义优先');
  const audios = await s.rows('SELECT practice_id, name, audio_uri, subtitle_uri FROM listening_audios');
  assert.equal(audios.length, 1);
  const practices = await s.rows('SELECT id, name FROM listening_practices');
  assert.equal(audios[0].practice_id, practices[0].id, '音频外键应指向重映射后的练习组');
  assert.match(audios[0].audio_uri, /media_0$/);
  assert.match(audios[0].subtitle_uri, /media_1$/);
  assert.equal(fs.readFileSync(audios[0].audio_uri, 'utf8'), 'AUDIO-BYTES');
  assert.equal(fs.readFileSync(audios[0].subtitle_uri, 'utf8'), 'SUBTITLE-BYTES', '同名附件不得互相覆盖');
  const schedule = await s.rows('SELECT card_id FROM review_schedule WHERE card_kind = ? ORDER BY card_id', ['word']);
  assert.deepEqual(schedule.map(r => r.card_id).sort(), ['42', String(beta.id)].sort(), '复习计划应跟随词条重映射');
  assert.ok(!await s.database.getSetting('restore_operation'), '完成后操作标识清除');
  assert.ok(await s.api.hasRestorePoint(), '合并后应存在恢复点');
  assert.equal((await s.rows("SELECT value FROM app_settings WHERE key = 'vault_token'"))[0].value, 'secret-token', '凭证类设置不进入快照流程');
});

test('a mid-import failure rolls the transaction back, keeps the marker at stage and a retry succeeds', async () => {
  const s = setup();
  await s.seed();
  s.setFailOnSql('INSERT INTO ai_cards');
  const preview = await s.api.inspectBackup(s.backupKey);
  await assert.rejects(s.api.runRestore(s.backupKey, preview), /注入失败/);
  const words = await s.rows('SELECT word FROM words');
  assert.deepEqual(words, [{ word: 'alpha' }], '事务应整体回滚,备份词条不残留');
  assert.equal((await s.rows('SELECT COUNT(*) AS n FROM review_schedule'))[0].n, 1, '复习计划保持合并前状态');
  const marker = JSON.parse(await s.database.getSetting('restore_operation'));
  assert.equal(marker.phase, 'stage', '标识必须停在 stage 供 resume 撤销');
  assert.ok(await s.api.hasRestorePoint());
  const cleaned = await s.api.resumePendingRestore();
  assert.equal(cleaned.length, 1, 'resume 应撤销暂存附件');
  assert.ok(!fs.existsSync(path.join(s.documents, 'Clarora', 'Restore', cleaned[0], 'attachments')), '暂存附件目录应被删除');
  assert.ok(!await s.database.getSetting('restore_operation'));
  // 重试(撤除注入)成功
  s.setFailOnSql(null);
  try {
    await s.api.runRestore(s.backupKey, preview);
  } catch (e) { console.log('RETRY ERROR:', e.message); }
  assert.equal((await s.rows('SELECT COUNT(*) AS n FROM words WHERE word = ?', ['beta']))[0].n, 1, 'beta');
});

test('rollback restores the snapshot exactly; a failed rollback keeps state and the retry matches', async () => {
  const s = setup();
  await s.seed();
  const preview = await s.api.inspectBackup(s.backupKey);
  await s.api.runRestore(s.backupKey, preview);
  // 合并后修改本机数据:改释义、加词条
  await s.db.executeSql("UPDATE words SET meaning = 'changed' WHERE word = 'alpha'");
  await s.db.executeSql("INSERT INTO words (word, meaning, source, created_at) VALUES ('gamma', 'g', 'manual', 't3')");
  // 注入回退失败:快照插入阶段失败,已 DELETE 的数据必须随事务整体恢复
  s.setFailOnSql('INSERT INTO review_schedule');
  await assert.rejects(s.api.restoreFromCheckpoint(), /注入失败/);
  assert.equal((await s.rows("SELECT meaning FROM words WHERE word = 'alpha'"))[0].meaning, 'changed', '回退失败不得破坏当前数据');
  assert.equal((await s.rows('SELECT COUNT(*) AS n FROM words WHERE word = ?', ['beta']))[0].n, 1, 'beta');
  assert.ok(await s.api.hasRestorePoint(), '回退失败后恢复点必须仍在');
  // 重试成功:数据与快照逐表一致
  s.setFailOnSql(null);
  await s.api.restoreFromCheckpoint();
  const words = await s.rows('SELECT id, word, meaning FROM words');
  assert.deepEqual(words, [{ id: 42, word: 'alpha', meaning: 'old' }]);
  assert.equal((await s.rows("SELECT card_id FROM review_schedule WHERE card_kind = 'word'"))[0].card_id, '42');
  assert.equal((await s.rows('SELECT listen_seconds FROM study_stats'))[0].listen_seconds, 60);
  assert.equal(await s.api.hasRestorePoint(), false, '回退成功后恢复点清除');
  assert.equal((await s.rows("SELECT value FROM app_settings WHERE key = 'vault_token'"))[0].value, 'secret-token', '回退不触碰凭证与设备设置');
});

test('audio practice groups list in case-insensitive alphabetical order', async () => {
  const s = setup();
  await s.seed();
  for (const name of ['zebra', 'Alpha', 'beta']) {
    await s.database.createListeningPractice(name);
  }
  const names = (await s.database.listListeningPractices()).map(practice => practice.name);
  assert.equal(names.join(','), 'Alpha,beta,zebra');
});

// ── Deterministic property coverage over the same real SQLite pipeline ──
// Each case uses production database.ts/restoreCoordinator.ts with only the
// object-storage and filesystem adapters faked at the dependency boundary.

const SEED = 0x5eed1234;
function seededRandom(seed) {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}
function shuffled(value, random) {
  if (value === null || typeof value !== 'object') return value;
  if (Array.isArray(value)) return value.map(item => shuffled(item, random));
  const entries = Object.entries(value);
  for (let index = entries.length - 1; index > 0; index -= 1) {
    const swap = Math.floor(random() * (index + 1));
    [entries[index], entries[swap]] = [entries[swap], entries[index]];
  }
  return Object.fromEntries(entries.map(([key, item]) => [key, shuffled(item, random)]));
}
function restoreManifest(files = BACKUP_FILES) {
  return {
    version: 2, id: 'bk1', createdAt: 't0',
    data: JSON.parse(JSON.stringify(BACKUP_DATA)), files: { ...files },
  };
}

test('seeded reordered manifests keep one fingerprint while any real value changes it', async t => {
  const cleanups = [];
  const make = options => {
    const s = setup(options);
    cleanups.push(s.cleanup);
    return s;
  };
  t.after(() => cleanups.forEach(cleanup => cleanup()));

  const random = seededRandom(SEED);
  const base = restoreManifest();
  const fingerprints = [];
  for (let round = 0; round < 16; round += 1) {
    const s = make({ manifest: base });
    s.setManifest(shuffled(base, random));
    fingerprints.push((await s.api.inspectBackup(s.backupKey)).backup_fingerprint);
  }
  assert.equal(new Set(fingerprints).size, 1, `seed ${SEED}: ${JSON.stringify(fingerprints)}`);

  const mutations = [
    manifest => { manifest.data.words[0].meaning = 'changed'; },
    manifest => { manifest.data.listening_audios[0].name = 'renamed'; },
    manifest => { manifest.files['media:0'] = 'attachments/bk1/a/renamed.bin'; },
    manifest => { manifest.data.study_stats.push({ day: '2026-09-25', listen_seconds: 1, review_count: 0, pomodoro_count: 0 }); },
  ];
  for (const mutate of mutations) {
    const s = make({ manifest: base });
    const changed = restoreManifest();
    mutate(changed);
    s.setManifest(changed);
    assert.notEqual((await s.api.inspectBackup(s.backupKey)).backup_fingerprint, fingerprints[0],
      `seed ${SEED}: mutation not detected`);
  }
});

test('real DB restore accepts reordered data but rejects a changed backup or local edit', async t => {
  const cleanups = [];
  const make = async options => {
    const s = setup(options);
    cleanups.push(s.cleanup);
    await s.seed();
    return s;
  };
  t.after(() => cleanups.forEach(cleanup => cleanup()));

  const original = restoreManifest();

  const accepted = await make({ manifest: original });
  const acceptedPreview = await accepted.api.inspectBackup(accepted.backupKey);
  accepted.setManifest(shuffled(original, seededRandom(SEED + 1)));
  await accepted.api.runRestore(accepted.backupKey, acceptedPreview);
  const merged = await accepted.rows('SELECT word FROM words ORDER BY word');
  assert.deepEqual(merged.map(row => row.word), ['alpha', 'beta']);

  const changed = await make({ manifest: original });
  const changedPreview = await changed.api.inspectBackup(changed.backupKey);
  const different = restoreManifest();
  different.data.words[0].meaning = 'different';
  changed.setManifest(different);
  await assert.rejects(changed.api.runRestore(changed.backupKey, changedPreview));
  const unchanged = await changed.rows('SELECT word FROM words ORDER BY word');
  assert.deepEqual(unchanged.map(row => row.word), ['alpha'], 'changed backup must not merge');

  const edited = await make({ manifest: original });
  const editedPreview = await edited.api.inspectBackup(edited.backupKey);
  await edited.db.executeSql("INSERT INTO words (word, meaning, source, created_at) VALUES ('gamma', 'g', 'manual', 't3')");
  await assert.rejects(edited.api.runRestore(edited.backupKey, editedPreview));
  const afterEdit = await edited.rows('SELECT word FROM words ORDER BY word');
  assert.deepEqual(afterEdit.map(row => row.word), ['alpha', 'gamma'], 'local edit must survive rejection');
});

test('same-basename attachments keep distinct observable bytes and shared references stay shared', async t => {
  const data = emptyVault();
  data.listening_practices.push({ id: 'p1', name: 'Practice', created_at: 't0' });
  data.listening_audios.push({ id: 'a1', practice_id: 'p1', name: 'sample', audio_uri: 'media:0', subtitle_uri: 'media:1', created_at: 't0' });
  data.clip_cards.push(
    { id: 'c0', en_text: 'shared', zh_text: '', audio_uri: 'media:0', start_ms: 0, end_ms: 1, created_at: 't0' },
    { id: 'c2', en_text: 'two', zh_text: '', audio_uri: 'media:2', start_ms: 1, end_ms: 2, created_at: 't0' },
    { id: 'c3', en_text: 'three', zh_text: '', audio_uri: 'media:3', start_ms: 2, end_ms: 3, created_at: 't0' },
  );
  const files = {
    'media:0': 'attachments/bk1/a/0.bin',
    'media:1': 'attachments/bk1/b/0.bin',
    'media:2': 'attachments/bk1/c/0.bin',
    'media:3': 'attachments/bk1/d/0.bin',
  };
  const contents = {
    'attachments/bk1/a/0.bin': 'BYTES-ZERO',
    'attachments/bk1/b/0.bin': 'BYTES-ONE',
    'attachments/bk1/c/0.bin': 'BYTES-TWO',
    'attachments/bk1/d/0.bin': 'BYTES-THREE',
  };
  const s = setup({ manifest: { version: 2, id: 'bk1', createdAt: 't0', data, files }, contents });
  t.after(s.cleanup);
  await s.api.runRestore(s.backupKey, await s.api.inspectBackup(s.backupKey));

  const [audio] = await s.rows('SELECT audio_uri, subtitle_uri FROM listening_audios');
  const clips = await s.rows('SELECT id, audio_uri FROM clip_cards ORDER BY id');
  assert.equal(fs.readFileSync(audio.audio_uri, 'utf8'), 'BYTES-ZERO');
  assert.equal(fs.readFileSync(audio.subtitle_uri, 'utf8'), 'BYTES-ONE');
  assert.notEqual(audio.audio_uri, audio.subtitle_uri, 'different references need different files');

  const byId = Object.fromEntries(clips.map(row => [row.id, row.audio_uri]));
  assert.equal(byId.c0, audio.audio_uri, 'the same reference must stay one file');
  assert.equal(fs.readFileSync(byId.c2, 'utf8'), 'BYTES-TWO');
  assert.equal(fs.readFileSync(byId.c3, 'utf8'), 'BYTES-THREE');
  assert.equal(new Set([audio.audio_uri, audio.subtitle_uri, byId.c2, byId.c3]).size, 4, 'four references, four files');
});

test('startup resume covers every persisted phase against the real settings store', async t => {
  const cleanups = [];
  t.after(() => cleanups.forEach(cleanup => cleanup()));
  for (const phase of ['inspect', 'checkpoint', 'stage', 'commit', 'finalize']) {
    const s = setup();
    cleanups.push(s.cleanup);
    const attachments = path.join(s.documents, 'Clarora', 'Restore', `op-${phase}`, 'attachments');
    fs.mkdirSync(attachments, { recursive: true });
    fs.writeFileSync(path.join(attachments, 'attachment.bin'), 'staged');
    await s.database.setSetting('restore_operation', JSON.stringify({
      operation_id: `op-${phase}`, backup_key: s.backupKey, backup_id: 'bk1', phase,
      attachments_dir: attachments, fingerprint: 'f', backup_fingerprint: 'f', created_at: 't',
    }));
    const cleaned = await s.api.resumePendingRestore();
    const committed = phase === 'commit' || phase === 'finalize';
    assert.equal(cleaned.includes(`op-${phase}`), !committed, `phase ${phase}`);
    assert.equal(fs.existsSync(attachments), committed, `phase ${phase} attachment lifetime`);
    assert.equal(await s.database.getSetting('restore_operation'), '', `phase ${phase} marker`);
  }
});
