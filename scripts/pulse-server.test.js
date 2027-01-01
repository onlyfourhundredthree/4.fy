// Tests of the anonymous counts of the site, `site/api/pulse.js`, against a Redis kept in memory:
//
//     node --test scripts/pulse-server.test.js
//
// `node scripts/pulse-server.test.js --serve 8789` serves it on 127.0.0.1 instead, for the test of
// the app that is left out unless asked for (`FOURIFY_PULSE_TEST_URL`, see `pulse.rs`).
'use strict';

const assert = require('node:assert/strict');
const http = require('node:http');
const { make, LIMITS } = require('../site/api/pulse.js');

const SEEN = 'fy:pulse:seen';

/// The commands of Redis that the counts use, the way Upstash answers them.
function memory() {
  const db = new Map();
  const ttl = new Map();
  const ran = [];
  const run = ([cmd, k, ...a]) => {
    ran.push(cmd);
    const hash = () => db.get(k) || db.set(k, new Map()).get(k);
    switch (cmd) {
      case 'INCR':
        db.set(k, String(Number(db.get(k) || 0) + 1));
        return Number(db.get(k));
      case 'EXPIRE':
        if (db.has(k)) ttl.set(k, Number(a[0]));
        return db.has(k) ? 1 : 0;
      case 'HSET': {
        const before = hash().size;
        for (let i = 0; i < a.length; i += 2) hash().set(a[i], a[i + 1]);
        return hash().size - before;
      }
      case 'HDEL':
        return a.filter((f) => hash().delete(f)).length;
      case 'HGETALL':
        return [...hash()].flat();
      default:
        throw new Error(`unknown command ${cmd}`);
    }
  };
  return { db, ttl, ran, redis: async (cmds) => cmds.map((c) => run(c.map(String))) };
}

const id = (n) => String(n).padStart(22, 'A');
const link = (n) => `spotify:artist:${String(n).padStart(22, '0')}`;

function site() {
  const store = memory();
  // 2027-01-02, 12:00 in Turkey.
  let clock = Date.UTC(2027, 0, 2, 9);
  const handler = make({ redis: store.redis, now: () => clock });
  const call = (body, { ip = '10.0.0.1', method = 'POST' } = {}) =>
    new Promise((resolve) => {
      const headers = {};
      const res = {
        setHeader(k, v) {
          headers[k] = v;
        },
        end(text) {
          resolve({ status: this.statusCode, json: JSON.parse(text), kept: headers['Cache-Control'] });
        },
      };
      handler({ method, headers: { 'x-forwarded-for': ip }, body }, res);
    });
  const here = (n, more = {}, at) => call({ op: 'here', id: id(n), kind: 'windows', ...more }, { ip: `10.1.${n >> 8}.${n & 255}`, ...at });
  const look = async () => (await call(undefined, { method: 'GET', ip: '10.0.0.9' })).json;
  return { ...store, call, here, look, tick: (seconds) => (clock += seconds * 1000) };
}

const serve = process.argv.indexOf('--serve');
if (serve >= 0) {
  const handler = make({ redis: memory().redis });
  http.createServer(handler).listen(Number(process.argv[serve + 1]) || 8789, '127.0.0.1');
} else {
  const { test } = require('node:test');
  const refused = (status, error) => ({ status, json: { error }, kept: 'no-store' });

  test('everyone sees how many are here and what plays, each counted once', async () => {
    const s = site();
    assert.deepEqual(await s.here(1, { artist: 'Tarkan' }), { status: 200, json: { every: LIMITS.every }, kept: 'no-store' });
    await s.here(2, { artist: 'Sezen Aksu', kind: 'android' });
    await s.here(3, { artist: 'Sezen Aksu', link: link(7) });
    await s.here(4);
    await s.here(5, { artist: 'Ada' });
    // Again, with a song of someone else.
    await s.here(1, { artist: 'SEZEN AKSU' });
    assert.deepEqual(await s.call(undefined, { method: 'GET' }), {
      status: 200,
      json: {
        open: 5,
        playing: 4,
        today: 5,
        week: 5,
        month: 5,
        artists: [{ name: 'SEZEN AKSU', link: link(7), count: 3 }, { name: 'Ada', link: '', count: 1 }],
        kinds: [{ kind: 'windows', count: 4 }, { kind: 'android', count: 1 }],
      },
      // For everyone for a minute.
      kept: 'public, max-age=0, s-maxage=60',
    });
  });

  test('one that says nothing is no longer open, and later not of today, of the week, or there', async () => {
    const s = site();
    await s.here(1, { artist: 'Tarkan' });
    s.tick(2 * LIMITS.every);
    assert.equal((await s.look()).playing, 1, 'one message got lost');
    s.tick(LIMITS.every);
    const seen = async () => {
      const { open, playing, artists, today, week, month } = await s.look();
      return [open, playing, artists.length, today, week, month];
    };
    assert.deepEqual(await seen(), [0, 0, 0, 1, 1, 1]);
    // 11:59 later it is still that day in Turkey, a minute after that no longer.
    s.tick(12 * 3600 - 3 * LIMITS.every - 60);
    assert.deepEqual(await seen(), [0, 0, 0, 1, 1, 1]);
    s.tick(60);
    assert.deepEqual(await seen(), [0, 0, 0, 0, 1, 1]);
    s.tick(7 * 86400);
    assert.deepEqual(await seen(), [0, 0, 0, 0, 0, 1]);
    s.tick(23 * 86400);
    assert.deepEqual(await seen(), [0, 0, 0, 0, 0, 0]);
  });

  test('a message costs one command, and so does a look', async () => {
    const s = site();
    await s.here(1);
    await s.here(2);
    s.ran.length = 0;
    for (let i = 0; i < 5; i++) await s.here(1 + (i % 2), { artist: 'Tarkan' });
    await s.look();
    assert.deepEqual(s.ran, ['HSET', 'HSET', 'HSET', 'HSET', 'HSET', 'HGETALL']);
  });

  test('the artist goes once it no longer plays, and who was not heard from for a month', async () => {
    const s = site();
    await s.here(1, { artist: 'Tarkan', link: link(1) });
    s.tick(2 * 3600);
    await s.here(2, { artist: 'Duman' });
    const kept = s.db.get(SEEN);
    assert.match(kept.get(id(1)), /^\[\d+,"windows"\]$/);
    assert.ok(kept.get(id(2)).includes('Duman'));
    assert.equal((await s.look()).month, 2);
    s.tick(LIMITS.days * 86400 - 3600);
    await s.here(2);
    assert.deepEqual([...kept.keys()], [id(2)]);
    assert.equal(s.ttl.get(SEEN), 31 * 86400, 'all of it goes when no one is left');
  });

  test('turned off, one is forgotten at once', async () => {
    const s = site();
    await s.here(1, { artist: 'Tarkan' });
    assert.deepEqual(await s.call({ op: 'gone', id: id(1) }), { status: 200, json: {}, kept: 'no-store' });
    assert.equal(s.db.get(SEEN).size, 0);
    assert.equal((await s.call({ op: 'gone', id: id(1) })).status, 200, 'again');
  });

  test('a message has nothing else in it', async () => {
    const s = site();
    const no = async (more, error) => assert.deepEqual(await s.here(1, more), refused(400, error), JSON.stringify(more));
    for (const bad of ['', 'short', 'A'.repeat(23), `${'A'.repeat(21)}/`, 7, null]) await no({ id: bad }, 'id');
    for (const bad of ['', 'Windows', 'pc', 7, undefined]) await no({ kind: bad }, 'kind');
    for (const bad of ['x'.repeat(LIMITS.artist + 1), 'a\nb', 7, null, ['x']]) await no({ artist: bad }, 'artist');
    for (const bad of ['https://x.y', `${link(1)}0`, 'spotify:track:0000000000000000000000', `${link(1)}\n`, 7, null]) await no({ artist: 'Ada', link: bad }, 'link');
    assert.equal(s.db.size, 0);
    // What it says besides is not kept, nor a link without an artist.
    await s.here(1, { artist: ' Tarkan ', link: link(1), song: 'Kuzu Kuzu', account: 'someone' });
    assert.match(s.db.get(SEEN).get(id(1)), /^\[\d+,"windows","Tarkan","spotify:artist:0{21}1"\]$/);
    await s.here(1, { artist: ' ', link: link(1) });
    assert.match(s.db.get(SEEN).get(id(1)), /^\[\d+,"windows"\]$/);
    assert.ok(![...s.db.keys()].join().includes('10.1.0.1'), 'no address is kept');
    assert.deepEqual(await s.call({ op: 'what' }), refused(400, 'op'));
    assert.deepEqual(await s.call('{not json'), refused(400, 'body'));
    assert.equal((await s.call({}, { method: 'PUT' })).status, 405);
  });

  test('the counts tell of no one, and of the first artists only', async () => {
    const s = site();
    for (let n = 0; n < LIMITS.top + 5; n++) await s.here(n, { artist: `Artist ${n}` });
    await s.here(99, { artist: `Artist ${LIMITS.top + 4}` });
    const seen = await s.look();
    assert.equal(seen.artists.length, LIMITS.top);
    assert.deepEqual(seen.artists[0], { name: `Artist ${LIMITS.top + 4}`, link: '', count: 2 });
    assert.ok(!/A{10}/.test(JSON.stringify(seen)), 'no numbers of theirs');
  });

  test('one address brings only so many new ones in an hour, and so many calls in a minute', async () => {
    const s = site();
    const ip = '10.0.0.5';
    for (let n = 0; n < LIMITS.fresh; n++) assert.equal((await s.here(n, {}, { ip })).status, 200);
    assert.deepEqual(await s.here(99, {}, { ip }), refused(429, 'later'));
    assert.ok(!s.db.get(SEEN).has(id(99)));
    assert.equal((await s.here(0, {}, { ip })).status, 200, 'one that was there');
    assert.equal((await s.here(99)).status, 200, 'another address');
    s.tick(3600);
    assert.equal((await s.here(98, {}, { ip })).status, 200, 'the hour after');
    let last;
    for (let i = 0; i < LIMITS.calls; i++) last = await s.here(0, {}, { ip });
    assert.equal(last.status, 429);
    s.tick(60);
    assert.equal((await s.here(0, {}, { ip })).status, 200);
  });

  test('without storage it says so', async () => {
    const handler = make({ redis: null });
    const ask = (method) => new Promise((resolve) => handler({ method, headers: {}, body: { op: 'here' } }, { setHeader() {}, end(t) { resolve([this.statusCode, JSON.parse(t)]); } }));
    assert.deepEqual(await ask('POST'), [503, { error: 'unset' }]);
    assert.deepEqual(await ask('GET'), [503, { error: 'unset' }]);
  });
}
