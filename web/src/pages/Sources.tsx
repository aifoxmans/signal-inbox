import React, { useState } from 'react';
import { api, fmtTime, showError, toast } from '../api';
import { Badge, ConnBadge, Empty, ErrorBox, Loading, PageHead, PlatformBadge, Switch, useLoad } from '../components/ui';
import { emptyProxy, PROXY_NOTE, ProxyBadge, ProxyEditor, ProxyFields, proxyPayload, ProxyForm } from '../components/ProxyFields';

const KIND_TIER: Record<string, number> = { discord: 1, reddit: 1, manual: 1, qq: 2, telegram: 2 };
const RISK_TEXT = 'Tier 2 数据源通过个人账号会话接入（QQ / Telegram），存在违反平台服务条款、账号被限制或封禁的风险。系统仅只读监听你显式启用的白名单群，不自动发送消息、不抓取成员名单。请确认你已获得群内监听的授权，并知晓账号风险由你自行承担。';

export default function Sources() {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get('/api/sources'));
  const [kind, setKind] = useState('qq'); const [name, setName] = useState('');
  const [riskAck, setRiskAck] = useState(false); const [busy, setBusy] = useState(false);
  const [openId, setOpenId] = useState<string | null>(null);
  const [proxy, setProxy] = useState<ProxyForm>(emptyProxy());
  const tier = KIND_TIER[kind];

  const create = async () => {
    if (!name.trim()) return toast('请填写数据源名称', 'err');
    if (tier === 2 && !riskAck) return toast('Tier 2 数据源必须勾选风险确认', 'err');
    setBusy(true);
    try {
      const p = kind === 'manual' ? undefined : proxyPayload(proxy);
      await api.post('/api/sources', { kind, name: name.trim(), risk_ack: riskAck, ...(p ? { proxy: p } : {}) });
      toast('数据源已创建', 'ok'); setName(''); setRiskAck(false); setProxy(emptyProxy()); reload();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  return (
    <div>
      <PageHead title="数据源" desc="Tier 1 为官方/授权渠道，Tier 2 为个人账号会话接入（需风险确认）">
        <button className="btn" onClick={reload}>↻ 刷新</button>
      </PageHead>
      <div className="card mb"><h3>新增数据源</h3>
        <div className="toolbar" style={{ marginBottom: 0 }}>
          <div className="field"><label>类型</label>
            <select value={kind} onChange={e => { setKind(e.target.value); setRiskAck(false); }}>
              <option value="qq">QQ（Tier 2）</option><option value="telegram">Telegram（Tier 2）</option>
              <option value="discord">Discord Bot（Tier 1）</option><option value="reddit">Reddit（Tier 1）</option>
              <option value="manual">手动提交（Tier 1）</option>
            </select></div>
          <div className="field wide"><label>名称</label>
            <input placeholder="如：QQ 主号 / 行业群监听" value={name} onChange={e => setName(e.target.value)} /></div>
          <button className="btn primary" disabled={busy} onClick={create}>{busy ? '创建中…' : '创建'}</button>
        </div>
        {kind === 'manual'
          ? <div className="small muted mt">{PROXY_NOTE.manual}</div>
          : <ProxyFields value={proxy} onChange={setProxy} kind={kind} />}
        {tier === 2 && <div className="alert warn mt" style={{ marginBottom: 0 }}>
          <div style={{ marginBottom: 8 }}>{RISK_TEXT}</div>
          <label className="check-line"><input type="checkbox" checked={riskAck} onChange={e => setRiskAck(e.target.checked)} />
            <span>我已知晓并接受上述风险，确认已获授权（risk_ack）</span></label>
        </div>}
        <div className="small muted mt">QQ / Telegram 创建后，请到对应页面完成扫码/验证码登录并勾选群白名单。</div>
      </div>

      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : !data?.length ? <div className="card"><Empty text="暂无数据源" hint="在上方新增，或到 QQ 实例 / Telegram 页直接创建会话" /></div>
        : <div className="table-wrap"><table>
            <thead><tr><th>名称</th><th>平台</th><th>Tier</th><th>状态</th><th>代理</th><th>授权</th><th>最近心跳</th><th>操作</th></tr></thead>
            <tbody>{data.map(s => (
              <React.Fragment key={s.id}>
                <tr>
                  <td><b>{s.name}</b><div className="small muted mono">{s.id}</div></td>
                  <td><PlatformBadge p={s.kind} /></td>
                  <td><Badge tone={s.tier === 2 ? 'orange' : 'green'}>Tier {s.tier}</Badge></td>
                  <td><ConnBadge s={s.status} /></td>
                  <td><ProxyBadge proxy={s.proxy} /></td>
                  <td className="small">{s.authorized_by || '—'}<div className="muted">{fmtTime(s.authorized_at)}</div></td>
                  <td className="small">{fmtTime(s.last_heartbeat_at)}</td>
                  <td><div className="btn-row">
                    <button className="btn sm" onClick={() => setOpenId(openId === s.id ? null : s.id)}>{openId === s.id ? '收起群' : '群白名单'}</button>
                    <button className="btn sm" onClick={async () => {
                      if (!confirm(`删除数据源「${s.name}」？`)) return;
                      try { await api.del(`/api/sources/${s.id}`); toast('已删除', 'ok'); reload(); } catch (e) { showError(e); }
                    }}>删除</button>
                  </div></td>
                </tr>
                {openId === s.id && <tr><td colSpan={8} style={{ background: '#f8fafc' }}>
                  <ProxyEditor sourceId={s.id} kind={s.kind} proxy={s.proxy} onChanged={reload} />
                  <Communities sourceId={s.id} /></td></tr>}
              </React.Fragment>
            ))}</tbody>
          </table></div>}
    </div>
  );
}

function Communities({ sourceId }: { sourceId: string }) {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get(`/api/sources/${sourceId}/communities`), [sourceId]);
  const [extId, setExtId] = useState(''); const [name, setName] = useState('');
  const toggle = async (c: any, v: boolean) => {
    try { await api.put(`/api/communities/${c.id}`, { enabled: v }); toast(v ? `已启用监听「${c.name}」` : `已停用「${c.name}」`, 'ok'); reload(); }
    catch (e) { showError(e); }
  };
  return (
    <div>
      <div className="small muted mb">只有开启开关的群才会被监听（白名单，默认关闭）。</div>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} />
        : !data?.length ? <Empty text="暂无群/社区" hint="登录 QQ/Telegram 后在对应页面同步群列表，或在下方手动登记" />
        : data.map(c => (
          <div key={c.id} className="row" style={{ padding: '8px 0', borderBottom: '1px solid #e2e8f0' }}>
            <Switch checked={!!c.enabled} onChange={v => toggle(c, v)} />
            <div className="grow"><b>{c.name}</b> <span className="muted small mono">{c.external_id}</span></div>
            <Badge tone={c.enabled ? 'green' : 'gray'}>{c.enabled ? '监听中' : '未启用'}</Badge>
          </div>
        ))}
      <div className="toolbar mt" style={{ marginBottom: 0 }}>
        <div className="field"><label>群/社区外部 ID</label><input placeholder="如 QQ 群号" value={extId} onChange={e => setExtId(e.target.value)} /></div>
        <div className="field wide"><label>名称</label><input placeholder="群名称" value={name} onChange={e => setName(e.target.value)} /></div>
        <button className="btn" disabled={!extId.trim()} onClick={async () => {
          try { await api.post(`/api/sources/${sourceId}/communities`, { external_id: extId.trim(), name: name.trim() || extId.trim() });
            toast('已登记（默认未启用，请打开开关）', 'ok'); setExtId(''); setName(''); reload(); } catch (e) { showError(e); }
        }}>登记群</button>
      </div>
    </div>
  );
}
