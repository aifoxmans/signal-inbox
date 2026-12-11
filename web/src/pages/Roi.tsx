import React, { useState } from 'react';
import { api, copyText } from '../api';
import { Empty, ErrorBox, Loading, PageHead, STATUS_LABEL, useLoad } from '../components/ui';

function Bars({ title, rows }: { title: string; rows: any[] }) {
  const norm = (rows || []).map(r => ({
    label: r.platform || r.category || r.name || r.key || '未知',
    value: r.leads ?? r.count ?? r.total ?? r.value ?? 0,
    won: r.won, deal: r.deal_amount_cny,
  }));
  const max = Math.max(1, ...norm.map(r => r.value));
  return (
    <div className="card"><h3>{title}</h3>
      {norm.length === 0 ? <div className="muted small">暂无数据</div> : norm.map((r, i) => (
        <div key={i} className="bar-row"><span>{r.label}</span>
          <span className="bar"><i style={{ width: `${(r.value / max) * 100}%` }} /></span>
          <span>{r.value}{r.won != null ? ` · 成${r.won}` : ''}{r.deal ? ` · ¥${r.deal}` : ''}</span></div>
      ))}
    </div>
  );
}

export default function Roi() {
  const [days, setDays] = useState(30);
  const roi = useLoad<any>(() => api.get(`/api/stats/roi?days=${days}`), [days]);
  const weekly = useLoad<any>(() => api.get('/api/stats/weekly-report'));
  const f = roi.data?.funnel || {};
  const funnelRows = ['leads', 'replied', 'connected', 'negotiating', 'won', 'lost', 'invalid']
    .map(k => ({ k, label: k === 'leads' ? '线索总数' : STATUS_LABEL[k], v: f[k] ?? 0 }));
  const maxF = Math.max(1, ...funnelRows.map(r => r.v));

  return (
    <div>
      <PageHead title="ROI 看板" desc="线索漏斗、成交与响应速度，证明这套监听值不值">
        <select name="si-roi-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" style={{ width: 130 }} value={days} onChange={e => setDays(Number(e.target.value))}>
          <option value={7}>近 7 天</option><option value={30}>近 30 天</option><option value={90}>近 90 天</option>
        </select>
        <button className="btn" onClick={() => { roi.reload(); weekly.reload(); }}>刷新</button>
      </PageHead>
      {roi.loading ? <div className="card"><Loading /></div>
        : roi.error ? <div className="card"><ErrorBox msg={roi.error} onRetry={roi.reload} /></div>
        : !roi.data ? <div className="card"><Empty /></div>
        : <>
            <div className="stat-grid">
              {funnelRows.map(r => (
                <div key={r.k} className="stat"><div className="num">{r.v}</div><div className="lbl">{r.label}</div>
                  <div className="bar" style={{ marginTop: 8 }}><i style={{ width: `${(r.v / maxF) * 100}%` }} /></div></div>
              ))}
              <div className="stat"><div className="num">¥{roi.data.deal_amount_cny ?? 0}</div><div className="lbl">成交金额</div></div>
              <div className="stat"><div className="num">{roi.data.median_first_response_minutes ?? '—'}<span className="small muted"> 分钟</span></div>
                <div className="lbl">中位首次响应</div></div>
              <div className="stat"><div className="num">{roi.data.feedback_marked_ratio != null ? `${Math.round(roi.data.feedback_marked_ratio * 100)}%` : '—'}</div>
                <div className="lbl">已标注反馈占比</div></div>
            </div>
            <div className="grid2 mb">
              <Bars title="按平台" rows={roi.data.by_platform} />
              <Bars title="按品类" rows={roi.data.by_category} />
            </div>
          </>}
      <div className="card"><div className="row" style={{ justifyContent: 'space-between' }}>
          <h3 style={{ margin: 0 }}>周报</h3>
          {weekly.data?.text && <button className="btn sm" onClick={() => copyText(weekly.data.text, '周报已复制')}>复制周报</button>}
        </div>
        {weekly.loading ? <Loading /> : weekly.error ? <ErrorBox msg={weekly.error} onRetry={weekly.reload} />
          : <pre className="report mt">{weekly.data?.text || '暂无周报内容'}</pre>}
      </div>
    </div>
  );
}
