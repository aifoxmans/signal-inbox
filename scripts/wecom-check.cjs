// Local-only counterpart for the real WeCom HTTP adapter, using an independent Node codec.
const assert = require('node:assert/strict');
const { createServer } = require('node:http');
const {
  createHmac,
  createHash,
  createCipheriv,
  createDecipheriv,
  randomBytes,
  randomUUID,
} = require('node:crypto');
const { setTimeout: wait } = require('node:timers/promises');
const base = 'http://127.0.0.1:8080';
const corp = 'wwTestCorp',
  key = randomBytes(32),
  token = 'FixtureTokenABC123',
  appSecret = 'UnitTestSecret1998';
const messages = [];
const png = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
  'base64',
);
let uploaded = 0,
  downloaded = 0;
let refresh = 0;
let holdMedia, releaseMedia;
const provider = createServer(async (req, res) => {
  const url = new URL(req.url, base);
  const send = (data) => res.end(JSON.stringify(data));
  if (url.pathname === '/cgi-bin/gettoken') {
    assert.equal(url.searchParams.get('corpid'), corp);
    assert.equal(url.searchParams.get('corpsecret'), appSecret);
    return send({ errcode: 0, access_token: 'test-' + ++refresh, expires_in: 7200 });
  }
  if (url.searchParams.get('access_token') === 'test-1') return send({ errcode: 42001 });
  if (url.pathname === '/cgi-bin/media/upload') {
    assert.equal(url.searchParams.get('type'), 'image');
    assert.match(req.headers['content-type'], /multipart\/form-data/);
    const parts = [];
    for await (const chunk of req) parts.push(chunk);
    const raw = Buffer.concat(parts);
    assert.ok(raw.includes('name="media"') && raw.includes(png));
    uploaded++;
    return send({ type: 'image', media_id: 'uploaded-photo', created_at: Date.now() });
  }
  if (url.pathname === '/cgi-bin/media/get') {
    assert.equal(url.searchParams.get('media_id'), 'staff-photo');
    downloaded++;
    if (holdMedia) await holdMedia;
    return res.writeHead(200, { 'content-type': 'image/png' }).end(png);
  }
  assert.equal(url.pathname, '/cgi-bin/message/send');
  let raw = '';
  for await (const chunk of req) raw += chunk;
  const v = JSON.parse(raw);
  assert.equal(v.agentid, 1000111);
  assert.ok(['text', 'markdown', 'image'].includes(v.msgtype));
  messages.push(v);
  send({ errcode: 0 });
});
async function api(path, payload, auth, method = 'POST', status = 200) {
  const body = payload ? JSON.stringify(payload) : undefined;
  const headers = { 'content-type': 'application/json' };
  if (auth) headers.authorization = 'Bearer ' + auth;
  if (path.startsWith('integration/'))
    headers['x-erp-signature'] = createHmac('sha256', 'wecom-test').update(body).digest('hex');
  const res = await fetch(base + '/api/' + path, { method, body, headers });
  assert.equal(res.status, status, path + ' HTTP ' + res.status);
  return res.json();
}
function sign(timestamp, nonce, cipher) {
  return createHash('sha1').update([timestamp, nonce, cipher, token].sort().join('')).digest('hex');
}
function encode(text, receiver = corp) {
  const n = Buffer.alloc(4);
  n.writeUInt32BE(Buffer.byteLength(text));
  const raw = Buffer.concat([randomBytes(16), n, Buffer.from(text + receiver)]);
  const pad = 32 - (raw.length % 32);
  const aes = createCipheriv('aes-256-cbc', key, key.subarray(0, 16)).setAutoPadding(false);
  return Buffer.concat([aes.update(Buffer.concat([raw, Buffer.alloc(pad, pad)])), aes.final()]).toString(
    'base64',
  );
}
function decode(xml) {
  const extract = (name) =>
    xml
      .split('<' + name + '>')[1]
      .split('</' + name + '>')[0]
      .replace(/^<!\[CDATA\[|\]\]>$/g, '');
  const cipher = extract('Encrypt');
  assert.equal(extract('MsgSignature'), sign(extract('TimeStamp'), extract('Nonce'), cipher));
  const aes = createDecipheriv('aes-256-cbc', key, key.subarray(0, 16)).setAutoPadding(false);
  const raw = Buffer.concat([aes.update(Buffer.from(cipher, 'base64')), aes.final()]);
  assert.equal(raw.subarray(20 + raw.readUInt32BE(16), raw.length - raw.at(-1)).toString(), corp);
  return raw.subarray(20, 20 + raw.readUInt32BE(16)).toString();
}
let seq = 100,
  callback;
async function inbound(text, who = 'alex', msg = ++seq, status = 200, agent = 1000111) {
  const cipher = encode(
    '<xml><ToUserName><![CDATA[' +
      corp +
      ']]></ToUserName><FromUserName><![CDATA[' +
      who +
      ']]></FromUserName>' +
      (text === '[photo]'
        ? '<MsgType>image</MsgType><MediaId>staff-photo</MediaId>'
        : '<MsgType>text</MsgType>') +
      '<Content><![CDATA[' +
      text +
      ']]></Content><MsgId>' +
      msg +
      '</MsgId><AgentID>' +
      agent +
      '</AgentID></xml>',
  );
  const timestamp = String(Math.floor(Date.now() / 1000)),
    nonce = '123456';
  const query = new URLSearchParams({ timestamp, nonce, msg_signature: sign(timestamp, nonce, cipher) });
  const res = await fetch(callback + '?' + query, {
    method: 'POST',
    body: '<xml><Encrypt><![CDATA[' + cipher + ']]></Encrypt></xml>',
  });
  assert.equal(res.status, status, 'callback status for ' + text.split(' ')[0]);
  const xml = await res.text();
  return xml && res.ok ? decode(xml) : '';
}
async function main() {
  await new Promise((resolve) => provider.listen(8096, '127.0.0.1', resolve));
  const erp_tenant_id = randomUUID();
  await api('integration/erp/tenants', { erp_tenant_id, admin_email: 'alex@example.test' });
  const login = async (email) =>
    api('integration/erp/ticket/exchange', {
      ticket: (await api('integration/erp/ticket', { erp_tenant_id, email })).ticket,
    });
  const owner = await login('alex@example.test'),
    other = await login('sam@example.test');
  const path = 'webchat/reception';
  await api(path, {}, other.token, 'PUT', 403);
  assert.deepEqual(await api(path, null, other.token, 'GET'), { can_manage: false });
  const bindings = [
    { agent: owner.user.id, userid: 'alex' },
    { agent: other.user.id, userid: 'sam' },
  ];
  const config = { enabled: true, corp_id: corp, provider: 'wecom', bindings };
  const full = {
    ...config,
    app_id: '1000111',
    app_secret: appSecret,
    token,
    aes_key: key.toString('base64').slice(0, 43),
  };
  const save = (v, expected = 200) => api(path, v, owner.token, 'PUT', expected);
  await save({ ...full, provider: 'signal' }, 400);
  await save({ ...full, bindings: [{ agent: owner.user.id, userid: '@all' }] }, 400);
  await save({ ...full, bindings: [{ agent: randomUUID(), userid: 'alex' }] }, 400);
  const cfg = await save(full);
  callback = base + cfg.callback;
  for (const k of ['app_secret', 'token', 'app_id', 'aes_key']) {
    assert.ok(!JSON.stringify(cfg).includes(full[k]) && cfg.masked[k].includes('••'));
  }
  await save({ ...config, app_id: '1000112' }, 400);
  await save(config);
  const nonce = '1345',
    timestamp = String(Math.floor(Date.now() / 1000)),
    echostr = encode('echo-ok');
  const q = new URLSearchParams({
    timestamp,
    nonce,
    echostr,
    msg_signature: sign(timestamp, nonce, echostr),
  });
  assert.equal(await (await fetch(callback + '?' + q)).text(), 'echo-ok');
  q.set('msg_signature', 'invalid');
  assert.equal((await fetch(callback + '?' + q)).status, 403);
  for (const [ts, echo] of [
    ['1', echostr],
    [timestamp, encode('echo-ok', 'another-company')],
  ]) {
    const invalid = new URLSearchParams({
      timestamp: ts,
      nonce,
      echostr: echo,
      msg_signature: sign(ts, nonce, echo),
    });
    assert.equal((await fetch(callback + '?' + invalid)).status, 403);
  }
  await inbound('帮助', 'alex', ++seq, 403, 123);
  assert.equal(await inbound('列表', 'unbound'), '');
  await api(path + '/test', { agent: owner.user.id }, owner.token);
  assert.equal(refresh, 2);
  assert.equal(messages.pop().touser, 'alex');
  const site = await api('webchat/sites', { name: 'WeCom' }, owner.token);
  const guest = await api('public/chat/session', { platform: 'h5', site: site.id });
  const send = async (text) => api('public/chat/messages', { client_id: randomUUID(), text }, guest.token);
  const pushed = async () => {
    for (let i = 0; i < 100 && !messages.length; i++) await wait(100);
    assert.ok(messages.length, 'expected queued app notification');
    return messages.shift();
  };
  await send('咨询发货');
  const first = await pushed();
  assert.equal(first.touser, 'alex|sam');
  assert.ok(first.markdown.content.startsWith('**咨询发货**'));
  const label = first.markdown.content.match(/#([a-f0-9]{8})/)[1];
  assert.ok((await inbound('列表')).includes(label));
  assert.ok((await inbound('当前')).includes(label));
  assert.match(await inbound('回复 ' + label + ' hi'), /请先/);
  assert.match(await inbound('认领 ' + label), /已认领/);
  assert.match(await inbound('认领 ' + label, 'sam'), /其他客服/);
  await send('新消息');
  assert.equal((await pushed()).touser, 'alex');
  assert.match(await inbound('查看 ' + label), /新消息/);
  assert.match(await inbound('现在就处理'), /已回复/);
  assert.match(await inbound('回复 错误编号 内容'), /客服指令/);
  assert.match(await inbound('进入 ' + label), /已进入/);
  assert.match(await inbound('当前'), /当前固定/);
  assert.match(await inbound('退出'), /已退出/);
  assert.match(await inbound('不要发送'), /未发送/);
  assert.match(await inbound('进入 ' + label), /已进入/);
  const photoId = ++seq;
  assert.match(await inbound('[photo]', 'alex', photoId), /正在发送图片/);
  assert.match(await inbound('[photo]', 'alex', photoId), /已处理/);
  assert.match((await pushed()).text.content, /图片已发送/);
  assert.equal(downloaded, 1);
  const photo = (await api('public/chat/messages', null, guest.token, 'GET')).messages.find(
    (m) => m.role === 'agent' && m.file,
  );
  const access = await api('public/chat/files/' + photo.file + '/access', {}, guest.token);
  assert.equal(access.mime, 'image/png');
  const f = await api(
    'public/chat/files',
    { client_id: randomUUID(), size: png.length, content_type: 'image/png' },
    guest.token,
  );
  const headers = Object.fromEntries(
    Object.entries(f.upload.headers).map(([k, v]) => [k, Array.isArray(v) ? v.join(', ') : v]),
  );
  assert.ok((await fetch(f.upload.url, { method: 'PUT', headers, body: png })).ok);
  await api('public/chat/files/' + f.id + '/complete', {}, guest.token);
  await api('public/chat/messages', { client_id: randomUUID(), file: f.id }, guest.token);
  assert.match((await pushed()).markdown.content, /访客发来一张图片/);
  const native = await pushed();
  assert.equal(native.image.media_id, 'uploaded-photo');
  assert.equal(native.touser, 'alex');
  assert.equal(uploaded, 1);
  const reply = '回复 ' + label + ' 你好 & 欢迎';
  const requestId = ++seq;
  assert.match(await inbound(reply, 'alex', requestId), /已回复/);
  assert.match(await inbound(reply, 'alex', requestId), /已处理/);
  assert.match(await inbound('转接 ' + label + ' sam'), /已转接/);
  assert.equal((await pushed()).touser, 'sam');
  assert.match(await inbound(reply), /其他客服/);
  assert.match(await inbound('这条不能发给已转接会话'), /未发送/);
  assert.match(await inbound('结束 ' + label, 'sam'), /已结束/);
  const history = await api('public/chat/messages', null, guest.token, 'GET');
  assert.equal(history.status, 'closed');
  assert.equal(history.messages.filter((m) => m.role === 'agent' && m.text === '你好 & 欢迎').length, 1);
  assert.deepEqual(
    history.messages.filter((m) => m.role === 'agent' && m.text).map((m) => m.text),
    ['现在就处理', '你好 & 欢迎'],
  );
  assert.equal(history.messages.filter((m) => m.role === 'agent' && m.file).length, 1);
  const openGuest = async () => {
    const g = await api('public/chat/session', { platform: 'h5', site: site.id });
    await api('public/chat/messages', { client_id: randomUUID(), text: '人工咨询', human: true }, g.token);
    const label = (await pushed()).markdown.content.match(/#([a-f0-9]{8})/)[1];
    await wait(100);
    return { ...g, label };
  };
  const one = await openGuest();
  assert.match(await inbound('直接认领回复'), /已回复/);
  assert.match(await inbound('认领 ' + one.label, 'sam'), /其他客服/);
  const two = await openGuest();
  assert.match(await inbound('不要串聊'), /多位访客/);
  assert.match(await inbound('进入 ' + two.label), /已进入/);
  assert.match(await inbound('只发给第二位'), /已回复/);
  const texts = async (g) =>
    (await api('public/chat/messages', null, g.token, 'GET')).messages
      .filter((m) => m.role === 'agent')
      .map((m) => m.text);
  assert.deepEqual(await texts(one), ['直接认领回复']);
  assert.deepEqual(await texts(two), ['只发给第二位']);
  holdMedia = new Promise((resolve) => {
    releaseMedia = resolve;
  });
  try {
    assert.match(await inbound('[photo]'), /正在发送图片/);
    for (let i = 0; i < 100 && downloaded < 2; i++) await wait(50);
    assert.equal(downloaded, 2);
    assert.match(await inbound('转接 ' + two.label + ' sam'), /已转接/);
  } finally {
    releaseMedia();
  }
  const notices = [await pushed(), await pushed()];
  assert.match(notices.find((m) => m.touser === 'alex').text.content, /图片未发送/);
  assert.ok(notices.some((m) => m.touser === 'sam'));
  assert.deepEqual(await texts(two), ['只发给第二位']);
  console.log('WeCom quick replies, session isolation, native images and signed S3C transfers OK');
  await save({ ...config, enabled: false });
  await inbound('帮助', 'sam', ++seq, 403);
  await send('请求人工');
  await wait(1250);
  assert.equal(messages.length, 0);
  assert.equal(
    await (
      await fetch(
        callback +
          '?' +
          new URLSearchParams({
            timestamp,
            nonce,
            echostr,
            msg_signature: sign(timestamp, nonce, echostr),
          }),
      )
    ).text(),
    'echo-ok',
  );
  await api(path, null, owner.token, 'DELETE');
  assert.equal((await api(path, null, owner.token, 'GET')).configured, false);
  console.log(
    'WeCom encrypted callback, AI handoff, token refresh, ownership, idempotency, transfer and closure OK',
  );
}
main()
  .finally(() => provider.close())
  .catch((e) => {
    console.error(e);
    process.exit(1);
  });
