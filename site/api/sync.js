// Stats sync of Fourify: the devices signed in to one Spotify account share what each of them
// heard, through here, also while the others are off.
//
// The plays are encrypted on the devices before they come here, each device with a key of its
// own, and each device wraps that key for every other device of the account. This keeps both
// without being able to read either: it only knows how many devices an account has, of which
// kind, and how much each of them sent. See `crates/rustify/src/sync.rs` for the other side.
//
// Storage is Redis over the REST API of Upstash, which Vercel gives a project through its
// Marketplace; it sets KV_REST_API_URL and KV_REST_API_TOKEN (or the UPSTASH_REDIS_REST_*
// names). Without them every call answers 503, and `GET /api/sync` tells whether it is ready.
'use strict';

const crypto = require('node:crypto');

const LIMITS = {
  // Devices of one account.
  devices: 8,
  // Characters of one chunk of plays, which is base64.
  chunk: 400000,
  // Characters kept for one device, about 55 000 plays.
  device: 8000000,
  // Characters and chunks in one answer.
  answer: 3000000,
  chunks: 100,
  // Calls of one device in a minute, and joins from one address in an hour.
  minute: 40,
  joins: 12,
};
const KINDS = ['windows', 'android', 'macos', 'linux', 'ios'];
const ID = /^[0-9a-f]{18}$/;
const BASE64 = /^[A-Za-z0-9+/]*={0,2}$/;

const sha = (s) => crypto.createHash('sha256').update(s).digest('hex');

class Answer extends Error {
  constructor(status, error) {
    super(error);
    this.status = status;
    this.error = error;
  }
}
const fail = (status, error) => {
  throw new Answer(status, error);
};

/// A key of 32 bytes in base64, or nothing.
function key32(s) {
  if (typeof s !== 'string' || s.length !== 44 || !BASE64.test(s)) return null;
  return Buffer.from(s, 'base64').length === 32 ? s : null;
}

/// The handler, with what it needs from outside: `redis(commands)` runs commands in order and gives
/// their results, `me(token)` gives the id of the Spotify account of a token, or null when Spotify
/// does not take it.
function make({ redis, me, now = Date.now, random = crypto.randomBytes }) {
  const one = async (cmd) => (await redis([cmd]))[0];

  async function join(token, body, ip) {
    if (!token) fail(401, 'token');
    const key = key32(body.key);
    if (!key) fail(400, 'key');
    const kind = KINDS.includes(body.kind) ? body.kind : 'other';
    const hour = `fy:join:${sha(ip || '-').slice(0, 16)}:${Math.floor(now() / 3600000)}`;
    const [joins] = await redis([['INCR', hour], ['EXPIRE', hour, '7200']]);
    if (joins > LIMITS.joins) fail(429, 'later');
    let id;
    try {
      id = await me(token);
    } catch {
      fail(502, 'spotify');
    }
    if (!id) fail(403, 'spotify');
    const u = sha(`fourify-sync/user/${id}`).slice(0, 32);
    if ((await one(['HLEN', `fy:${u}:dev`])) >= LIMITS.devices) fail(409, 'full');
    const device = random(9).toString('hex');
    const secret = random(32).toString('base64url');
    const at = String(now());
    await redis([
      ['HSET', `fy:${u}:dev`, device, JSON.stringify({ key, kind, added: Number(at) })],
      ['HSET', `fy:${u}:seen`, device, at],
      ['HSET', `fy:${u}:auth`, device, sha(secret)],
      ['SET', `fy:auth:${sha(secret)}`, JSON.stringify({ u, d: device })],
    ]);
    return { device, secret };
  }

  async function devices(u) {
    const [dev, seen, gen] = await redis([['HGETALL', `fy:${u}:dev`], ['HGETALL', `fy:${u}:seen`], ['HGETALL', `fy:${u}:gen`]]);
    const map = (flat) => {
      const m = {};
      for (let i = 0; i + 1 < (flat || []).length; i += 2) m[flat[i]] = flat[i + 1];
      return m;
    };
    const [d, s, g] = [map(dev), map(seen), map(gen)];
    const ids = Object.keys(d).sort();
    const lens = ids.length ? await redis(ids.map((id) => ['LLEN', `fy:${u}:log:${id}`])) : [];
    return ids.map((id, i) => {
      const v = JSON.parse(d[id]);
      return { id, key: v.key, kind: v.kind, added: v.added, seen: Number(s[id] || 0), gen: Number(g[id] || 0), len: Number(lens[i] || 0) };
    });
  }

  async function state(u, d) {
    await one(['HSET', `fy:${u}:seen`, d, String(now())]);
    const [all, wraps] = await Promise.all([devices(u), one(['HGETALL', `fy:${u}:wrap`])]);
    const keys = {};
    const wrapped = [];
    for (let i = 0; i + 1 < (wraps || []).length; i += 2) {
      const [from, to] = wraps[i].split('>');
      if (to === d) keys[from] = wraps[i + 1];
      if (from === d) wrapped.push(to);
    }
    return { me: d, devices: all, keys, wrapped };
  }

  async function wrap(u, d, body) {
    const keys = body.keys && typeof body.keys === 'object' ? body.keys : {};
    const known = new Set((await redis([['HKEYS', `fy:${u}:dev`]]))[0] || []);
    const cmds = [];
    for (const [to, w] of Object.entries(keys)) {
      if (!ID.test(to) || !known.has(to) || to === d) fail(400, 'device');
      if (typeof w !== 'string' || w.length > 200 || !BASE64.test(w)) fail(400, 'key');
      cmds.push(['HSET', `fy:${u}:wrap`, `${d}>${to}`, w]);
    }
    if (cmds.length) await redis(cmds);
    return { ok: true };
  }

  async function push(u, d, body) {
    const chunk = body.chunk;
    if (typeof chunk !== 'string' || !chunk.length || chunk.length > LIMITS.chunk || !BASE64.test(chunk)) fail(400, 'chunk');
    const stage = body.stage === true;
    const [list, count] = stage ? [`fy:${u}:stage:${d}`, `fy:${u}:sbytes`] : [`fy:${u}:log:${d}`, `fy:${u}:bytes`];
    if (stage && body.first === true) await redis([['DEL', list], ['HDEL', count, d]]);
    const kept = Number((await one(['HGET', count, d])) || 0);
    if (kept + chunk.length > LIMITS.device) fail(413, 'quota');
    const cmds = [['RPUSH', list, chunk], ['HINCRBY', count, d, String(chunk.length)], ['HGET', `fy:${u}:gen`, d]];
    // A snapshot left half sent goes away by itself.
    if (stage) cmds.push(['EXPIRE', list, '86400']);
    const [len, , gen] = await redis(cmds);
    return { gen: Number(gen || 0), len: Number(len) };
  }

  /// The snapshot sent with `stage` takes the place of all sent before it.
  async function commit(u, d) {
    const stage = `fy:${u}:stage:${d}`;
    const log = `fy:${u}:log:${d}`;
    const [exists, staged] = await redis([['EXISTS', stage], ['HGET', `fy:${u}:sbytes`, d]]);
    const cmds = exists
      ? [['RENAME', stage, log], ['PERSIST', log], ['HSET', `fy:${u}:bytes`, d, String(staged || 0)]]
      : [['DEL', log], ['HSET', `fy:${u}:bytes`, d, '0']];
    cmds.push(['HDEL', `fy:${u}:sbytes`, d], ['HINCRBY', `fy:${u}:gen`, d, '1'], ['LLEN', log]);
    const out = await redis(cmds);
    return { gen: Number(out[out.length - 2]), len: Number(out[out.length - 1]) };
  }

  async function pull(u, body) {
    const from = body.from;
    if (typeof from !== 'string' || !ID.test(from)) fail(400, 'device');
    const log = `fy:${u}:log:${from}`;
    const [g, l] = await redis([['HGET', `fy:${u}:gen`, from], ['LLEN', log]]);
    const [gen, len] = [Number(g || 0), Number(l || 0)];
    // Another generation is read from its beginning.
    let start = gen === body.gen && Number.isInteger(body.start) ? Math.max(0, body.start) : 0;
    start = Math.min(start, len);
    const chunks = [];
    if (start < len) {
      let size = 0;
      for (const c of (await one(['LRANGE', log, String(start), String(start + LIMITS.chunks - 1)])) || []) {
        if (chunks.length && size + c.length > LIMITS.answer) break;
        chunks.push(c);
        size += c.length;
      }
    }
    return { gen, start, len, chunks };
  }

  /// Any device of the account takes away any of them: what it sent, its key and its keys.
  async function remove(u, body) {
    const id = body.device;
    if (typeof id !== 'string' || !ID.test(id)) fail(400, 'device');
    const [dev, hash, wraps] = await redis([['HGET', `fy:${u}:dev`, id], ['HGET', `fy:${u}:auth`, id], ['HKEYS', `fy:${u}:wrap`]]);
    if (!dev) fail(404, 'device');
    const gone = (wraps || []).filter((w) => w.startsWith(`${id}>`) || w.endsWith(`>${id}`));
    const cmds = [
      ['HDEL', `fy:${u}:dev`, id],
      ['HDEL', `fy:${u}:seen`, id],
      ['HDEL', `fy:${u}:auth`, id],
      ['HDEL', `fy:${u}:gen`, id],
      ['HDEL', `fy:${u}:bytes`, id],
      ['HDEL', `fy:${u}:sbytes`, id],
      ['DEL', `fy:${u}:log:${id}`, `fy:${u}:stage:${id}`],
    ];
    if (hash) cmds.push(['DEL', `fy:auth:${hash}`]);
    if (gone.length) cmds.push(['HDEL', `fy:${u}:wrap`, ...gone]);
    await redis(cmds);
    return { ok: true };
  }

  async function answer(op, token, body, ip) {
    if (op === 'join') return join(token, body, ip);
    if (!token) fail(401, 'unknown');
    const minute = `fy:rate:${sha(token).slice(0, 24)}:${Math.floor(now() / 60000)}`;
    const [who, calls] = await redis([['GET', `fy:auth:${sha(token)}`], ['INCR', minute], ['EXPIRE', minute, '120']]);
    if (!who) fail(401, 'unknown');
    if (calls > LIMITS.minute) fail(429, 'later');
    const { u, d } = JSON.parse(who);
    switch (op) {
      case 'state':
        return state(u, d);
      case 'wrap':
        return wrap(u, d, body);
      case 'push':
        return push(u, d, body);
      case 'commit':
        return commit(u, d);
      case 'pull':
        return pull(u, body);
      case 'remove':
        return remove(u, body);
      default:
        return fail(400, 'op');
    }
  }

  return async function handler(req, res) {
    const send = (status, json) => {
      res.statusCode = status;
      res.setHeader('Content-Type', 'application/json');
      res.setHeader('Cache-Control', 'no-store');
      res.end(JSON.stringify(json));
    };
    if (req.method === 'GET') return send(200, { ready: !!redis });
    if (req.method !== 'POST') return send(405, { error: 'method' });
    if (!redis) return send(503, { error: 'unset' });
    try {
      let body = req.body;
      if (body === undefined) body = await read(req);
      if (typeof body === 'string') body = JSON.parse(body);
      if (!body || typeof body !== 'object') fail(400, 'body');
      const token = String(req.headers.authorization || '').replace(/^Bearer\s+/i, '');
      const ip = String(req.headers['x-forwarded-for'] || req.headers['x-real-ip'] || '').split(',')[0].trim();
      return send(200, await answer(String(body.op || ''), token, body, ip));
    } catch (e) {
      if (e instanceof Answer) return send(e.status, { error: e.error });
      if (e instanceof SyntaxError) return send(400, { error: 'body' });
      console.error('sync', e && e.message);
      return send(500, { error: 'server' });
    }
  };
}

/// The body of a request that was not read yet, up to 1 MB.
function read(req) {
  return new Promise((resolve, reject) => {
    let size = 0;
    const parts = [];
    req.on('data', (c) => {
      size += c.length;
      if (size > 1000000) {
        reject(new Answer(413, 'body'));
        req.destroy();
      } else parts.push(c);
    });
    req.on('end', () => resolve(Buffer.concat(parts).toString('utf8')));
    req.on('error', reject);
  });
}

/// Redis of Upstash, over its REST API.
function upstash(env) {
  const url = env.KV_REST_API_URL || env.UPSTASH_REDIS_REST_URL;
  const token = env.KV_REST_API_TOKEN || env.UPSTASH_REDIS_REST_TOKEN;
  if (!url || !token) return null;
  return async (cmds) => {
    const res = await fetch(`${url.replace(/\/+$/, '')}/pipeline`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
      body: JSON.stringify(cmds),
    });
    if (!res.ok) throw new Error(`redis ${res.status}`);
    return (await res.json()).map((r) => {
      if (r.error) throw new Error(`redis: ${r.error}`);
      return r.result;
    });
  };
}

/// The Liked Songs of the account of a token, as Spotify gives them to its desktop app.
const LIKED = 'https://spclient.wg.spotify.com/playlist/v2/playlist/37i9dQZF1F5p3rmiWPIYgZ?format=json';

/// The id of the Spotify account of `token`: what the Web API says, or else the owner of its
/// Liked Songs. The Web API refuses or slows down some tokens of Fourify, as that of the desktop
/// app of Spotify on a computer; `fetch_current_username` in crates/rustify-core/src/login.rs
/// asks the same two. It is asked once, when a device joins, and kept nowhere. Null when Spotify
/// knows no such token.
async function spotify(token, get = fetch) {
  const auth = { Authorization: `Bearer ${token}` };
  const field = async (res, name) => {
    if (!res.ok) return null;
    const v = await res.json().catch(() => null);
    return v && typeof v[name] === 'string' && v[name] ? v[name] : null;
  };
  const me = await get('https://api.spotify.com/v1/me', { headers: auth });
  const id = await field(me, 'id');
  if (id) return id;
  const liked = await get(LIKED, { headers: { ...auth, Accept: 'application/json', 'App-Platform': 'Win32' } });
  const owner = await field(liked, 'ownerUsername');
  if (owner) return owner;
  // Refused by both: not a token of Spotify, or no longer one. Anything else may pass.
  const refused = (status) => [400, 401, 403, 404].includes(status);
  if (refused(me.status) && refused(liked.status)) return null;
  throw new Error(`spotify ${me.status} ${liked.status}`);
}

let live;
module.exports = (req, res) => {
  live = live || make({ redis: upstash(process.env), me: spotify });
  return live(req, res);
};
module.exports.make = make;
module.exports.spotify = spotify;
module.exports.LIMITS = LIMITS;
// For compare.js, which keeps its own in the same Redis.
module.exports.Answer = Answer;
module.exports.fail = fail;
module.exports.read = read;
module.exports.upstash = upstash;
