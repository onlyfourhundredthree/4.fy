// Tests of what the site says about the latest release, `site/api/release.js`, against a made-up
// GitHub:
//
//     node --test scripts/release-server.test.js
//
// `node scripts/release-server.test.js --serve 8788` serves it on 127.0.0.1 instead, with the real
// GitHub behind it, for the test of the app that is left out unless asked for
// (`FOURIFY_RELEASE_TEST_URL`, see `updater.rs`).
'use strict';

const assert = require('node:assert/strict');
const http = require('node:http');
const release = require('../site/api/release.js');

const BASE = 'https://github.com/onlyfourhundredthree/4.fy/releases';
const SETUP = 'Fourify-1.2.3-windows-x86_64-Setup.exe';
const APK = 'Fourify-1.2.3-android-arm64.apk';

/// GitHub with these pages: a tag that `latest` leads to, and files with their text or size.
function github({ tag = 'v1.2.3', files = {} } = {}) {
  const asked = [];
  const get = async (url, { method = 'GET', redirect } = {}) => {
    asked.push(`${method} ${url.slice(BASE.length)}`);
    const answer = (status, headers = {}, text = '') => ({ status, ok: status === 200, headers: new Headers(headers), text: async () => text });
    if (url === `${BASE}/latest`) {
      assert.equal(redirect, 'manual');
      return tag ? answer(302, { location: `${BASE}/tag/${tag}` }) : answer(302, { location: BASE });
    }
    const file = files[url.slice(`${BASE}/download/${tag}/`.length)];
    if (file === undefined) return answer(404);
    return typeof file === 'string' ? answer(200, {}, file) : answer(200, { 'content-length': String(file) });
  };
  return { get, asked };
}

async function call(get, method = 'GET') {
  const headers = {};
  let text;
  const res = { setHeader: (k, v) => (headers[k.toLowerCase()] = v), end: (t) => (text = t) };
  await release.make({ get })({ method, headers: {} }, res);
  return { status: res.statusCode, headers, json: JSON.parse(text) };
}

const at = process.argv.indexOf('--serve');
if (at > 0) {
  const port = Number(process.argv[at + 1]) || 8788;
  http.createServer(release).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}/api/release`));
} else {
  const { test } = require('node:test');
  const line = (name) => `${'a'.repeat(64)}  ${name}`;
  console.error = () => {};

  test('it names the version and the files, and the answer is kept for everyone', async () => {
    // Windows writes its line with a carriage return, Linux adds the one of the APK without.
    const sums = `${line(SETUP)}\r\n${line(APK)}\n`;
    const { get, asked } = github({ files: { 'SHA256SUMS.txt': sums, [SETUP]: 5000, [APK]: 4000 } });
    const { status, headers, json } = await call(get);
    assert.equal(status, 200);
    assert.deepEqual(json, {
      tag_name: 'v1.2.3',
      assets: [{ name: SETUP, size: 5000 }, { name: APK, size: 4000 }, { name: 'SHA256SUMS.txt', size: sums.length }],
    });
    assert.match(headers['cache-control'], /s-maxage=300/);
    assert.deepEqual(asked, ['HEAD /latest', 'GET /download/v1.2.3/SHA256SUMS.txt', `HEAD /download/v1.2.3/${SETUP}`, `HEAD /download/v1.2.3/${APK}`]);
  });

  test('before the APK is there it is left out', async () => {
    const { get } = github({ files: { 'SHA256SUMS.txt': line(SETUP), [SETUP]: 5000 } });
    assert.deepEqual((await call(get)).json.assets.map((a) => a.name), [SETUP, 'SHA256SUMS.txt']);
  });

  test('an answer that is not whole is none, and is not kept', async () => {
    const half = { 'SHA256SUMS.txt': `${line(SETUP)}\n${line(APK)}`, [SETUP]: 5000 };
    const broken = [github({ tag: null }), github({ tag: '..' }), github(), github({ files: half }), { get: async () => { throw new Error('no network'); } }];
    for (const { get } of broken) {
      const { status, headers, json } = await call(get);
      assert.deepEqual([status, headers['cache-control'], json], [502, 'no-store', { error: 'github' }]);
    }
  });

  test('names that are no file names lead nowhere', async () => {
    const { get, asked } = github({ files: { 'SHA256SUMS.txt': `${line('../../other')}\n${line(SETUP)}`, [SETUP]: 5000 } });
    assert.deepEqual((await call(get)).json.assets.map((a) => a.name), [SETUP, 'SHA256SUMS.txt']);
    assert.ok(!asked.some((a) => a.includes('other')));
  });

  test('it only answers questions', async () => {
    const { get, asked } = github();
    assert.equal((await call(get, 'POST')).status, 405);
    assert.deepEqual(asked, []);
  });
}
