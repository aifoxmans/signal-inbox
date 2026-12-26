// Verify attachment state transitions against the local CI fixture only.
const assert = require('node:assert/strict');
const { setTimeout: wait } = require('node:timers/promises');
const root = 'http://127.0.0.1:8080/api/';
async function request(path, token, body = {}, expected = 200, method = 'POST') {
  const r = await fetch(root + path, {
    method,
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token },
    body: JSON.stringify(body),
  });
  assert.equal(r.status, expected, path);
  if (expected === 200) return r.json();
}
async function test() {
  const owner = (
    await request('auth/register', '', {
      email: 'storage@example.test',
      password: 'example-123',
      tenant_name: 'Storage',
    })
  ).token;
  const site = (await request('webchat/sites', owner, { name: 'Files' })).id;
  const guest = async () => (await request('public/chat/session', '', { site, platform: 'h5' })).token;
  const a = await guest(),
    b = await guest();
  const files = 'public/chat/files';
  const bytes = Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
    'base64',
  );
  const spec = { size: bytes.length, content_type: 'image/png', client_id: 'test-upload' };
  await request(files, a, { ...spec, size: 5242881 }, 400);
  await request(files, a, { ...spec, content_type: 'text/html' }, 400);
  const { id, upload } = await request(files, a, spec);
  const path = files + '/' + id;
  assert.equal((await request(files, a, spec)).id, id);
  await request(files, a, { ...spec, size: 100 }, 409);
  await request(path + '/complete', a, {}, 409);
  await request(path + '/access', a, {}, 404);
  await request('public/chat/messages', a, { client_id: 'pending', file: id }, 404);
  const put = await fetch(upload.url, { method: upload.method, body: bytes, headers: upload.headers });
  assert.ok(put.ok);
  await request(path + '/complete', b, {}, 404);
  await request(path + '/abort', b, {}, 404);
  assert.ok((await request(path + '/complete', a)).committed);
  assert.ok((await request(files, a, spec)).committed);
  await request(path + '/access', b, {}, 404);
  await request(path + '/abort', a, {}, 404);
  await request('public/chat/messages', a, { client_id: 'attached', file: id });
  await request('public/chat/messages', a, { client_id: 'reused', file: id }, 404);
  const { request: read } = await request(path + '/access', owner);
  const pending = await request(files, a, { ...spec, client_id: 'test-abort' });
  await request(files + '/' + pending.id + '/abort', a);
  assert.equal((await fetch(pending.upload.url, { headers: pending.upload.headers })).status, 404);
  await request('tenant/data', owner, {}, 200, 'DELETE');
  await request(path + '/access', owner, {}, 404);
  for (let i = 0; i < 50; i++) {
    if ((await fetch(read.url, { headers: read.headers })).status === 404) return;
    await wait(100);
  }
  throw Error('Remote attachment remained after deletion');
}
test()
  .then(() => console.log('S3C ownership, lifecycle and deletion OK'))
  .catch((error) => {
    console.error(error);
    process.exit(1);
  });
