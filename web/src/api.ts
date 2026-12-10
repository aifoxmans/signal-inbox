// API client — 严格按 docs/API.md 契约，同源 /api
export type AnyObj = Record<string, any>;

const TOKEN_KEY = 'si_token';
export const getToken = () => localStorage.getItem(TOKEN_KEY);
export const setToken = (t: string | null) => t ? localStorage.setItem(TOKEN_KEY, t) : localStorage.removeItem(TOKEN_KEY);

// Toast 桥：App 注册 handler，任意模块可弹提示
type ToastFn = (msg: string, kind?: 'ok' | 'err' | 'info') => void;
let toastFn: ToastFn = () => {};
export const registerToast = (fn: ToastFn) => { toastFn = fn; };
export const toast = (msg: string, kind: 'ok' | 'err' | 'info' = 'info') => toastFn(msg, kind);

let unauthorizedFn: () => void = () => {};
export const registerUnauthorized = (fn: () => void) => { unauthorizedFn = fn; };

export class ApiError extends Error {
  code: string; status: number;
  constructor(status: number, code: string, message: string) { super(message); this.status = status; this.code = code; }
}

async function request<T = any>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  const token = getToken();
  if (token) headers['Authorization'] = `Bearer ${token}`;
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  let res: Response;
  try {
    res = await fetch(path, { method, headers, body: body !== undefined ? JSON.stringify(body) : undefined });
  } catch (e) {
    throw new ApiError(0, 'NETWORK', '网络请求失败，请确认后端服务已启动');
  }
  const text = await res.text();
  let data: any = null;
  if (text) { try { data = JSON.parse(text); } catch { data = text; } }
  if (!res.ok) {
    const err = data?.error || {};
    const msg = err.message || `请求失败（HTTP ${res.status}）`;
    if (res.status === 401 && !path.includes('/auth/') && !path.includes('ticket/exchange')) {
      setToken(null); unauthorizedFn();
    }
    throw new ApiError(res.status, err.code || 'ERROR', msg);
  }
  return data as T;
}

export const api = {
  get: <T = any>(p: string) => request<T>('GET', p),
  post: <T = any>(p: string, b?: unknown) => request<T>('POST', p, b ?? {}),
  put: <T = any>(p: string, b?: unknown) => request<T>('PUT', p, b ?? {}),
  del: <T = any>(p: string) => request<T>('DELETE', p),
};

/** 统一错误提示并返回 true 表示已处理（供 catch 用） */
export function showError(e: unknown) {
  if (e instanceof ApiError) toast(`${e.message}${e.code && e.code !== 'ERROR' ? `（${e.code}）` : ''}`, 'err');
  else toast(e instanceof Error ? e.message : '未知错误', 'err');
}

export async function copyText(text: string, label = '已复制') {
  try { await navigator.clipboard.writeText(text); toast(label, 'ok'); }
  catch {
    const ta = document.createElement('textarea');
    ta.value = text; document.body.appendChild(ta); ta.select();
    document.execCommand('copy'); ta.remove(); toast(label, 'ok');
  }
}

export const fmtTime = (v?: string | number | null) => {
  if (!v) return '—';
  const d = typeof v === 'number' ? new Date(v < 1e12 ? v * 1000 : v) : new Date(v);
  if (isNaN(d.getTime())) return String(v);
  return d.toLocaleString('zh-CN', { hour12: false });
};
export const fmtDate = (v?: string | null) => v ? new Date(v).toLocaleDateString('zh-CN') : '—';
export const qs = (obj: Record<string, string | number | undefined>) => {
  const p = new URLSearchParams();
  Object.entries(obj).forEach(([k, v]) => { if (v !== undefined && v !== '') p.set(k, String(v)); });
  const s = p.toString(); return s ? `?${s}` : '';
};
