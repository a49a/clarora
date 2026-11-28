const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const loader = require('./helpers/load-ts.cjs');

const SERVICE = path.join(__dirname, '..', 'shared', 'services', 'videoImport.ts');

function setup({ fetchImpl, native, os = 'android' } = {}) {
  const rows = [];
  const marks = [];
  const picks = [];
  const db = {
    findLocalVideoBySourceKey: async key => rows.find(row => row.source_key === key) ?? null,
    savePendingVideo: async input => {
      const existing = rows.find(row => row.source_key === input.source_key);
      if (existing) return existing;
      const row = {
        id: `pending-${rows.length + 1}`,
        name: input.name,
        video_uri: `pending://${input.source_key}`,
        subtitle_uri: '',
        opened_at: '',
        created_at: '',
        source_platform: input.source_platform,
        source_id: input.source_id,
        source_part: input.source_part,
        source_url: input.source_url,
        import_state: 'pending',
        source_key: input.source_key,
      };
      rows.push(row);
      return row;
    },
    markLocalVideoImported: async (id, name, uri) => {
      marks.push({ id, name, uri });
      const row = rows.find(item => item.id === id);
      if (!row) throw new Error('missing pending row');
      row.name = name;
      row.video_uri = uri;
      row.import_state = 'ready';
      return row;
    },
  };
  const platform = {
    getNativeModules: () => ({ RNMobileVideoShare: native }),
  };
  const localFile = {
    pickAndPrepareLocalVideo: async () => picks.shift() ?? null,
  };
  const load = loader(
    {
      'react-native': {
        Platform: { OS: os },
        DeviceEventEmitter: { addListener: () => ({ remove() {} }) },
      },
      '../data/database': db,
      './platform': platform,
      './localVideoFile': localFile,
    },
    { fetch: fetchImpl ?? (async () => { throw new Error('unexpected fetch'); }) }
  );
  return { api: load(SERVICE), rows, marks, picks };
}

const META = {
  code: 0,
  data: {
    title: ' 测试视频 ',
    pages: [
      { page: 1, part: '第一部分', duration: 10 },
      { page: 2, part: '第二部分', duration: 20 },
    ],
  },
};

test('extract link supports b23, full URL, share caption and BV id', () => {
  const { api } = setup();
  assert.equal(api.extractVideoLink('【标题】 https://b23.tv/aBc123?share_source=copy 复制链接'), 'https://b23.tv/aBc123?share_source=copy');
  assert.equal(api.extractVideoLink('看这个：https://www.bilibili.com/video/BV1xx411c7mD?p=2&t=1'), 'https://www.bilibili.com/video/BV1xx411c7mD?p=2&t=1');
  assert.equal(api.extractVideoLink('BV1xx411c7mD'), 'BV1xx411c7mD');
  assert.equal(api.extractVideoLink('随便聊聊'), null);
});

test('auto clipboard mode only accepts copied Bilibili HTTP links', () => {
  const { api } = setup();
  assert.equal(api.isAutomaticClipboardLink('【标题】 https://b23.tv/aBc123?share_source=copy 复制链接'), true);
  assert.equal(api.isAutomaticClipboardLink('https://www.bilibili.com/video/BV1xx411c7mD?p=2'), true);
  assert.equal(api.isAutomaticClipboardLink('BV1xx411c7mD'), false);
  assert.equal(api.isAutomaticClipboardLink('https://example.com/video/BV1xx411c7mD'), false);
  assert.equal(api.isAutomaticClipboardLink('x'.repeat(2049) + ' https://b23.tv/aBc123'), false);
});

test('parse keeps valid p and drops tracking parameters', () => {
  const { api } = setup();
  const parsed = api.parseVideoLink('https://m.bilibili.com/video/av12345/?p=3&share_source=copy');
  assert.equal(parsed.id, 'av12345');
  assert.equal(parsed.part, 3);
  assert.equal(parsed.url, 'https://www.bilibili.com/video/av12345?p=3');
  assert.throws(() => api.parseVideoLink('https://example.com/video/1'), /未识别/);
  assert.equal(api.parseVideoLink('https://www.bilibili.com/video/BV1xx411c7mD?part=2').part, 2);
  assert.throws(
    () => api.parseVideoLink('https://www.bilibili.com/video/BV1xx411c7mDjunk?p=2'),
    /未识别/
  );
  assert.throws(
    () => api.parseVideoLink('https://www.bilibili.com/video/BV1xx411c7mD_junk?p=2'),
    /未识别/
  );
  assert.throws(
    () => api.parseVideoLink('https://www.bilibili.com/video/BV1xx411c7mD/extra?p=2'),
    /未识别/
  );
  assert.equal(
    api.parseVideoLink('https://www.bilibili.com/video/BV1xx411c7mD?p=2#t=30').part,
    2
  );
  assert.equal(api.extractVideoLink('https://www.bilibili.com/video/BV1xx411c7mD/extra?p=2'), null);
  assert.equal(api.extractVideoLink('看这个 https://www.bilibili.com/video/BV1xx411c7mD-junk'), null);
});

test('resolve short link, metadata and selected part', async () => {
  const requests = [];
  const { api } = setup({
    fetchImpl: async (url) => {
      requests.push(String(url));
      if (String(url).includes('b23.tv')) {
        return { url: 'https://www.bilibili.com/video/BV1xx411c7mD?p=2&share_source=copy', ok: true, text: async () => '' };
      }
      return { ok: true, json: async () => META };
    },
  });
  const resolved = await api.resolveVideoImport('【分享】https://b23.tv/aBc123');
  assert.equal(resolved.title, '测试视频');
  assert.equal(resolved.id, 'BV1xx411c7mD');
  assert.equal(resolved.part, 2);
  assert.equal(resolved.parts.length, 2);
  assert.equal(resolved.sourceKey, 'bilibili:BV1xx411c7mD:2');
  assert.equal(requests.length, 2);
});

test('metadata cache and part selection keep the same source key', async () => {
  let metadataRequests = 0;
  const { api } = setup({
    fetchImpl: async (url) => {
      if (String(url).includes('api.bilibili.com')) metadataRequests += 1;
      return { ok: true, json: async () => META };
    },
  });
  const first = await api.resolveVideoImport('https://www.bilibili.com/video/BV1xx411c7mD');
  const second = await api.resolveVideoImport('https://www.bilibili.com/video/BV1xx411c7mD?p=2');
  assert.equal(metadataRequests, 1);
  assert.equal(first.sourceKey, 'bilibili:BV1xx411c7mD:1');
  assert.equal(second.sourceKey, 'bilibili:BV1xx411c7mD:2');
  const part1 = api.withSelectedPart(second, 1);
  assert.equal(part1.sourceKey, first.sourceKey);
  assert.equal(part1.url, 'https://www.bilibili.com/video/BV1xx411c7mD');
});

test('av/BV aliases and short-link p query normalize to one source key', async () => {
  let metadataRequests = 0;
  const { api } = setup({
    fetchImpl: async (url) => {
      const text = String(url);
      if (text.includes('b23.tv')) {
        return { url: 'https://www.bilibili.com/video/av12345', ok: true, text: async () => '' };
      }
      metadataRequests += 1;
      return {
        ok: true,
        json: async () => ({
          code: 0,
          data: {
            title: '别名视频',
            bvid: 'BV1xx411c7mD',
            aid: 12345,
            pages: [
              { page: 1, part: 'P1', duration: 10 },
              { page: 2, part: 'P2', duration: 20 },
            ],
          },
        }),
      };
    },
  });
  const bv = await api.resolveVideoImport('https://www.bilibili.com/video/BV1xx411c7mD?p=2');
  const av = await api.resolveVideoImport('https://www.bilibili.com/video/av12345?p=2');
  const short = await api.resolveVideoImport('https://b23.tv/aBc123?p=2');
  assert.equal(bv.sourceKey, 'bilibili:BV1xx411c7mD:2');
  assert.equal(av.sourceKey, bv.sourceKey);
  assert.equal(short.sourceKey, bv.sourceKey);
  assert.equal(av.id, 'BV1xx411c7mD');
  assert.equal(short.id, 'BV1xx411c7mD');
  assert.ok(metadataRequests >= 2);
});

test('invalid and failed metadata produce understandable retryable errors', async () => {
  const { api } = setup();
  await assert.rejects(() => api.resolveVideoImport('not a link'), /没有识别/);
  const failed = setup({
    fetchImpl: async () => ({ ok: false, json: async () => ({}) }),
  });
  await assert.rejects(
    () => failed.api.resolveVideoImport('https://www.bilibili.com/video/BV1xx411c7mD'),
    error => error.code === 'metadata_http' && error.retryable === true && /视频信息/.test(error.message)
  );
});

test('pending rows dedupe by platform/id/part and stay pending until a file validates', async () => {
  const { api, rows, marks, picks } = setup();
  const resolved = await api.resolveVideoImport('https://www.bilibili.com/video/BV1xx411c7mD?p=2', async url => {
    if (String(url).includes('api.bilibili.com')) return { ok: true, json: async () => META };
    throw new Error('no short link here');
  });
  const first = await api.saveResolvedVideoPending(resolved);
  const second = await api.saveResolvedVideoPending(resolved);
  assert.equal(rows.length, 1);
  assert.equal(first.import_state, 'pending');
  picks.push({ name: 'local.mp4', uri: 'file:///Documents/local.mp4' });
  const imported = await api.attachLocalFileToPending(second);
  assert.equal(imported.import_state, 'ready');
  assert.equal(imported.video_uri, 'file:///Documents/local.mp4');
  assert.deepEqual(marks, [{ id: first.id, name: 'local.mp4', uri: 'file:///Documents/local.mp4' }]);
});

test('share inbox and clipboard bridge are explicit and filtered', async () => {
  const shares = [{ id: 's1', url: 'https://b23.tv/aBc', title: 'x' }, { id: 's2' }];
  const { api } = setup({
    os: 'ios',
    native: {
      pendingShares: async () => shares,
      ackShare: () => {},
      hasClipboardUrl: async () => true,
      getClipboardText: async () => 'https://b23.tv/aBc',
    },
  });
  assert.deepEqual(await api.takePendingShares(), [shares[0]]);
  assert.equal(await api.hasPossibleClipboardUrl(), true);
  assert.equal(await api.readClipboardText(), 'https://b23.tv/aBc');
  const android = setup({
    native: {
      pendingShares: async () => [],
      hasClipboardUrl: async () => true,
      getClipboardText: async () => 'https://b23.tv/aBc',
    },
  });
  assert.equal(await android.api.hasPossibleClipboardUrl(), false);
  const changed = setup({
    os: 'ios',
    native: {
      pendingShares: async () => [],
      getClipboardChangeCount: async () => 7,
    },
  });
  assert.equal(await changed.api.clipboardChangeCount(), 7);
});
