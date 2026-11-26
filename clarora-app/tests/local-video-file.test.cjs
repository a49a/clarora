const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const loader = require('./helpers/load-ts.cjs');

const SERVICE = path.join(__dirname, '..', 'shared', 'services', 'localVideoFile.ts');

function setup(bytes) {
  const rnfs = {
    stat: async () => ({ size: bytes.length }),
    read: async () => Buffer.from(bytes).toString('base64'),
  };
  const load = loader({
    'react-native': { Platform: { OS: 'android' } },
    '../data/database': { saveLocalVideo: async () => ({ id: 'saved' }) },
    './platform': {
      DocumentPicker: { getDocumentAsync: async () => ({ canceled: true }) },
      FileSystem: {},
      nativePath: (uri) => uri.replace(/^file:\/\//, ''),
    },
    './rnfs': { default: rnfs, ...rnfs },
  });
  return load(SERVICE);
}

const MP4 = Uint8Array.from([0, 0, 0, 0x18, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x6d]);

test('video container signatures accept MP4 and reject arbitrary bytes', () => {
  const api = setup([]);
  assert.equal(api.hasVideoContainerSignature(MP4), true);
  assert.equal(api.hasVideoContainerSignature(Uint8Array.from(Buffer.from('not a video\n'))), false);
  assert.equal(api.hasVideoContainerSignature(Uint8Array.from([0x4f, 0x67, 0x67, 0x53, 1, 2, 3, 4, 5, 6, 7, 8])), true);
});

test('preparePickedVideo rejects non-video bytes before a ready row can be written', async () => {
  const broken = setup(Buffer.from('this is a non-empty text file'));
  await assert.rejects(
    () => broken.preparePickedVideo({ uri: 'file:///tmp/broken.mp4', name: 'broken.mp4' }),
    /不是可识别的视频/
  );
  const good = setup(MP4);
  const prepared = await good.preparePickedVideo({
    uri: 'file:///tmp/good.mp4',
    name: 'good.mp4',
  });
  assert.equal(prepared.name, 'good.mp4');
});
