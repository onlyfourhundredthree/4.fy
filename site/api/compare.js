// Comparisons of Fourify: a listener puts what they heard in a link, and a friend who opens it
// sees it beside what they heard themselves.
//
// The app encrypts it before it comes here, with a key that is only in the link, after its '#',
// which no browser sends to a server. This keeps it for a while without being able to read it:
// it only knows how long it is. See `crates/rustify/src/compare.rs` for the other side.
//
// Storage is the Redis of the stats sync, see sync.js.
'use strict';

const crypto = require('node:crypto');
const { Answer, fail, read, upstash } = require('./sync.js');

const LIMITS = {
  // Characters of one comparison, which is base64url.
  blob: 120000,
  // Days it is kept.
  days: 30,
  // Comparisons made, and opened, from one address in an hour.
  puts: 30,
  gets: 600,
};
const ID = /^[A-Za-z0-9_-]{16}$/;
const BASE64URL = /^[A-Za-z0-9_-]+$/;

const sha = (s) => crypto.createHash('sha256').update(s).digest('hex');

/// The handler, with what it needs from outside: `redis(commands)` runs commands in order and gives
/// their results.
function make({ redis, now = Date.now, random = crypto.randomBytes }) {
  /// One more call of this kind from `ip` in this hour, unless there were too many.
  async function count(kind, ip, most) {
    const hour = `fy:cmp:${kind}:${sha(ip || '-').slice(0, 16)}:${Math.floor(now() / 3600000)}`;
    const [calls] = await redis([['INCR', hour], ['EXPIRE', hour, '7200']]);
    if (calls > most) fail(429, 'later');
  }

  async function put(body, ip) {
    const blob = body.blob;
    if (typeof blob !== 'string' || !blob.length || blob.length > LIMITS.blob || !BASE64URL.test(blob)) fail(400, 'blob');
    await count('put', ip, LIMITS.puts);
    const id = random(12).toString('base64url');
    await redis([['SET', `fy:cmp:${id}`, blob, 'EX', String(LIMITS.days * 86400)]]);
    return { id, days: LIMITS.days };
  }

  async function get(body, ip) {
    const id = body.id;
    if (typeof id !== 'string' || !ID.test(id)) fail(400, 'id');
    await count('get', ip, LIMITS.gets);
    const [blob] = await redis([['GET', `fy:cmp:${id}`]]);
    if (!blob) fail(404, 'gone');
    return { blob };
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
      const ip = String(req.headers['x-forwarded-for'] || req.headers['x-real-ip'] || '').split(',')[0].trim();
      switch (String(body.op || '')) {
        case 'put':
          return send(200, await put(body, ip));
        case 'get':
          return send(200, await get(body, ip));
        default:
          return fail(400, 'op');
      }
    } catch (e) {
      if (e instanceof Answer) return send(e.status, { error: e.error });
      if (e instanceof SyntaxError) return send(400, { error: 'body' });
      console.error('compare', e && e.message);
      return send(500, { error: 'server' });
    }
  };
}

let live;
module.exports = (req, res) => {
  live = live || make({ redis: upstash(process.env) });
  return live(req, res);
};
module.exports.make = make;
module.exports.LIMITS = LIMITS;
