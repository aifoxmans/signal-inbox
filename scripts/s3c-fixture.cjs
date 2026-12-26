// Test-only control plane and cross-origin storage, on separate loopback ports.
const { createServer } = require('node:http');
const sessions = new Map(),
  objects = new Map();
async function read(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  return Buffer.concat(chunks);
}
function ticket(s, method) {
  return {
    url: 'http://127.0.0.1:8099/' + s.id + '?ticket=' + s.tickets++,
    method,
    headers: { 'X-Test': [s.id], ...(method === 'PUT' ? { 'Content-Type': [s.mime] } : {}) },
    expires_at: new Date(Date.now() + 60000).toISOString(),
  };
}
createServer(async (req, res) => {
  const fail = (code) => res.writeHead(code).end();
  const send = (v) => res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(v));
  const tenant = req.headers.authorization === 'Bearer tenant-fixture';
  if (!tenant && req.headers.authorization !== 'Bearer fixture') return fail(403);
  const body = JSON.parse((await read(req)).toString() || '{}');
  const [, v, resource, id, action] = req.url.split('/');
  if (v !== 'v1') return fail(404);
  if (resource === 'uploads') {
    if (!id && req.method === 'POST') {
      const key = req.headers['idempotency-key'];
      if (
        !key ||
        body.bucket !== 'assets' ||
        !body.key.startsWith('signal-inbox/') ||
        tenant !== body.key.startsWith('signal-inbox/browser/') ||
        !body.size ||
        !body.content_type
      )
        return fail(400);
      const id = 'du_' + key;
      if (!sessions.has(id)) {
        sessions.set(id, {
          id,
          status: 'url_issued',
          declared_bytes: body.size,
          logical_key: body.bucket + '/' + body.key,
          mime: body.content_type,
          tickets: 0,
        });
        return fail(503); // simulate a lost response after reservation
      }
      const s = sessions.get(id);
      return send({ ...s, upload: ticket(s, 'PUT') });
    }
    const s = sessions.get(id);
    if (!s) return fail(404);
    if (req.method === 'GET') return send(s);
    if (req.method === 'DELETE' && s.status === 'url_issued') {
      sessions.delete(id);
      objects.delete(id);
      return fail(204);
    }
    if (action === 'complete' && req.method === 'POST') {
      if (objects.get(id)?.length !== s.declared_bytes) return fail(409);
      s.status = 'committed';
      return fail(503); // lost completion acknowledgement, must query status
    }
  }
  if (resource === 'objects' && req.method === 'POST') {
    const s = Array.from(sessions.values()).find(
      (s) => s.logical_key === body.bucket + '/' + body.key && s.status === 'committed',
    );
    if (!s) return fail(404);
    if (id === 'presign' && body.method === 'GET')
      return send({
        bucket: body.bucket,
        key: body.key,
        size_bytes: s.declared_bytes,
        request: ticket(s, 'GET'),
      });
    if (id === 'delete') {
      objects.delete(s.id);
      sessions.delete(s.id);
      return fail(204);
    }
  }
  fail(400);
}).listen(8098, '127.0.0.1');
createServer(async (req, res) => {
  res.setHeader('Access-Control-Allow-Origin', '*');
  res.setHeader('Access-Control-Allow-Methods', 'GET, PUT');
  res.setHeader('Access-Control-Allow-Headers', 'Content-Type, X-Test');
  const fail = (code) => res.writeHead(code).end();
  if (req.method === 'OPTIONS') return fail(204);
  const url = new URL(req.url, 'http://localhost');
  const s = sessions.get(url.pathname.slice(1));
  if (!s) return fail(404);
  if (req.headers.authorization || req.headers.cookie || req.headers['x-test'] !== s.id) return fail(401);
  if (req.method === 'PUT' && s.status === 'url_issued') {
    const bytes = await read(req);
    if (bytes.length !== s.declared_bytes || req.headers['content-type'] !== s.mime) return fail(400);
    objects.set(s.id, bytes);
    return fail(200);
  }
  if (req.method === 'GET' && s.status === 'committed') {
    // Force every client to re-sign its first expired request.
    if (!s.expired) s.expired = req.url;
    if (s.expired === req.url) return fail(403);
    return res.writeHead(200, { 'Content-Type': s.mime }).end(objects.get(s.id));
  }
  fail(403);
}).listen(8099, '127.0.0.1');

// Isolated OpenAI-compatible endpoint for image recognition and grounded replies.
createServer(async (req, res) => {
  if (req.url !== '/chat/completions' || req.headers.authorization !== 'Bearer fixture')
    return res.writeHead(403).end();
  const { messages } = JSON.parse((await read(req)).toString());
  const user = messages[1].content;
  let content = '请问希望发往哪个地区？';
  if (Array.isArray(user)) {
    if (!user[1]?.image_url?.url.startsWith('data:image/png;base64,')) return res.writeHead(400).end();
    content = '求推荐美国海外仓，一件代发每天 300 单，预算 5000 元';
  } else if (messages[0].content.includes('support')) {
    content = JSON.stringify({ answer: '退货期限为 14 天。', quote: '14 days' });
  } else if (messages[0].content.includes('评分器')) {
    content = JSON.stringify({
      score: 85,
      category: '物流',
      reason: '求推荐',
      intent_type: 'recommendation',
      urgency: 'high',
    });
  }
  res
    .writeHead(200, { 'Content-Type': 'application/json' })
    .end(JSON.stringify({ choices: [{ message: { content } }] }));
}).listen(8097, '127.0.0.1');
