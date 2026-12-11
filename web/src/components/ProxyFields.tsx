import React, { useState } from 'react';
import { api, showError, toast } from '../api';
import { Badge } from './ui';

/** 代理表单状态（创建/编辑共用）。host 留空 = 直连，不提交 proxy。 */
export interface ProxyForm {
  scheme: string; host: string; port: string; username: string; password: string;
}
export const emptyProxy = (): ProxyForm =>
  ({ scheme: 'socks5', host: '', port: '', username: '', password: '' });

/** 表单 -> API proxy 对象；host 为空返回 undefined（直连）。 */
export function proxyPayload(f: ProxyForm, extra?: Record<string, any>) {
  if (!f.host.trim()) return undefined;
  return {
    scheme: f.scheme, host: f.host.trim(),
    port: f.port.trim() ? Number(f.port) : undefined,
    username: f.username.trim() || undefined,
    password: f.password || undefined,
    ...extra,
  };
}

export const PROXY_NOTE: Record<string, string> = {
  telegram: 'Telegram（MTProto）仅支持 socks5 代理，http/https 代理会被服务端拒绝。',
  qq: '代理将以 ALL_PROXY/HTTP_PROXY/HTTPS_PROXY 等环境变量注入 NapCat 容器；NTQQ 是否实际经代理出网未经证实，请自行验证出口 IP。',
  discord: 'Discord 当前为骨架/mock：代理配置会保存，真实 HTTP 客户端接入后按此代理出网。',
  reddit: 'Reddit 当前为骨架/mock：代理配置会保存，真实 HTTP 客户端接入后按此代理出网。',
  manual: '手动提交无网络连接，不适用代理。',
};

/** 掩码展示：socks5://user@host:port（密码永不回显） */
export function ProxyBadge({ proxy }: { proxy?: any }) {
  if (!proxy) return <Badge tone="gray">直连</Badge>;
  return (
    <Badge tone="outline">
      代理 {proxy.scheme}://{proxy.username ? `${proxy.username}@` : ''}{proxy.host}:{proxy.port}
      {proxy.has_password ? '（有密码）' : ''}
    </Badge>
  );
}

async function runProxyTest(body: any, setResult: (s: string) => void, setBusy: (b: boolean) => void) {
  setBusy(true); setResult('');
  try {
    const r = await api.post('/api/proxy/test', body);
    setResult(`${r.ok ? '✓' : '✗'} ${r.message}（${r.latency_ms}ms）`);
    toast(r.ok ? '代理连通' : `代理测试失败：${r.message}`, r.ok ? 'ok' : 'err');
  } catch (e) { showError(e); } finally { setBusy(false); }
}

/** 创建表单里的可折叠代理字段 + 测试按钮。 */
export function ProxyFields({ value, onChange, kind }: {
  value: ProxyForm; onChange: (f: ProxyForm) => void; kind: string;
}) {
  const [result, setResult] = useState(''); const [testing, setTesting] = useState(false);
  const set = (k: keyof ProxyForm) => (e: React.ChangeEvent<HTMLInputElement | HTMLSelectElement>) =>
    onChange({ ...value, [k]: e.target.value });
  const payload = proxyPayload(value);
  return (
    <details className="mt">
      <summary style={{ cursor: 'pointer' }}>代理 IP（可选，留空直连）</summary>
      <div className="toolbar mt" style={{ marginBottom: 0 }}>
        <div className="field"><label>协议</label>
          <select name="si-proxyfields-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={kind === 'telegram' ? 'socks5' : value.scheme}
            disabled={kind === 'telegram'} onChange={set('scheme')}>
            <option value="socks5">socks5</option>
            <option value="http">http</option>
            <option value="https">https</option>
          </select></div>
        <div className="field wide"><label>代理 Host</label>
          <input name="si-proxyfields-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如 proxy.example.com 或 1.2.3.4" value={value.host} onChange={set('host')} /></div>
        <div className="field"><label>端口</label>
          <input name="si-proxyfields-3" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="1080" inputMode="numeric" value={value.port} onChange={set('port')} /></div>
        <div className="field"><label>用户名（可选）</label>
          <input name="si-proxyfields-4" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="无认证可留空" value={value.username} onChange={set('username')} /></div>
        <div className="field"><label>密码（可选）</label>
          <input name="si-proxyfields-5" autoComplete="new-password" data-lpignore="true" data-1p-ignore="true" type="password" placeholder="加密存储，不回显" value={value.password} onChange={set('password')} /></div>
        <button className="btn" disabled={!payload || testing}
          onClick={() => payload && runProxyTest({ proxy: payload, kind }, setResult, setTesting)}>
          {testing ? '测试中…' : '测试代理'}</button>
      </div>
      {PROXY_NOTE[kind] && <div className="small muted mt">{PROXY_NOTE[kind]}</div>}
      {result && <div className="small mt">{result}</div>}
    </details>
  );
}

/** 已有账号的代理查看/编辑/清除/测试/一键重连。 */
export function ProxyEditor({ sourceId, kind, proxy, onChanged }: {
  sourceId: string; kind: string; proxy?: any; onChanged?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [form, setForm] = useState<ProxyForm>(emptyProxy());
  const [keepPassword, setKeepPassword] = useState(true);
  const [busy, setBusy] = useState(''); const [result, setResult] = useState('');
  const [savedNote, setSavedNote] = useState('');

  const startEdit = () => {
    setForm({
      scheme: proxy?.scheme || 'socks5', host: proxy?.host || '',
      port: proxy?.port ? String(proxy.port) : '',
      username: proxy?.username || '', password: '',
    });
    setKeepPassword(!!proxy?.has_password);
    setSavedNote(''); setResult(''); setOpen(true);
  };

  const save = async () => {
    const payload = proxyPayload(form,
      keepPassword && proxy?.has_password && !form.password ? { keep_password: true } : undefined);
    if (!payload) return toast('请填写代理 Host，或使用「清除代理」改为直连', 'err');
    setBusy('save');
    try {
      const r = await api.put(`/api/sources/${sourceId}/proxy`, { proxy: payload });
      toast('代理已保存，需重连/重启后生效', 'ok');
      setSavedNote(r.message || '代理已保存，需重连/重启该账号后生效');
      onChanged?.();
    } catch (e) { showError(e); } finally { setBusy(''); }
  };
  const clear = async () => {
    if (!confirm('清除代理配置，改为直连？需重连/重启后生效。')) return;
    setBusy('clear');
    try {
      const r = await api.put(`/api/sources/${sourceId}/proxy`, { proxy: null });
      toast('代理已清除，需重连/重启后生效', 'ok');
      setSavedNote(r.message || '代理已清除，需重连/重启该账号后生效');
      setForm(emptyProxy()); onChanged?.();
    } catch (e) { showError(e); } finally { setBusy(''); }
  };
  const reconnect = async () => {
    setBusy('reconnect');
    try {
      const r = await api.post(`/api/sources/${sourceId}/reconnect`);
      toast(r.message || '已请求重连', 'ok'); setSavedNote('');
      onChanged?.();
    } catch (e) { showError(e); } finally { setBusy(''); }
  };

  if (kind === 'manual') {
    return <div className="small muted mt">代理：手动提交无网络连接，不适用代理。</div>;
  }
  return (
    <div className="mt">
      <div className="row">
        <span className="small muted">代理</span>
        <ProxyBadge proxy={proxy} />
        <button className="btn sm" onClick={() => open ? setOpen(false) : startEdit()}>
          {open ? '收起' : proxy ? '编辑代理' : '配置代理'}</button>
        {proxy && <button className="btn sm" disabled={busy === 'test'}
          onClick={() => runProxyTest({ source_id: sourceId },
            setResult, b => setBusy(b ? 'test' : ''))}>
          {busy === 'test' ? '测试中…' : '测试已保存代理'}</button>}
      </div>
      {result && <div className="small mt">{result}</div>}
      {open && <>
        <ProxyFields value={form} onChange={setForm} kind={kind} />
        {proxy?.has_password && (
          <label className="check-line mt">
            <input name="si-proxyfields-6" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="checkbox" checked={keepPassword}
              onChange={e => setKeepPassword(e.target.checked)} />
            <span>保留原密码（密码不回显；取消勾选且不填新密码 = 无密码）</span>
          </label>
        )}
        <div className="btn-row mt">
          <button className="btn primary sm" disabled={busy === 'save'} onClick={save}>
            {busy === 'save' ? '保存中…' : '保存代理'}</button>
          {proxy && <button className="btn sm" disabled={busy === 'clear'} onClick={clear}>
            清除代理（直连）</button>}
        </div>
      </>}
      {savedNote && (
        <div className="alert warn mt" style={{ marginBottom: 0 }}>
          {savedNote}
          <button className="btn sm" style={{ marginLeft: 10 }}
            disabled={busy === 'reconnect'} onClick={reconnect}>
            {busy === 'reconnect' ? '重连中…' : kind === 'qq' ? '立即重建容器生效' : '立即重连生效'}
          </button>
        </div>
      )}
      {PROXY_NOTE[kind] && <div className="small muted mt">{PROXY_NOTE[kind]}</div>}
    </div>
  );
}
