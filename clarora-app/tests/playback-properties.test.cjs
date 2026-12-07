// Deterministic property coverage for the public ListeningPlayback session
// boundary. Native audio creation is faked at the adapter boundary, but the
// real queue, generation tracking, unload and status suppression run.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const load = require('./helpers/load-ts.cjs')();
const { ListeningPlayback } = load(path.join(__dirname, '../shared/services/listeningPlayback.ts'));

const tick = () => new Promise(resolve => setImmediate(resolve));
const flush = async (rounds = 8) => { for (let i = 0; i < rounds; i += 1) await tick(); };

function deferredPlayer(events) {
  const created = [];
  const player = new ListeningPlayback((uri, _rate, onStatus) => new Promise(resolve => {
    created.push({ uri, onStatus, resolve });
  }));
  const sound = uri => ({ uri, unloadAsync: async () => { events.push(`unload:${uri}`); } });
  return { player, created, sound };
}

function binarySequences(maxLength) {
  const sequences = [];
  for (let size = 1; size <= maxLength; size += 1) {
    for (let mask = 0; mask < 2 ** size; mask += 1) {
      sequences.push(Array.from({ length: size }, (_, bit) => ((mask >> bit) & 1) === 1));
    }
  }
  return sequences;
}

test('exhaustive awaited load/unload sequences unload superseded sounds and drop stale status', async () => {
  let caseNo = 0;
  for (const sequence of binarySequences(5)) {
    caseNo += 1;
    const events = [];
    const created = [];
    const player = new ListeningPlayback(async (uri, _rate, onStatus) => {
      const handle = { unloadAsync: async () => { events.push(`unload:${uri}`); } };
      created.push({ uri, onStatus });
      return handle;
    });
    let generation = 0;
    for (const isLoad of sequence) {
      generation += 1;
      if (isLoad) await player.load(`u${generation}`, 1, status => events.push(`status:u${generation}:${status.positionMillis}`));
      else await player.unload();
    }
    const label = `case ${caseNo} [${sequence.map(value => value ? 'L' : 'U').join('')}]`;
    const stillCurrent = sequence.at(-1) === true ? created.at(-1) : null;
    assert.equal(player.sound === null, stillCurrent === null, label);
    for (const [index, item] of created.entries()) {
      const unloads = events.filter(event => event === `unload:${item.uri}`).length;
      assert.equal(unloads, item === stillCurrent ? 0 : 1, `${label} ${item.uri}`);
      item.onStatus({ positionMillis: index });
    }
    const delivered = events.filter(event => event.startsWith('status:'));
    if (stillCurrent) {
      assert.deepEqual(delivered, [`status:${stillCurrent.uri}:${created.length - 1}`], label);
    } else {
      assert.deepEqual(delivered, [], label);
    }
    await player.unload();
  }
});

test('synchronous load bursts keep only the last session and its callback', async () => {
  for (let count = 1; count <= 8; count += 1) {
    const created = [];
    const statuses = [];
    const player = new ListeningPlayback(async (uri, _rate, onStatus) => {
      created.push({ uri, onStatus });
      return { unloadAsync: async () => {} };
    });
    const promises = Array.from({ length: count }, (_, index) =>
      player.load(`u${index}`, 1, status => statuses.push(`${index}:${status.positionMillis}`)));
    const results = await Promise.all(promises);
    assert.deepEqual(results.slice(0, -1), Array.from({ length: count - 1 }, () => null), `count ${count}`);
    assert.equal(results.at(-1), player.generation, `count ${count}`);
    assert.deepEqual(created.map(item => item.uri), [`u${count - 1}`], `count ${count}`);
    for (const [index, item] of created.entries()) item.onStatus({ positionMillis: index });
    assert.deepEqual(statuses, [`${count - 1}:0`], `count ${count}`);
    await player.unload();
  }
});

test('a deferred load superseded by unload + new load is unloaded and never reports status', async () => {
  const events = [];
  const { player, created, sound } = deferredPlayer(events);
  const first = player.load('A', 1, () => events.push('status:A'));
  await flush();
  assert.equal(created.length, 1, 'A must be in flight before superseding it');
  const closing = player.unload();
  const second = player.load('B', 1, () => events.push('status:B'));

  created[0].resolve(sound('A'));
  await flush();
  assert.equal(created.length, 2, 'B starts only after A settles');
  created[0].onStatus({ positionMillis: 1 });
  assert.deepEqual(events.filter(event => event === 'status:A'), []);

  const handleB = sound('B');
  created[1].resolve(handleB);
  const results = await Promise.all([first, closing, second]);
  assert.equal(results[0], null, 'A was superseded before install');
  assert.equal(results[1], undefined);
  assert.equal(results[2], 3, 'B is the current generation');
  assert.equal(player.sound, handleB);
  assert.equal(events.filter(event => event === 'unload:A').length, 1);
  assert.equal(events.filter(event => event === 'unload:B').length, 0);

  created[1].onStatus({ positionMillis: 7 });
  assert.deepEqual(events.filter(event => event.startsWith('status:')), ['status:B']);
  await player.unload();
  assert.equal(events.filter(event => event === 'unload:B').length, 1);
});

test('unload while a deferred native load is in flight suppresses the resolved sound', async () => {
  const events = [];
  const { player, created, sound } = deferredPlayer(events);
  const loading = player.load('C', 1, () => events.push('status:C'));
  await flush();
  const closing = player.unload();
  created[0].resolve(sound('C'));
  assert.equal(await loading, null);
  await closing;
  assert.equal(player.sound, null);
  assert.equal(events.filter(event => event === 'unload:C').length, 1);
  created[0].onStatus({ positionMillis: 2 });
  assert.deepEqual(events.filter(event => event.startsWith('status:')), []);
});

test('two sessions can load concurrently; closing one keeps the other sound and callback', async () => {
  const events = [];
  const a = deferredPlayer(events);
  const b = deferredPlayer(events);
  const first = a.player.load('A', 1, () => events.push('status:A'));
  await flush();
  const second = b.player.load('B', 1, () => events.push('status:B'));
  const handleA = a.sound('A');
  const handleB = b.sound('B');
  a.created[0].resolve(handleA);
  await flush();
  b.created[0].resolve(handleB);
  await Promise.all([first, second]);
  assert.equal(a.player.sound, handleA);
  assert.equal(b.player.sound, handleB);

  await a.player.unload();
  assert.equal(a.player.sound, null);
  assert.equal(events.filter(event => event === 'unload:A').length, 1);
  assert.equal(events.filter(event => event === 'unload:B').length, 0);
  a.created[0].onStatus({ positionMillis: 3 });
  b.created[0].onStatus({ positionMillis: 4 });
  assert.deepEqual(events.filter(event => event.startsWith('status:')), ['status:B']);
  await b.player.unload();
  assert.equal(events.filter(event => event === 'unload:B').length, 1);
});
