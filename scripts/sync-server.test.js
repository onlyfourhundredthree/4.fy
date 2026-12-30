// Tests of the stats sync of the site, `site/api/sync.js`, and of its comparisons,
// `site/api/compare.js`, against a Redis kept in memory:
//
//     node --test scripts/sync-server.test.js
//
// `node scripts/sync-server.test.js --serve 8787` serves both on 127.0.0.1 instead, for the test
// of the app that is left out unless asked for (`FOURIFY_SYNC_TEST_URL`, see `sync.rs`). There a
// Spotify token `account:NAME` is of the account NAME.
'use strict';

const assert = require('node:assert/strict');
const http = require('node:http');
const { make, LIMITS } = require('../site/api/sync.js');
const compare = require('../site/api/compare.js');

/// The commands of Redis that the sync uses, the way Upstash answers them.
function memory() {
  const db = new Map();
  // How long a key set with EX is kept, in seconds.
  const ttl = new Map();
  const hash = (k) => {
    if (!db.has(k)) db.set(k, new Map());
    return db.get(k);
  };
  const list = (k) => {
    if (!db.has(k)) db.set(k, []);
    return db.get(k);
  };
  const run = ([cmd, k, ...a]) => {
    switch (cmd) {
      case 'GET':
        return db.has(k) ? db.get(k) : null;
      case 'SET':
        db.set(k, a[0]);
        if (a[1] === 'EX') ttl.set(k, Number(a[2]));
        return 'OK';
      case 'INCR': {
        const n = Number(db.get(k) || 0) + 1;
        db.set(k, String(n));
        return n;
      }
      case 'EXPIRE':
      case 'PERSIST':
        return db.has(k) ? 1 : 0;
      case 'EXISTS':
        return db.has(k) ? 1 : 0;
      case 'DEL':
        return [k, ...a].filter((x) => db.delete(x)).length;
      case 'HSET':
        hash(k).set(a[0], a[1]);
        return 1;
      case 'HGET':
        return db.has(k) && db.get(k).has(a[0]) ? db.get(k).get(a[0]) : null;
      case 'HDEL':
        return db.has(k) ? a.filter((f) => db.get(k).delete(f)).length : 0;
      case 'HLEN':
        return db.has(k) ? db.get(k).size : 0;
      case 'HKEYS':
        return db.has(k) ? [...db.get(k).keys()] : [];
      case 'HGETALL':
        return db.has(k) ? [...db.get(k)].flat() : [];
      case 'HINCRBY': {
        const n = Number(hash(k).get(a[0]) || 0) + Number(a[1]);
        hash(k).set(a[0], String(n));
        return n;
      }
      case 'RPUSH':
        return list(k).push(...a);
      case 'LLEN':
        return db.has(k) ? db.get(k).length : 0;
      case 'LRANGE': {
        const l = db.get(k) || [];
        return l.slice(Number(a[0]), Number(a[1]) + 1);
      }
      case 'RENAME':
        if (!db.has(k)) throw new Error('ERR no such key');
        db.set(a[0], db.get(k));
        db.delete(k);
        return 'OK';
      default:
        throw new Error(`unknown command ${cmd}`);
    }
  };
  const redis = async (cmds) => cmds.map((c) => run(c.map(String)));
  return { db, ttl, redis };
}

/// A call of a handler, the way Vercel makes it.
function caller(handler, ip = '10.0.0.1') {
  return (body, method = 'POST', headers = {}) =>
    new Promise((resolve) => {
      const res = {
        headers: {},
        setHeader(k, v) {
          this.headers[k] = v;
        },
        end(text) {
          resolve({ status: this.statusCode, json: JSON.parse(text) });
        },
      };
      handler({ method, headers: { 'x-forwarded-for': ip, ...headers }, body }, res);
    });
}

/// The comparisons, on a clock of their own.
function comparisons() {
  const { db, ttl, redis } = memory();
  let clock = 1_800_000_000_000;
  let n = 0;
  const handler = compare.make({ redis, now: () => clock, random: (len) => Buffer.alloc(len, ++n) });
  return { db, ttl, handler, tick: (ms) => (clock += ms) };
}

function server(opts = {}) {
  const { db, redis } = memory();
  let clock = 1_800_000_000_000;
  let n = 0;
  const handler = make({
    redis,
    me: async (token) => (token.startsWith('account:') ? token.slice(8) : null),
    now: () => clock,
    random: (len) => Buffer.alloc(len, ++n),
    ...opts,
  });
  const call = (op, token, body = {}) =>
    new Promise((resolve) => {
      const res = {
        headers: {},
        setHeader(k, v) {
          this.headers[k] = v;
        },
        end(text) {
          resolve({ status: this.statusCode, json: JSON.parse(text) });
        },
      };
      const req = { method: 'POST', headers: { authorization: `Bearer ${token}`, 'x-forwarded-for': '10.0.0.1' }, body: { op, ...body } };
      handler(req, res);
    });
  return { db, call, tick: (ms) => (clock += ms) };
}

const KEY = Buffer.alloc(32, 7).toString('base64');

if (process.argv.includes('--serve')) {
  const port = Number(process.argv[process.argv.indexOf('--serve') + 1] || 8787);
  const { redis } = memory();
  const handler = make({ redis, me: async (token) => (token.startsWith('account:') ? token.slice(8) : null) });
  const compared = compare.make({ redis });
  http
    .createServer((req, res) => (req.url.startsWith('/api/compare') ? compared : handler)(req, res))
    .listen(port, '127.0.0.1', () => console.log(`sync on http://127.0.0.1:${port}/api/sync and /api/compare`));
} else {
  const { test } = require('node:test');

  test('a device joins with a Spotify token and keeps nothing of it', async () => {
    const s = server();
    const a = await s.call('join', 'account:ada', { key: KEY, kind: 'windows' });
    assert.equal(a.status, 200);
    assert.match(a.json.device, /^[0-9a-f]{18}$/);
    const kept = JSON.stringify([...s.db].map(([k, v]) => [k, v instanceof Map ? [...v] : v]));
    assert.ok(!kept.includes('account:ada') && !kept.includes(a.json.secret), 'neither the token nor the secret is kept');
    assert.equal((await s.call('join', 'nobody', { key: KEY })).status, 403);
    assert.equal((await s.call('join', 'account:ada', { key: 'short' })).status, 400);
    assert.equal((await s.call('state', 'not-a-secret')).status, 401);
  });

  test('two devices of one account find each other, and those of another account stay apart', async () => {
    const s = server();
    const pc = (await s.call('join', 'account:ada', { key: KEY, kind: 'windows' })).json;
    const phone = (await s.call('join', 'account:ada', { key: KEY, kind: 'android' })).json;
    const other = (await s.call('join', 'account:bob', { key: KEY, kind: 'android' })).json;
    const st = (await s.call('state', phone.secret)).json;
    assert.equal(st.me, phone.device);
    assert.deepEqual(st.devices.map((d) => d.kind).sort(), ['android', 'windows']);
    assert.equal((await s.call('state', other.secret)).json.devices.length, 1);
    // The phone wraps its key for the computer, which finds it.
    assert.equal((await s.call('wrap', phone.secret, { keys: { [pc.device]: 'd3JhcHBlZA==' } })).status, 200);
    const seen = (await s.call('state', pc.secret)).json;
    assert.deepEqual(seen.keys, { [phone.device]: 'd3JhcHBlZA==' });
    assert.deepEqual((await s.call('state', phone.secret)).json.wrapped, [pc.device]);
    // Not for a device of another account.
    assert.equal((await s.call('wrap', phone.secret, { keys: { [other.device]: 'eA==' } })).status, 400);
  });

  test('chunks are read from where a device stopped, and a snapshot begins anew', async () => {
    const s = server();
    const pc = (await s.call('join', 'account:ada', { key: KEY, kind: 'windows' })).json;
    const phone = (await s.call('join', 'account:ada', { key: KEY, kind: 'android' })).json;
    for (const c of ['YQ==', 'Yg==', 'Yw==']) assert.equal((await s.call('push', phone.secret, { chunk: c })).status, 200);
    let p = (await s.call('pull', pc.secret, { from: phone.device, gen: 0, start: 1 })).json;
    assert.deepEqual(p, { gen: 0, start: 1, len: 3, chunks: ['Yg==', 'Yw=='] });
    await s.call('push', phone.secret, { chunk: 'QUJD', stage: true, first: true });
    // Until the snapshot is whole, the chunks before it stay.
    assert.equal((await s.call('pull', pc.secret, { from: phone.device, gen: 0, start: 0 })).json.len, 3);
    assert.deepEqual((await s.call('commit', phone.secret)).json, { gen: 1, len: 1 });
    p = (await s.call('pull', pc.secret, { from: phone.device, gen: 0, start: 3 })).json;
    assert.deepEqual(p, { gen: 1, start: 0, len: 1, chunks: ['QUJD'] }, 'another generation is read from its beginning');
    const st = (await s.call('state', pc.secret)).json;
    assert.deepEqual(st.devices.find((d) => d.id === phone.device).gen, 1);
    assert.equal(s.db.has(`fy:${[...s.db.keys()].find((k) => k.endsWith(':dev')).split(':')[1]}:stage:${phone.device}`), false);
  });

  test('a device taken away can no longer call, and what it sent and wrapped goes with it', async () => {
    const s = server();
    const pc = (await s.call('join', 'account:ada', { key: KEY, kind: 'windows' })).json;
    const old = (await s.call('join', 'account:ada', { key: KEY, kind: 'android' })).json;
    await s.call('push', old.secret, { chunk: 'YQ==' });
    await s.call('wrap', old.secret, { keys: { [pc.device]: 'eA==' } });
    await s.call('wrap', pc.secret, { keys: { [old.device]: 'eQ==' } });
    assert.equal((await s.call('remove', pc.secret, { device: old.device })).status, 200);
    assert.equal((await s.call('state', old.secret)).status, 401);
    const st = (await s.call('state', pc.secret)).json;
    assert.deepEqual([st.devices.length, st.keys, st.wrapped], [1, {}, []]);
    assert.ok(![...s.db.keys()].some((k) => k.includes(old.device)));
  });

  test('limits: devices, size, quota and calls', async () => {
    const s = server();
    const first = (await s.call('join', 'account:ada', { key: KEY })).json;
    for (let i = 1; i < LIMITS.devices; i++) {
      s.tick(3_600_000);
      assert.equal((await s.call('join', 'account:ada', { key: KEY })).status, 200);
    }
    assert.equal((await s.call('join', 'account:ada', { key: KEY })).json.error, 'full');
    assert.equal((await s.call('push', first.secret, { chunk: 'A'.repeat(LIMITS.chunk + 4) })).status, 400);
    assert.equal((await s.call('push', first.secret, { chunk: 'not base64!' })).status, 400);
    const big = 'A'.repeat(LIMITS.chunk);
    let status = 200;
    for (let i = 0; status === 200 && i < 40; i++) {
      s.tick(60_000);
      status = (await s.call('push', first.secret, { chunk: big })).status;
    }
    assert.equal(status, 413, 'a device keeps no more than its share');
    let last;
    for (let i = 0; i <= LIMITS.minute; i++) last = await s.call('state', first.secret);
    assert.equal(last.status, 429);
  });

  test('without storage every call says so, and a look tells', async () => {
    const handler = make({ redis: null, me: async () => null });
    const run = (method) =>
      new Promise((resolve) => {
        const res = { setHeader() {}, end: (t) => resolve([res.statusCode, JSON.parse(t)]) };
        handler({ method, headers: {}, body: { op: 'state' } }, res);
      });
    assert.deepEqual(await run('POST'), [503, { error: 'unset' }]);
    assert.deepEqual(await run('GET'), [200, { ready: false }]);
  });

  test('Spotify tells whose a token is through the Web API, or else through the Liked Songs', async () => {
    // What Spotify answers, by the address asked.
    const spotify = (me, liked) => {
      const asked = [];
      const get = async (url, { headers }) => {
        assert.equal(headers.Authorization, 'Bearer t');
        const [status, body] = url.includes('/v1/me') ? me : liked;
        asked.push(url.includes('/v1/me') ? 'me' : 'liked');
        return { ok: status < 300, status, json: async () => body };
      };
      return [(token) => require('../site/api/sync.js').spotify(token, get), asked];
    };
    let [me, asked] = spotify([200, { id: 'ada' }], [500, {}]);
    assert.equal(await me('t'), 'ada');
    assert.deepEqual(asked, ['me']);
    // The token of the desktop app of Spotify, which the Web API refuses or slows down.
    for (const status of [403, 429]) {
      [me, asked] = spotify([status, {}], [200, { ownerUsername: 'ada' }]);
      assert.equal(await me('t'), 'ada');
      assert.deepEqual(asked, ['me', 'liked']);
    }
    [me] = spotify([401, {}], [401, {}]);
    assert.equal(await me('t'), null, 'no token of Spotify');
    [me] = spotify([429, {}], [503, {}]);
    await assert.rejects(me('t'), /spotify 429 503/, 'Spotify did not answer: the device tries again');
  });

  test('a comparison comes back as it went, and goes by itself after its days', async () => {
    const s = comparisons();
    const call = caller(s.handler);
    const blob = Buffer.from('sealed somewhere else').toString('base64url');
    const put = await call({ op: 'put', blob });
    assert.equal(put.status, 200);
    assert.match(put.json.id, /^[A-Za-z0-9_-]{16}$/);
    assert.equal(put.json.days, compare.LIMITS.days);
    assert.deepEqual(await call({ op: 'get', id: put.json.id }), { status: 200, json: { blob } });
    // Kept under its id alone, and for its days only.
    const key = `fy:cmp:${put.json.id}`;
    assert.equal(s.db.get(key), blob);
    assert.equal(s.ttl.get(key), compare.LIMITS.days * 86400);
    // Anyone else's call may not find it without its id.
    assert.deepEqual(await caller(s.handler, '10.9.9.9')({ op: 'get', id: 'AAAAAAAAAAAAAAAA' }), { status: 404, json: { error: 'gone' } });
    const other = await call({ op: 'put', blob });
    assert.notEqual(other.json.id, put.json.id);
  });

  test('a comparison is base64url of a size, and an id is one', async () => {
    const call = caller(comparisons().handler);
    for (const blob of ['', 'not base64!', 'YQ==', 'a/b', 'A'.repeat(compare.LIMITS.blob + 1), 7, null]) {
      assert.deepEqual(await call({ op: 'put', blob }), { status: 400, json: { error: 'blob' } }, String(blob).slice(0, 20));
    }
    assert.equal((await call({ op: 'put', blob: 'A'.repeat(compare.LIMITS.blob) })).status, 200);
    for (const id of ['', 'short', 'A'.repeat(17), 'AAAAAAAAAAAAAAA/', 'fy:cmp:AAAAAAAAA', 3]) {
      assert.deepEqual(await call({ op: 'get', id }), { status: 400, json: { error: 'id' } }, String(id));
    }
    assert.deepEqual(await call({ op: 'what' }), { status: 400, json: { error: 'op' } });
    assert.deepEqual(await call('{not json'), { status: 400, json: { error: 'body' } });
    assert.equal((await call({}, 'PUT')).status, 405);
  });

  test('one address makes a few comparisons an hour, and opens many', async () => {
    const s = comparisons();
    const call = caller(s.handler);
    let last;
    for (let i = 0; i <= compare.LIMITS.puts; i++) last = await call({ op: 'put', blob: 'YQ' });
    assert.deepEqual(last, { status: 429, json: { error: 'later' } });
    assert.equal((await caller(s.handler, '10.0.0.2')({ op: 'put', blob: 'YQ' })).status, 200, 'another address');
    s.tick(3_600_000);
    const made = await call({ op: 'put', blob: 'YQ' });
    assert.equal(made.status, 200, 'the hour after');
    for (let i = 0; i < compare.LIMITS.gets; i++) last = await call({ op: 'get', id: made.json.id });
    assert.equal(last.status, 200);
    assert.equal((await call({ op: 'get', id: made.json.id })).status, 429);
  });

  test('comparisons without storage say so, and a look tells', async () => {
    const call = caller(compare.make({ redis: null }));
    assert.deepEqual(await call({ op: 'get', id: 'AAAAAAAAAAAAAAAA' }), { status: 503, json: { error: 'unset' } });
    assert.deepEqual(await call(undefined, 'GET'), { status: 200, json: { ready: false } });
  });
}
