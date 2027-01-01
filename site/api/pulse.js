// How many people use Fourify now, and which artists they listen to: counts, never who. Fourify
// shows them to everyone, on its Stats page.
//
// While it is open, Fourify says "I am here" every few minutes, with the kind of its device and
// the artist that plays, if one does. It gives a random number of its own, which is tied to no
// account, so that one Fourify is counted once. Turned off in its settings, it says so once and is
// forgotten. See `crates/rustify/src/pulse.rs` for the other side, and `community.rs` there for
// what shows the counts.
//
// Storage is the Redis of the stats sync, see sync.js: one hash, a field for each Fourify with
// what it said last. A message costs one command, as the free plan has half a million a month, and
// Vercel keeps the counts for everyone for a minute, however many look.
'use strict';

const crypto = require('node:crypto');
const { Answer, fail, read, upstash } = require('./sync.js');

const LIMITS = {
  // Seconds between two messages of one Fourify. It asks here, so this can change without a new
  // version: make it longer when there are many.
  every: 300,
  // Days after which one that was not heard from is forgotten.
  days: 30,
  // Characters of the name of an artist.
  artist: 100,
  // Fourifys never heard of before, from one address in an hour.
  fresh: 30,
  // Calls from one address in a minute.
  calls: 60,
  // Artists in the counts.
  top: 20,
};
const SEEN = 'fy:pulse:seen';
const ID = /^[A-Za-z0-9_-]{22}$/;
const LINK = /^spotify:artist:[A-Za-z0-9]{22}$/;
const KINDS = ['windows', 'android', 'macos', 'linux', 'ios'];
/// The counts are kept this many seconds for everyone.
const KEPT = 'public, max-age=0, s-maxage=60';
const HOUR = 3600;
const DAY = 24 * HOUR;
// A day begins at midnight in Turkey.
const ZONE = 3 * HOUR;
/// Seconds after which one is no longer open: one message may get lost.
const OPEN = 2 * LIMITS.every + 90;

/// What the Fourifys said last, as the hash gives it: `[seconds, kind, artist, link]` by number.
function entries(flat) {
  const all = [];
  for (let i = 0; i + 1 < (flat || []).length; i += 2) {
    try {
      const [at, kind, artist, link] = JSON.parse(flat[i + 1]);
      all.push({ id: flat[i], at, kind, artist, link });
    } catch {
      all.push({ id: flat[i], at: 0 });
    }
  }
  return all;
}

/// The artists that play, those with the most listeners first. One played from Spotify by some and
/// from YouTube Music by others is the same one, by the name.
function artists(playing) {
  const all = new Map();
  for (const { artist, link } of playing) {
    const key = artist.normalize('NFKC').toLowerCase();
    const a = all.get(key) || { name: artist, link: '', count: 0 };
    a.link = a.link || link || '';
    a.count++;
    all.set(key, a);
  }
  return [...all.values()].sort((a, b) => b.count - a.count || a.name.localeCompare(b.name, 'tr')).slice(0, LIMITS.top);
}

/// What everyone sees, at the second `now`.
function counts(all, now) {
  const since = (s) => all.filter((e) => e.at >= s);
  const open = since(now - OPEN);
  const playing = open.filter((e) => e.artist);
  const month = since(now - LIMITS.days * DAY);
  const kinds = KINDS.map((kind) => ({ kind, count: month.filter((e) => e.kind === kind).length }));
  return {
    open: open.length,
    playing: playing.length,
    today: since(now - ((now + ZONE) % DAY)).length,
    week: since(now - 7 * DAY).length,
    month: month.length,
    artists: artists(playing),
    kinds: kinds.filter((k) => k.count).sort((a, b) => b.count - a.count),
  };
}

/// The handler, with what it needs from outside: `redis(commands)` runs commands in order and gives
/// their results.
function make({ redis, now = Date.now }) {
  const seconds = () => Math.floor(now() / 1000);
  // Of this one server only, which costs no command: who calls how often, and the last tidying.
  let minute = 0;
  let calls = new Map();
  let tidied = 0;

  function busy(ip) {
    const m = Math.floor(seconds() / 60);
    if (m !== minute) [minute, calls] = [m, new Map()];
    const n = (calls.get(ip) || 0) + 1;
    calls.set(ip, n);
    if (n > LIMITS.calls) fail(429, 'later');
  }

  /// Forgets those not heard from for long, and the artist of those no longer open.
  async function tidy() {
    const t = seconds();
    if (t - tidied < HOUR) return;
    tidied = t;
    const [flat] = await redis([['HGETALL', SEEN]]);
    const all = entries(flat);
    const gone = all.filter((e) => e.at < t - LIMITS.days * DAY).map((e) => e.id);
    const quiet = all.filter((e) => e.artist && e.at < t - OPEN && !gone.includes(e.id));
    const cmds = [['EXPIRE', SEEN, String((LIMITS.days + 1) * DAY)]];
    if (gone.length) cmds.push(['HDEL', SEEN, ...gone]);
    if (quiet.length) cmds.push(['HSET', SEEN, ...quiet.flatMap((e) => [e.id, JSON.stringify([e.at, e.kind])])]);
    await redis(cmds);
  }

  async function here(body, ip) {
    const { id, kind, artist = '', link = '' } = body;
    if (typeof id !== 'string' || !ID.test(id)) fail(400, 'id');
    if (!KINDS.includes(kind)) fail(400, 'kind');
    if (typeof artist !== 'string' || artist.length > LIMITS.artist || /\p{Cc}/u.test(artist)) fail(400, 'artist');
    if (typeof link !== 'string' || (link && !LINK.test(link))) fail(400, 'link');
    const name = artist.trim();
    const said = name ? [seconds(), kind, name, link] : [seconds(), kind];
    const [fresh] = await redis([['HSET', SEEN, id, JSON.stringify(said)]]);
    if (Number(fresh) === 1) {
      const from = crypto.createHash('sha256').update(ip || '-').digest('hex').slice(0, 16);
      const counter = `fy:pulse:new:${from}:${Math.floor(seconds() / HOUR)}`;
      const [n] = await redis([['INCR', counter], ['EXPIRE', counter, String(2 * HOUR)]]);
      if (n > LIMITS.fresh) {
        await redis([['HDEL', SEEN, id]]);
        fail(429, 'later');
      }
    }
    await tidy();
    return { every: LIMITS.every };
  }

  async function gone(body) {
    if (typeof body.id !== 'string' || !ID.test(body.id)) fail(400, 'id');
    await redis([['HDEL', SEEN, body.id]]);
    return {};
  }

  async function look() {
    const [flat] = await redis([['HGETALL', SEEN]]);
    return counts(entries(flat), seconds());
  }

  return async function handler(req, res) {
    const send = (status, json, kept = 'no-store') => {
      res.statusCode = status;
      res.setHeader('Content-Type', 'application/json');
      res.setHeader('Cache-Control', kept);
      res.end(JSON.stringify(json));
    };
    if (req.method !== 'GET' && req.method !== 'POST') return send(405, { error: 'method' });
    if (!redis) return send(503, { error: 'unset' });
    try {
      const ip = String(req.headers['x-forwarded-for'] || req.headers['x-real-ip'] || '').split(',')[0].trim();
      busy(ip);
      if (req.method === 'GET') return send(200, await look(), KEPT);
      let body = req.body;
      if (body === undefined) body = await read(req);
      if (typeof body === 'string') body = JSON.parse(body);
      if (!body || typeof body !== 'object') fail(400, 'body');
      switch (String(body.op || '')) {
        case 'here':
          return send(200, await here(body, ip));
        case 'gone':
          return send(200, await gone(body));
        default:
          return fail(400, 'op');
      }
    } catch (e) {
      if (e instanceof Answer) return send(e.status, { error: e.error });
      if (e instanceof SyntaxError) return send(400, { error: 'body' });
      console.error('pulse', e && e.message);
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
