import React, { useEffect, useState } from 'react';
import { downloadImage, uploadImage, headers, maxBytes, imageType, type Ticket } from './transfer';
export const root = '/api/public/chat';
export function normalizeLogo(input: string) {
  const value = input.trim();
  if (/^https:\/\//i.test(value)) return value;
  const data = value.replace(/\s/g, '');
  // Identify common pasted raw Base64 prefixes for preview. The server verifies the decoded bytes.
  const type = data.startsWith('UklGR')
    ? 'webp'
    : data.startsWith('iVBORw0KGgo')
      ? 'png'
      : data.startsWith('/9j/')
        ? 'jpeg'
        : data.startsWith('R0lGOD')
          ? 'gif'
          : '';
  return type ? 'data:image/' + type + ';base64,' + data : data;
}
export async function request(path: string, token = '', body?: any) {
  const headers: Record<string, string> = {};
  if (token) headers.Authorization = 'Bearer ' + token;
  if (body) headers['Content-Type'] = 'application/json';
  const res = await fetch(root + path, {
    headers,
    method: body ? 'POST' : 'GET',
    body: JSON.stringify(body),
  });
  const data = await res.json();
  if (!res.ok)
    throw Object.assign(new Error(data.error?.message || 'Request failed'), { status: res.status });
  return data;
}
async function direct(t: Ticket, body?: ArrayBuffer) {
  const res = await fetch(t.url, {
    method: t.method,
    headers: headers(t),
    body,
    credentials: 'omit',
    redirect: 'error',
    referrerPolicy: 'no-referrer',
    cache: 'no-store',
  });
  if (!res.ok) throw Error('Transfer failed');
  return res;
}
const ids = new WeakMap<File, string>();
export async function upload(file: File, token: string) {
  if (file.size > maxBytes) throw Error('Max 5 MiB');
  const id = ids.get(file) || clientId();
  ids.set(file, id);
  return uploadImage(
    (path, body) => request(path, token, body),
    async (t, data) => {
      await direct(t, data);
    },
    id,
    await file.arrayBuffer(),
  );
}
export function FileImage({ id, token }: { id: string; token: string }) {
  const [url, set] = useState(''),
    [retry, reload] = useState(0);
  useEffect(() => {
    let alive = true,
      link = '';
    set('');
    downloadImage(
      (path, body) => request(path, token, body),
      id,
      async (t, mime) => {
        const res = t
          ? await direct(t)
          : await fetch(root + '/files/' + id, { headers: { Authorization: 'Bearer ' + token } });
        if (!res.ok || Number(res.headers.get('content-length')) > maxBytes) throw Error();
        const bytes = await res.arrayBuffer();
        if (imageType(bytes) !== mime) throw Error();
        return new Blob([bytes], { type: mime });
      },
    )
      .then((blob) => {
        if (alive) {
          link = URL.createObjectURL(blob);
          set(link);
        }
      })
      .catch(() => {
        if (alive) set('failed');
      });
    return () => {
      alive = false;
      if (link) URL.revokeObjectURL(link);
    };
  }, [id, token, retry]);
  if (url === 'failed') return <button onClick={() => reload(retry + 1)}>↻ Image</button>;
  return url ? (
    <a href={url} target="_blank" rel="noreferrer">
      <img src={url} alt="Image" onError={() => set('failed')} />
    </a>
  ) : (
    <span>…</span>
  );
}
export function Bubble({ m, token, visitor = false, read, labels }: any) {
  const own = visitor ? m.role === 'visitor' : m.role !== 'visitor';
  return (
    <article className={'sc-line ' + (own ? 'sc-own' : '')}>
      <small>
        {m.role === 'ai' ? 'AI' : m.role === 'visitor' ? labels?.guest || '访客' : labels?.agent || '客服'} ·{' '}
        {new Date(m.ts_ms).toLocaleString([], {
          month: 'numeric',
          day: 'numeric',
          hour: '2-digit',
          minute: '2-digit',
        })}
      </small>
      <div>
        {m.file && <FileImage id={m.file} token={token} />}
        {m.text}
      </div>
      {own && read >= m.seq && <small>{labels?.read || '已读'}</small>}
    </article>
  );
}
export const clientId = () => Date.now().toString(36) + '-' + Math.random().toString(36).slice(2);
