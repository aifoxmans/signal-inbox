// Also compiled into each native mini program. Keep this module independent of DOM APIs.
export type Ticket = {
  url: string;
  method: 'GET' | 'PUT';
  headers: Record<string, string | string[]>;
  expires_at: string;
};
type Control = (path: string, body: object) => Promise<any>;
export const maxBytes = 5 * 1024 * 1024;
export function imageType(data: ArrayBuffer) {
  if (data.byteLength < 24 || data.byteLength > maxBytes) throw Error('Invalid image size (max 5 MiB)');
  const b = new Uint8Array(data);
  const has = (offset: number, ...parts: number[]) => parts.every((x, i) => b[i + offset] === x);
  if (has(0, 137, 80, 78, 71, 13, 10, 26, 10) && has(12, 73, 72, 68, 82)) return 'image/png';
  if (has(0, 255, 216, 255) && has(b.length - 2, 255, 217)) return 'image/jpeg';
  if (has(0, 82, 73, 70, 70) && has(8, 87, 69, 66, 80)) return 'image/webp';
  throw Error('Choose JPEG, PNG or WebP');
}
export function headers(ticket: Ticket) {
  const result: Record<string, string> = {};
  for (const k of Object.keys(ticket.headers)) {
    const v = ticket.headers[k];
    result[k] = Array.isArray(v) ? v.join(', ') : v;
  }
  return result;
}
export async function uploadImage(
  control: Control,
  put: (t: Ticket, data: ArrayBuffer) => Promise<void>,
  client_id: string,
  data: ArrayBuffer,
): Promise<string> {
  const body = { client_id, size: data.byteLength, content_type: imageType(data) };
  for (let attempt = 0; attempt < 2; attempt++) {
    const { id, upload, committed } = await control('/files', body);
    if (committed) return id;
    const path = '/files/' + id;
    try {
      await put(upload, data);
    } catch {
      if (!attempt) continue;
      await control(path + '/abort', {}).catch(() => {});
      throw Error('Image upload failed');
    }
    // Once completion is attempted, reconcile on retry instead of cancelling an uncertain commit.
    const result = await control(path + '/complete', {});
    if (result.committed && result.id === id) return id;
    break;
  }
  throw Error('Image upload failed');
}
export async function downloadImage<T>(
  control: Control,
  id: string,
  read: (ticket: Ticket | null, mime: string) => Promise<T>,
): Promise<T> {
  for (let attempt = 0; attempt < 2; attempt++) {
    const access = await control('/files/' + id + '/access', {});
    if (access.legacy) return read(null, access.mime);
    try {
      return await read(access.request, access.mime);
    } catch {
      /* Obtain a fresh short-lived signature. */
    }
  }
  throw Error('Image unavailable');
}
