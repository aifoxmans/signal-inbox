// Run the actual packaged SDKs with a mini-program runtime adapter and the CI server.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { unzipSync, strFromU8 } from 'fflate';
import { createHmac, randomUUID } from 'node:crypto';
import vm from 'node:vm';
import { setTimeout as wait } from 'node:timers/promises';
const root = 'http://127.0.0.1:8080';
const post = async (url, body, t) => {
  const response = await fetch(root + '/api/' + url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + t },
    body: JSON.stringify(body),
  });
  assert.equal(response.status, 200);
  return response.json();
};
const { token } = await post('auth/register', {
  email: 'sdk@example.test',
  tenant_name: 'SDK',
  password: 'example-123',
});
const { id, signing_key } = await post(
  'webchat/sites',
  { name: 'SDK', wechat: ['wx-demo'], alipay: ['ali-demo'] },
  token,
);
for (const platform of ['wechat', 'alipay']) {
  const files = unzipSync(readFileSync('dist/sdk/' + platform + '.zip'));
  for (const doc of ['docs/webchat.md', 'docs/webchat-ai.md']) {
    assert.equal(strFromU8(files[doc]), readFileSync('public/' + doc, 'utf8'));
  }
  for (const [file, data] of Object.entries(files)) {
    if (file.endsWith('.js')) new vm.Script(strFromU8(data), { filename: file });
    if (file.endsWith('.json')) JSON.parse(strFromU8(data));
  }
  const mod = { exports: {} };
  const transfer = {};
  vm.runInNewContext(strFromU8(files['signal/transfer.js']), { exports: transfer });
  vm.runInNewContext(strFromU8(files['signal/core.js']), {
    module: mod,
    require: () => transfer,
    setInterval,
    clearInterval,
  });
  let cached = '',
    snapshot = {},
    received = 0;
  const ali = platform === 'alipay';
  const api = {
    getSystemInfoSync: () => ({ language: 'en' }),
    setStorageSync: (k, v) => {
      cached = ali ? k.data : v;
    },
    getStorageSync: () => (ali ? { data: cached } : cached),
    getFileSystemManager: () => ({
      readFile: (o) =>
        o.success({
          data: Uint8Array.from(
            Buffer.from(
              'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
              'base64',
            ),
          ).buffer,
        }),
    }),
    downloadFile: async (o) => {
      const res = await fetch(o.url, { headers: ali ? o.headers : o.header });
      if (!res.ok) return o.fail();
      assert.equal((await res.arrayBuffer()).byteLength, 68);
      o.success({ [ali ? 'apFilePath' : 'tempFilePath']: 'test.png' });
    },
    request: async (o) => {
      const r = await fetch(o.url, {
        method: o.method,
        headers: ali ? o.headers : o.header,
        body: o.method === 'PUT' ? o.data : JSON.stringify(o.data),
      });
      o.success({
        [ali ? 'status' : 'statusCode']: r.status,
        data: o.method === 'PUT' ? await r.text() : await r.json(),
      });
    },
    connectSocket: (o) => {
      const ws = new WebSocket(o.url);
      return {
        onOpen: (f) => (ws.onopen = f),
        send: (m) => ws.send(m.data),
        onMessage: (f) =>
          (ws.onmessage = () => {
            received++;
            f();
          }),
        onClose: (f) => (ws.onclose = f),
        onError: (f) => (ws.onerror = f),
        close: () => ws.close(),
      };
    },
  };
  const sdk = mod.exports(api, platform, { baseUrl: root, appId: ali ? 'ali-demo' : 'wx-demo', siteId: id });
  sdk.subscribe((s) => (snapshot = s));
  const until = async (predicate) => {
    for (let i = 0; i < 100; i++) {
      if (predicate()) return;
      await wait(40);
    }
    throw Error('SDK timeout ' + platform);
  };
  try {
    await sdk.init();
    await until(() => received > 0);
    // Use the published server-side example to sign a test member for both SDKs.
    const example = strFromU8(files['docs/webchat.md']).match(/```js\r?\n([\s\S]+?)\r?\n```/)[1];
    const issue = vm.runInNewContext(example.replace(/^import .*\r?\n\s*export /, '') + '\nissueChatIdentity', {
      process: { env: { CHAT_SITE_ID: id, CHAT_SECRET: signing_key } },
      randomUUID,
      createHmac,
    });
    assert.throws(() => issue(null), /Login required/);
    await sdk.identify(issue({ id: 'member1', displayName: '测试访客' }));
    if (ali) await until(() => snapshot.messages.some((m) => m.text === 'wechat'));
    await sdk.send({ text: platform, human: true });
    await until(() => snapshot.messages.some((m) => m.text === platform));
    const pic = { path: 'test.png' };
    await sdk.send(pic);
    await until(() => snapshot.messages.some((m) => m.file === pic.file && m.src === 'test.png'));
    sdk.pause();
    sdk.resume();
    await sdk.logout();
    await until(() => snapshot.ready && !snapshot.messages.length);
    console.log(platform, 'session, WSS adapter, member history, handoff and logout OK');
  } finally {
    sdk.pause();
  }
}
