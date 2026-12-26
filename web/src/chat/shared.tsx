import React, { useEffect, useState } from 'react';
export const root = '/api/public/chat';
export async function request(path: string, token = '', body?: any) {
  const headers: Record<string, string> = {};
  if (token) headers.Authorization = 'Bearer ' + token;
  if (body && !(body instanceof FormData)) headers['Content-Type'] = 'application/json';
  const res = await fetch(root + path, {
    headers,
    method: body ? 'POST' : 'GET',
    body: body instanceof FormData ? body : JSON.stringify(body),
  });
  const data = await res.json();
  if (!res.ok)
    throw Object.assign(new Error(data.error?.message || 'Request failed'), { status: res.status });
  return data;
}
export async function upload(file: File, token: string) {
  if (file.size > 5242880) throw Error('Max 5 MB');
  const f = new FormData();
  f.append('file', file);
  return (await request('/files', token, f)).id;
}
function FileImage({ id, token }: { id: string; token: string }) {
  const [url, set] = useState('');
  useEffect(() => {
    let alive = true,
      link = '';
    fetch(root + '/files/' + id, { headers: { Authorization: 'Bearer ' + token } })
      .then((r) => {
        if (!r.ok) throw Error();
        return r.blob();
      })
      .then((blob) => {
        if (alive) {
          link = URL.createObjectURL(blob);
          set(link);
        }
      })
      .catch(() => {});
    return () => {
      alive = false;
      if (link) URL.revokeObjectURL(link);
    };
  }, [id, token]);
  return url ? (
    <a href={url} target="_blank" rel="noreferrer">
      <img src={url} alt="Image" />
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
