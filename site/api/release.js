// The latest release of Fourify, which its updater asks for here. See
// `crates/rustify/src/updater.rs` for the other side.
//
// GitHub's own API answers only 60 questions an hour from one address, which everyone behind that
// address shares. So this looks the release up on the pages of GitHub, which have no such limit,
// and Vercel keeps the answer for everyone: GitHub is asked once in a few minutes, however many
// ask here.
//
// It only names the version and the files. The app downloads those from GitHub, never from here.
'use strict';

const RELEASES = 'https://github.com/onlyfourhundredthree/4.fy/releases';
const SUMS = 'SHA256SUMS.txt';
const TAG = /^v\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/;
const LINE = /^[0-9a-f]{64} [ *]([0-9A-Za-z._-]+)$/;

/// The answer is kept this many seconds, and up to a day longer while GitHub cannot be reached.
const KEPT = 'public, max-age=0, s-maxage=300, stale-if-error=86400';

/// The handler, with `get` to load pages with.
function make({ get }) {
  const ask = (url, options) => get(url, { ...options, signal: AbortSignal.timeout(4000) });

  /// In the words of GitHub's API, as far as the app needs them.
  async function latest() {
    // The page of the latest release is that of its tag.
    const page = await ask(`${RELEASES}/latest`, { method: 'HEAD', redirect: 'manual' });
    const tag = (page.headers.get('location') || '').split('/').pop();
    if (!TAG.test(tag)) throw new Error(`latest: ${page.status}`);
    const file = (name, options) => ask(`${RELEASES}/download/${tag}/${name}`, options);
    // It has a line for every file, written once the file is there.
    const sums = await file(SUMS);
    if (!sums.ok) throw new Error(`${SUMS}: ${sums.status}`);
    const text = await sums.text();
    const names = text.split(/\r?\n/).map((l) => LINE.exec(l)).filter(Boolean).map((m) => m[1]);
    const assets = await Promise.all(names.map(async (name) => {
      const head = await file(name, { method: 'HEAD' });
      const size = Number(head.headers.get('content-length'));
      if (!head.ok || !(size > 0)) throw new Error(`${name}: ${head.status}`);
      return { name, size };
    }));
    return { tag_name: tag, assets: [...assets, { name: SUMS, size: Buffer.byteLength(text) }] };
  }

  return async function handler(req, res) {
    const send = (status, json) => {
      res.statusCode = status;
      res.setHeader('Content-Type', 'application/json');
      res.setHeader('Cache-Control', status === 200 ? KEPT : 'no-store');
      res.end(JSON.stringify(json));
    };
    if (req.method !== 'GET') return send(405, { error: 'method' });
    try {
      return send(200, await latest());
    } catch (e) {
      console.error('release', e && e.message);
      return send(502, { error: 'github' });
    }
  };
}

module.exports = make({ get: (url, options) => fetch(url, options) });
module.exports.make = make;
