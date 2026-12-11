import React, { useState } from 'react';
import { api, showError, toast } from '../api';
import { ConnBadge, Empty, ErrorBox, Loading, PageHead, useLoad } from '../components/ui';
import { emptyProxy, ProxyBadge, ProxyEditor, ProxyFields, proxyPayload, ProxyForm } from '../components/ProxyFields';
import { Whitelist } from '../components/Whitelist';

export default function Telegram() {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get('/api/telegram/sessions'));
  const [phone, setPhone] = useState(''); const [riskAck, setRiskAck] = useState(false); const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<any>(null);
  const [code, setCode] = useState(''); const [password, setPassword] = useState('');
  const [selId, setSelId] = useState<string | null>(null);
  const [proxy, setProxy] = useState<ProxyForm>(emptyProxy());

  const create = async () => {
    if (!phone.trim()) return toast('请填写手机号（含国家码，如 +86…）', 'err');
    if (!riskAck) return toast('必须勾选风险确认', 'err');
    setBusy(true);
    try {
      const p = proxyPayload(proxy);
      const r = await api.post('/api/telegram/sessions',
        { phone: phone.trim(), risk_ack: true, ...(p ? { proxy: p } : {}) });
      setPending(r); toast(r.driver === 'grammers' ? '验证码已发送到 Telegram' : '验证码已发送（mock 环境验证码为 12345）', 'ok'); reload();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };
  const verify = async () => {
    if (!pending) return;
    setBusy(true);
    try {
      const r = await api.post(`/api/telegram/sessions/${pending.id}/verify`, { code: pending.state === 'awaiting_password' ? '' : code.trim(), ...(password ? { password } : {}) });
      if (r.state === 'awaiting_password') {
        setPending({ ...pending, state: 'awaiting_password', password_hint: r.password_hint });
        toast('该账号开启了两步验证，请填写 2FA 密码', 'ok'); return;
      }
      toast('Telegram 会话已上线', 'ok'); setPending(null); setCode(''); setPassword(''); setSelId(pending.id); reload();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  return (
    <div>
      <PageHead title="Telegram 会话" desc="用户账号 MTProto 接入（非 Bot API）· 只读监听白名单群/频道">
        <button className="btn" onClick={reload}>刷新</button>
      </PageHead>
      <div className="alert warn">账号风险提示：Telegram 个人账号接入存在被限制风险。系统仅只读监听你勾选的白名单会话，不自动发送消息。验证码与 2FA 密码仅用于本次登录，不落库。</div>
      <div className="card mb"><h3>新增会话</h3>
        {!pending ? <>
          <div className="toolbar" style={{ marginBottom: 0 }}>
            <div className="field wide"><label>手机号（含国家码）</label>
              <input name="si-telegram-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="+8613800000000" value={phone} onChange={e => setPhone(e.target.value)} /></div>
            <button className="btn primary" disabled={busy} onClick={create}>{busy ? '发送中…' : '发送验证码'}</button>
          </div>
          <ProxyFields value={proxy} onChange={setProxy} kind="telegram" />
          <label className="check-line mt"><input name="si-telegram-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="checkbox" checked={riskAck} onChange={e => setRiskAck(e.target.checked)} />
            <span>我已知晓个人账号接入的风险并确认已获授权（risk_ack）</span></label>
        </> : <>
          <div className="alert info">{pending.state === 'awaiting_password'
            ? <>验证码已通过，请输入该账号的两步验证（2FA）密码完成登录{pending.password_hint ? <>（密码提示：<b>{pending.password_hint}</b>）</> : null}。只需填密码。</>
            : <>验证码已发送到 {phone}。{pending.driver === 'grammers' ? '请填 Telegram 收到的验证码；如账号开启两步验证，建议验证码与 2FA 密码一次填齐提交。' : <>Mock 环境请输入 <b>12345</b>。</>}</>}</div>
          <div className="toolbar" style={{ marginBottom: 0 }}>
            {pending.state !== 'awaiting_password' &&
              <div className="field"><label>验证码</label>
                <input name="si-telegram-3" placeholder="12345" autoComplete="one-time-code" value={code} onChange={e => setCode(e.target.value)} /></div>}
            <div className="field wide"><label>{pending.state === 'awaiting_password' ? '2FA 密码' : '2FA 密码（可选）'}</label>
              <input type="password" autoComplete="new-password" name="si-tg-2fa" data-lpignore="true" data-1p-ignore="true" placeholder="未开启两步验证可留空" value={password} onChange={e => setPassword(e.target.value)} /></div>
            <button className="btn primary" disabled={busy || (pending.state === 'awaiting_password' ? !password : !code.trim())} onClick={verify}>{busy ? '验证中…' : '验证并上线'}</button>
            <button className="btn" onClick={() => setPending(null)}>取消</button>
          </div>
        </>}
      </div>

      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : !data?.length ? <div className="card"><Empty text="暂无 Telegram 会话" /></div>
        : data.map(s => (
          <div key={s.id} className="card mb">
            <div className="row" style={{ justifyContent: 'space-between' }}>
              <div className="row"><b>{s.phone_masked || s.phone || s.name || 'Telegram 会话'}</b><ConnBadge s={s.state || s.status} />
                <ProxyBadge proxy={s.proxy} />
                <span className="muted small mono">{s.id}</span></div>
              <div className="btn-row">
                <button className="btn sm" onClick={() => setSelId(selId === s.id ? null : s.id)}>{selId === s.id ? '收起' : '白名单'}</button>
                <button className="btn sm" onClick={async () => {
                  try { const r = await api.post(`/api/telegram/sessions/${s.id}/reconnect`); toast(r.message || '已请求重连', 'ok'); } catch (e) { showError(e); }
                }}>重连</button>
                <button className="btn sm" onClick={async () => {
                  if (!confirm('销毁该 Telegram 会话？')) return;
                  try { await api.del(`/api/telegram/sessions/${s.id}`); toast('会话已销毁', 'ok'); reload(); } catch (e) { showError(e); }
                }}>销毁会话</button>
              </div>
            </div>
            <ProxyEditor sourceId={s.source_id} kind="telegram" proxy={s.proxy} onChanged={reload} />
            {selId === s.id && <TgChats id={s.id} />}
          </div>
        ))}
    </div>
  );
}

export function TgChats({ id }: { id: string }) {
  const { data, setData, loading, error, reload } = useLoad<any[]>(() => api.get(`/api/telegram/sessions/${id}/chats`), [id]);
  const [busy, setBusy] = useState(false);
  const note = '新加入的群/频道需重连会话后才会同步到这里（点上方「重连」，稍等片刻再点「刷新」）。';
  return (
    <div className="mt" style={{ borderTop: '1px solid #e2e8f0', paddingTop: 14 }}>
      <div className="row mb" style={{ justifyContent: 'space-between' }}>
        <h3 style={{ margin: 0 }}>群/频道白名单</h3>
        <button className="btn sm" disabled={loading} onClick={reload}>{loading ? '刷新中…' : '刷新'}</button>
      </div>
      {loading && !data?.length ? <Loading text="加载会话列表…" />
        : error ? <ErrorBox msg={error} onRetry={reload} />
        : !data?.length ? <>
            <div className="small muted mb">新群/频道默认关闭：打开开关并保存后才监听，未启用的消息直接丢弃。{note}</div>
            <Empty text="暂无群/频道" hint="会话上线后同步已加入的群/频道" />
          </>
        : <>
            <Whitelist items={data} onChange={setData} noun="群/频道" extraNote={note} />
            <button className="btn primary mt" disabled={busy} onClick={async () => {
              setBusy(true);
              try {
                await api.put(`/api/telegram/sessions/${id}/chats`, { chats: data.map(c => ({ external_id: c.external_id, name: c.name, enabled: !!c.enabled })) });
                toast(`白名单已保存（监听 ${data.filter(c => c.enabled).length} 个会话）`, 'ok');
              } catch (e) { showError(e); } finally { setBusy(false); }
            }}>{busy ? '保存中…' : `保存白名单（已选 ${data.filter(c => c.enabled).length}/共 ${data.length}）`}</button>
          </>}
    </div>
  );
}
