import React, { useEffect, useState } from 'react';
import { api, fmtTime, showError, toast } from '../api';
import { Badge, Empty, ErrorBox, Loading, Modal, PageHead, RelTime, Switch, useLoad } from '../components/ui';
import { Icon } from '../components/icons';

export default function Settings() {
  return (
    <div>
      <PageHead title="设置" desc="LLM 评分、企业微信告警、开放 Webhook、数据与审计" />
      <LlmSettings />
      <AlertSettings />
      <Webhooks />
      <Suppressions />
      <DataSection />
      <AuditLogs />
    </div>
  );
}

function LlmSettings() {
  const { data, loading, error, reload } = useLoad<any>(() => api.get('/api/llm-settings'));
  const [baseUrl, setBaseUrl] = useState(''); const [model, setModel] = useState('');
  const [apiKey, setApiKey] = useState(''); const [enabled, setEnabled] = useState(true);
  const [busy, setBusy] = useState(''); const [testResult, setTestResult] = useState('');
  useEffect(() => {
    if (data) { setBaseUrl(data.base_url || ''); setModel(data.model || ''); setEnabled(data.enabled !== false); }
  }, [data]);
  const payload = () => ({ base_url: baseUrl.trim(), model: model.trim(), enabled,
    ...(apiKey ? { api_key: apiKey } : {}) });
  return (
    <div className="card mb"><h3><Icon name="spark" size={17}/> LLM 评分配置（OpenAI 兼容）</h3>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} /> : <>
        {!data?.configured && <div className="alert warn">当前未配置 LLM，线索使用规则评分（降级）。配置后评分与回复草稿走 LLM，调用失败自动降级规则并标注。</div>}
        {data?.configured && <div className="alert info">LLM 已配置{data.enabled === false ? '（已停用，当前规则评分）' : ''}，API Key：{data.api_key_masked || '已配置'}（加密存储，不回显）。</div>}
        <div className="grid2">
          <div><label>Base URL</label><input name="si-settings-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="https://api.openai.com/v1" value={baseUrl} onChange={e => setBaseUrl(e.target.value)} /></div>
          <div><label>Model</label><input name="si-settings-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如 gpt-4o-mini / deepseek-chat" value={model} onChange={e => setModel(e.target.value)} /></div>
          <div><label>API Key{data?.configured ? '（留空保留原 Key）' : ''}</label>
            <input name="si-settings-3" autoComplete="new-password" data-lpignore="true" data-1p-ignore="true" type="password" placeholder="sk-…" value={apiKey} onChange={e => setApiKey(e.target.value)} /></div>
          <div className="row" style={{ alignItems: 'flex-end', paddingBottom: 8 }}>
            <Switch checked={enabled} onChange={setEnabled} /><span>启用 LLM 评分</span></div>
        </div>
        {testResult && <div className="small mt">{testResult}</div>}
        <div className="btn-row mt">
          <button className="btn primary" disabled={!!busy} onClick={async () => {
            setBusy('save');
            try { const r = await api.put('/api/llm-settings', payload()); setApiKey(''); if (r) { setBaseUrl(r.base_url || ''); setModel(r.model || ''); setEnabled(r.enabled !== false); } toast('LLM 配置已保存', 'ok'); reload(); }
            catch (e) { showError(e); } finally { setBusy(''); }
          }}>{busy === 'save' ? '保存中…' : '保存'}</button>
          <button className="btn" disabled={!!busy} onClick={async () => {
            setBusy('test'); setTestResult('');
            try {
              const r = await api.post('/api/llm-settings/test', payload());
              setTestResult(r.ok ? `连接成功 · ${r.model || model} · ${r.latency_ms}ms` : `连接失败：${r.error || '未知错误'}`);
              toast(r.ok ? 'LLM 连接成功' : 'LLM 连接失败', r.ok ? 'ok' : 'err');
            } catch (e) { showError(e); } finally { setBusy(''); }
          }}>{busy === 'test' ? '测试中…' : '测试连接'}</button>
          {data?.configured && <button className="btn" disabled={!!busy} onClick={async () => {
            if (!confirm('清除已保存的 API Key？之后将使用规则评分。')) return;
            try { await api.put('/api/llm-settings', { ...payload(), clear_api_key: true }); toast('API Key 已清除', 'ok'); reload(); }
            catch (e) { showError(e); }
          }}>清除 Key</button>}
        </div>
      </>}
    </div>
  );
}

function AlertSettings() {
  const { data, loading, error, reload } = useLoad<any>(() => api.get('/api/alert-settings'));
  const [url, setUrl] = useState(''); const [email, setEmail] = useState('');
  const [webPush, setWebPush] = useState(false); const [busy, setBusy] = useState('');
  const [threshold, setThreshold] = useState(70); const [cooldown, setCooldown] = useState(30); const [onHealth, setOnHealth] = useState(true);
  useEffect(() => {
    if (data) { setUrl(data.wecom_webhook_url || ''); setEmail(data.email || ''); setWebPush(!!data.web_push_enabled); setThreshold(data.high_score_threshold ?? 70); setCooldown(data.cooldown_minutes ?? 30); setOnHealth(data.alert_on_health !== false); }
  }, [data]);
  return (
    <div className="card mb"><h3><Icon name="bell" size={17}/> 企业微信告警</h3>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} /> : <>
        <div className="grid2">
          <div><label>企业微信机器人 Webhook（仅 https://qyapi.weixin.qq.com）</label>
            <input name="si-settings-4" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=…" value={url} onChange={e => setUrl(e.target.value)} /></div>
          <div><label>提醒邮箱</label><input name="si-settings-5" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="you@example.com" value={email} onChange={e => setEmail(e.target.value)} /></div>
        </div>
        <div className="grid2 mt">
          <div><label>高分线索告警阈值（≥ 分推送）</label>
            <input name="si-settings-6" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="number" min={0} max={100} value={threshold} onChange={e => setThreshold(Number(e.target.value))} /></div>
          <div><label>同类告警冷却（分钟，防刷屏合并）</label>
            <input name="si-settings-7" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="number" min={0} max={1440} value={cooldown} onChange={e => setCooldown(Number(e.target.value))} /></div>
        </div>
        <div className="row mt"><Switch checked={onHealth} onChange={setOnHealth} /><span>渠道掉线 / 需重新验证时推送</span></div>
        <div className="row mt"><Switch checked={webPush} onChange={setWebPush} /><span>浏览器 Web Push</span></div>
        <div className="btn-row mt">
          <button className="btn primary" disabled={!!busy} onClick={async () => {
            setBusy('save');
            try { const r = await api.put('/api/alert-settings', { wecom_webhook_url: url.trim() || undefined, email: email.trim() || undefined, web_push_enabled: webPush, high_score_threshold: threshold, cooldown_minutes: cooldown, alert_on_health: onHealth });
              if (r) { setUrl(r.wecom_webhook_url || ''); setEmail(r.email || ''); setWebPush(!!r.web_push_enabled); setThreshold(r.high_score_threshold ?? 70); setCooldown(r.cooldown_minutes ?? 30); setOnHealth(r.alert_on_health !== false); }
              toast('提醒设置已保存', 'ok'); reload(); } catch (e) { showError(e); } finally { setBusy(''); }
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
          <input name="si-settings-8" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="https://your-system.example.com/hooks/signal" value={url} onChange={e => setUrl(e.target.value)} /></div>
        <div className="field"><label>签名 Secret（可选，不回显）</label>
          <input name="si-settings-9" type="password" autoComplete="new-password" data-lpignore="true" data-1p-ignore="true" placeholder="用于 HMAC 签名" value={secret} onChange={e => setSecret(e.target.value)} /></div>
        <button className="btn primary" disabled={!url.trim() || events.length === 0} onClick={async () => {
          try { await api.post('/api/webhooks', { url: url.trim(), ...(secret ? { secret } : {}), events });
            toast('Webhook 已创建', 'ok'); setUrl(''); setSecret(''); hooks.reload(); } catch (e) { showError(e); }
        }}>创建</button>
      </div>
      <div className="row mb">
        {['lead.created', 'lead.status_changed'].map(ev => (
          <label key={ev} className="check-line"><input name="si-settings-10" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="checkbox" checked={events.includes(ev)} onChange={() => toggleEvent(ev)} />
            <span className="mono small">{ev}</span></label>
        ))}
      </div>
      {hooks.loading ? <Loading /> : hooks.error ? <ErrorBox msg={hooks.error} onRetry={hooks.reload} />
        : !hooks.data?.length ? <Empty text="暂无 Webhook" />
        : hooks.data.map((w: any) => (
          <div key={w.id} className="row" style={{ padding: '8px 0', borderBottom: '1px solid #eef2f7', justifyContent: 'space-between' }}>
            <div><span className="mono small">{w.url}</span>
              <div className="small muted">{(w.events || []).join('、')} · {w.enabled === false ? '已停用' : '启用中'} · Secret {w.has_secret ? '已设置（不回显）' : '未设置'}</div></div>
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
            <span className="muted"><RelTime v={d.created_at} /></span>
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
    if (!confirm('确定删除本租户全部业务数据（线索、客服站点、会话、附件和关键词等）？账号保留，此操作不可恢复！')) return;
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
      <div className="small muted mt">导出包含线索、渠道、关键词与反馈。管理员还可导出客服站点、知识库及聊天记录。删除保留账号与审计记录。</div>
    </div>
  );
}

function AuditLogs() {
  const [action, setAction] = useState(''); const [from, setFrom] = useState(''); const [to, setTo] = useState('');
  const [applied, setApplied] = useState({ action: '', from: '', to: '' });
  const [detail, setDetail] = useState<any>(null);
  const qs = new URLSearchParams({ limit: '200',
    ...(applied.action ? { action: applied.action } : {}),
    ...(applied.from ? { from: applied.from } : {}),
    ...(applied.to ? { to: applied.to } : {}) }).toString();
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get(`/api/audit-logs?${qs}`),
    [applied.action, applied.from, applied.to]);
  return (
    <div className="card"><div className="row" style={{ justifyContent: 'space-between' }}>
        <h3 style={{ margin: 0 }}><Icon name="list" size={17}/> 审计日志</h3>
        <button className="btn sm" onClick={reload}><Icon name="refresh" size={14}/> 刷新</button></div>
      <div className="toolbar mt">
        <div className="field wide"><label>动作类型（包含）</label>
          <input name="si-settings-11" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如 qq. / lead. / telegram." value={action} onChange={e => setAction(e.target.value)} /></div>
        <div className="field"><label>起始日期</label><input name="si-settings-12" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="date" value={from} onChange={e => setFrom(e.target.value)} /></div>
        <div className="field"><label>结束日期</label><input name="si-settings-13" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="date" value={to} onChange={e => setTo(e.target.value)} /></div>
        <button className="btn primary" onClick={() => setApplied({ action: action.trim(), from, to })}>筛选</button>
        <button className="btn" onClick={() => { setAction(''); setFrom(''); setTo(''); setApplied({ action: '', from: '', to: '' }); }}>重置</button>
      </div>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} />
        : !data?.length ? <Empty text="暂无审计日志" />
        : <div>{data.map((l: any) => (
            <div key={l.id} className="audit-row" onClick={() => setDetail(l)} title="点击查看详情">
              <span className="a-time"><RelTime v={l.created_at} /></span>
              <span className="a-action">{l.action}</span>
              <span className="a-detail">{JSON.stringify(l.detail ?? {})}</span>
            </div>))}</div>}
      {detail && <Modal title="审计详情" onClose={() => setDetail(null)} wide>
        <dl className="kv mb">
          <dt>时间</dt><dd>{fmtTime(detail.created_at)}</dd>
          <dt>动作</dt><dd className="mono">{detail.action}</dd>
          <dt>操作者</dt><dd className="mono">{detail.actor_id || '系统'}</dd>
          <dt>记录 ID</dt><dd className="mono">{detail.id}</dd>
        </dl>
        <pre className="json">{JSON.stringify(detail.detail ?? {}, null, 2)}</pre>
      </Modal>}
    </div>
  );
}
