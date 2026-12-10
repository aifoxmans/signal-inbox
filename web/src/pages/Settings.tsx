import React, { useEffect, useState } from 'react';
import { api, fmtTime, showError, toast } from '../api';
import { Badge, Empty, ErrorBox, Loading, PageHead, Switch, useLoad } from '../components/ui';

export default function Settings() {
  return (
    <div>
      <PageHead title="设置" desc="提醒、开放 Webhook、数据导出与审计" />
      <AlertSettings />
      <Webhooks />
      <Suppressions />
      <DataSection />
      <AuditLogs />
    </div>
  );
}

function AlertSettings() {
  const { data, loading, error, reload } = useLoad<any>(() => api.get('/api/alert-settings'));
  const [url, setUrl] = useState(''); const [email, setEmail] = useState('');
  const [webPush, setWebPush] = useState(false); const [busy, setBusy] = useState('');
  useEffect(() => {
    if (data) { setUrl(data.wecom_webhook_url || ''); setEmail(data.email || ''); setWebPush(!!data.web_push_enabled); }
  }, [data]);
  return (
    <div className="card mb"><h3>提醒设置（企业微信 / 邮件）</h3>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} /> : <>
        <div className="grid2">
          <div><label>企业微信机器人 Webhook（仅 https://qyapi.weixin.qq.com）</label>
            <input placeholder="https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=…" value={url} onChange={e => setUrl(e.target.value)} /></div>
          <div><label>提醒邮箱</label><input placeholder="you@example.com" value={email} onChange={e => setEmail(e.target.value)} /></div>
        </div>
        <div className="row mt"><Switch checked={webPush} onChange={setWebPush} /><span>浏览器 Web Push</span></div>
        <div className="btn-row mt">
          <button className="btn primary" disabled={!!busy} onClick={async () => {
            setBusy('save');
            try { await api.put('/api/alert-settings', { wecom_webhook_url: url || undefined, email: email || undefined, web_push_enabled: webPush });
              toast('提醒设置已保存', 'ok'); } catch (e) { showError(e); } finally { setBusy(''); }
          }}>{busy === 'save' ? '保存中…' : '保存'}</button>
          <button className="btn" disabled={!!busy} onClick={async () => {
            setBusy('test');
            try { const r = await api.post('/api/alerts/test');
              toast(`测试提醒已发送：${(r.delivered || []).join('、') || '无投递渠道'}`, 'ok'); }
            catch (e) { showError(e); } finally { setBusy(''); }
          }}>{busy === 'test' ? '发送中…' : '发送测试提醒'}</button>
        </div>
      </>}
    </div>
  );
}

function Webhooks() {
  const hooks = useLoad<any[]>(() => api.get('/api/webhooks'));
  const deliveries = useLoad<any[]>(() => api.get('/api/webhooks/deliveries'));
  const [url, setUrl] = useState(''); const [secret, setSecret] = useState('');
  const [events, setEvents] = useState<string[]>(['lead.created']);
  const toggleEvent = (ev: string) => setEvents(es => es.includes(ev) ? es.filter(x => x !== ev) : [...es, ev]);
  return (
    <div className="card mb"><h3>开放 Webhook</h3>
      <div className="small muted mb">线索事件推送到你的系统，签名头 X-Signal-Signature: sha256=&lt;hmac&gt;，含幂等键 X-Signal-Delivery。</div>
      <div className="toolbar">
        <div className="field wide"><label>回调 URL（https）</label>
          <input placeholder="https://your-system.example.com/hooks/signal" value={url} onChange={e => setUrl(e.target.value)} /></div>
        <div className="field"><label>签名 Secret（可选）</label>
          <input placeholder="用于 HMAC 签名" value={secret} onChange={e => setSecret(e.target.value)} /></div>
        <button className="btn primary" disabled={!url.trim() || events.length === 0} onClick={async () => {
          try { await api.post('/api/webhooks', { url: url.trim(), ...(secret ? { secret } : {}), events });
            toast('Webhook 已创建', 'ok'); setUrl(''); setSecret(''); hooks.reload(); } catch (e) { showError(e); }
        }}>创建</button>
      </div>
      <div className="row mb">
        {['lead.created', 'lead.status_changed'].map(ev => (
          <label key={ev} className="check-line"><input type="checkbox" checked={events.includes(ev)} onChange={() => toggleEvent(ev)} />
            <span className="mono small">{ev}</span></label>
        ))}
      </div>
      {hooks.loading ? <Loading /> : hooks.error ? <ErrorBox msg={hooks.error} onRetry={hooks.reload} />
        : !hooks.data?.length ? <Empty text="暂无 Webhook" />
        : hooks.data.map((w: any) => (
          <div key={w.id} className="row" style={{ padding: '8px 0', borderBottom: '1px solid #eef2f7', justifyContent: 'space-between' }}>
            <div><span className="mono small">{w.url}</span>
              <div className="small muted">{(w.events || []).join('、')}</div></div>
            <button className="btn sm" onClick={async () => {
              if (!confirm('删除该 Webhook？')) return;
              try { await api.del(`/api/webhooks/${w.id}`); toast('已删除', 'ok'); hooks.reload(); } catch (e) { showError(e); }
            }}>删除</button>
          </div>
        ))}
      <h4 className="mt">最近投递</h4>
      {deliveries.loading ? <Loading /> : deliveries.error ? <div className="muted small">投递记录加载失败：{deliveries.error}</div>
        : !deliveries.data?.length ? <div className="muted small">暂无投递记录</div>
        : deliveries.data.slice(0, 10).map((d: any) => (
          <div key={d.id} className="row small" style={{ padding: '6px 0', borderBottom: '1px solid #eef2f7' }}>
            <Badge tone={d.status === 'delivered' || d.status === 'success' ? 'green' : 'orange'}>{d.status}</Badge>
            <span className="mono">{d.event}</span><span className="muted">尝试 {d.attempts ?? 0} 次</span>
            <span className="muted">{fmtTime(d.created_at)}</span>
            {d.last_error && <span style={{ color: '#b91c1c' }}>{d.last_error}</span>}
          </div>
        ))}
    </div>
  );
}

function Suppressions() {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get('/api/suppressions'));
  return (
    <div className="card mb"><h3>抑制名单</h3>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} />
        : !data?.length ? <Empty text="暂无抑制记录" hint="在收件箱详情里点「抑制作者」后会出现在这里" />
        : data.map((s: any) => (
          <div key={s.id} className="row" style={{ padding: '8px 0', borderBottom: '1px solid #eef2f7', justifyContent: 'space-between' }}>
            <span><Badge tone="outline">{s.platform}</Badge> <Badge tone="gray">{s.kind === 'author' ? '作者' : '社区'}</Badge>{' '}
              <span className="mono small">{s.external_id}</span>{s.note && <span className="muted small"> · {s.note}</span>}</span>
            <button className="btn sm" onClick={async () => {
              try { await api.del(`/api/suppressions/${s.id}`); toast('已解除抑制', 'ok'); reload(); } catch (e) { showError(e); }
            }}>解除</button>
          </div>
        ))}
    </div>
  );
}

function DataSection() {
  const [busy, setBusy] = useState('');
  const exportData = async () => {
    setBusy('export');
    try {
      const data = await api.get('/api/export');
      const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' });
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = `signal-inbox-export-${new Date().toISOString().slice(0, 10)}.json`;
      a.click(); URL.revokeObjectURL(a.href);
      toast('导出文件已下载', 'ok');
    } catch (e) { showError(e); } finally { setBusy(''); }
  };
  const wipe = async () => {
    if (!confirm('确定删除本租户全部业务数据（线索/数据源/关键词等）？账号保留，此操作不可恢复！')) return;
    if (!confirm('再次确认：真的要删除全部业务数据吗？')) return;
    setBusy('wipe');
    try { await api.del('/api/tenant/data'); toast('租户业务数据已删除', 'ok'); }
    catch (e) { showError(e); } finally { setBusy(''); }
  };
  return (
    <div className="card mb"><h3>数据管理</h3>
      <div className="btn-row">
        <button className="btn" disabled={!!busy} onClick={exportData}>{busy === 'export' ? '导出中…' : '导出租户数据（JSON）'}</button>
        <button className="btn danger" disabled={!!busy} onClick={wipe}>{busy === 'wipe' ? '删除中…' : '删除租户业务数据'}</button>
      </div>
      <div className="small muted mt">导出包含线索、数据源、关键词与反馈标注；删除保留账号与审计记录。</div>
    </div>
  );
}

function AuditLogs() {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get('/api/audit-logs?limit=50'));
  return (
    <div className="card"><div className="row" style={{ justifyContent: 'space-between' }}>
        <h3 style={{ margin: 0 }}>审计日志</h3><button className="btn sm" onClick={reload}>↻ 刷新</button></div>
      <div className="mt">
        {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} />
          : !data?.length ? <Empty text="暂无审计日志" />
          : <div className="table-wrap" style={{ border: 'none' }}><table>
              <thead><tr><th>时间</th><th>动作</th><th>操作者</th><th>详情</th></tr></thead>
              <tbody>{data.map((l: any) => (
                <tr key={l.id}><td className="small" style={{ whiteSpace: 'nowrap' }}>{fmtTime(l.created_at)}</td>
                  <td className="mono small">{l.action || l.event || l.event_type || '—'}</td>
                  <td className="small">{l.actor_id || l.user_id || '—'}</td>
                  <td className="small muted">{typeof (l.detail ?? l.details ?? l.meta) === 'object'
                    ? JSON.stringify(l.detail ?? l.details ?? l.meta) : (l.detail ?? l.details ?? l.note ?? '')}</td></tr>
              ))}</tbody></table></div>}
      </div>
    </div>
  );
}
