import React, { useState } from 'react';
import { api, fmtDate, fmtTime, showError, toast } from '../api';
import { Badge, Empty, ErrorBox, Loading, PageHead, useLoad } from '../components/ui';

export default function Billing() {
  const plans = useLoad<any[]>(() => api.get('/api/billing/plans'));
  const ent = useLoad<any>(() => api.get('/api/entitlements'));
  const orders = useLoad<any[]>(() => api.get('/api/billing/orders'));
  const [busyPlan, setBusyPlan] = useState(''); const [pendingOrder, setPendingOrder] = useState<any>(null);

  const checkout = async (plan: string) => {
    setBusyPlan(plan);
    try {
      const r = await api.post('/api/billing/checkout', { plan });
      if (r.pay_url) { window.open(r.pay_url, '_blank'); toast('已打开支付页面', 'ok'); }
      else { setPendingOrder(r); toast('订单已创建（stub 支付，点下方模拟支付完成升级）', 'info'); }
      orders.reload();
    } catch (e) { showError(e); } finally { setBusyPlan(''); }
  };
  const confirmStub = async () => {
    if (!pendingOrder) return;
    setBusyPlan('confirm');
    try {
      const r = await api.post(`/api/billing/orders/${pendingOrder.order_id}/confirm-stub`);
      toast(`模拟支付成功，已升级到 ${r.plan}`, 'ok'); setPendingOrder(null);
      ent.reload(); orders.reload();
    } catch (e) { showError(e); } finally { setBusyPlan(''); }
  };

  const e = ent.data;
  return (
    <div>
      <PageHead title="套餐计费" desc="权益按套餐限制 QQ/TG 账号数、白名单群数与 LLM 每日额度">
        <button className="btn" onClick={() => { plans.reload(); ent.reload(); orders.reload(); }}>↻ 刷新</button>
      </PageHead>

      <div className="card mb"><h3>当前权益</h3>
        {ent.loading ? <Loading /> : ent.error ? <ErrorBox msg={ent.error} onRetry={ent.reload} /> : e && (
          <div className="stat-grid" style={{ marginBottom: 0 }}>
            <div className="stat"><div className="num" style={{ fontSize: 20 }}>{e.plan}</div><div className="lbl">当前套餐 · {e.status || ''}</div></div>
            <div className="stat"><div className="num">{e.max_qq_accounts ?? '—'}</div><div className="lbl">QQ 账号上限</div></div>
            <div className="stat"><div className="num">{e.max_tg_accounts ?? '—'}</div><div className="lbl">Telegram 上限</div></div>
            <div className="stat"><div className="num">{e.max_communities ?? '—'}</div><div className="lbl">白名单群上限</div></div>
            <div className="stat"><div className="num">{e.max_seats ?? '—'}</div><div className="lbl">席位</div></div>
            <div className="stat"><div className="num">{e.llm_used_today ?? 0}<span className="small muted"> / {e.llm_daily_limit ?? '—'}</span></div><div className="lbl">今日 LLM 用量</div></div>
            <div className="stat"><div className="num">{e.retention_days ?? '—'}<span className="small muted"> 天</span></div><div className="lbl">数据保留</div></div>
            <div className="stat"><div className="num" style={{ fontSize: 18 }}>{fmtDate(e.current_period_end)}</div><div className="lbl">当前周期结束</div></div>
          </div>)}
      </div>

      {pendingOrder && <div className="alert warn">
        待支付订单 <span className="mono">{pendingOrder.order_id}</span>：{pendingOrder.plan} · ¥{pendingOrder.amount_cny}
        （stub 模式，无真实支付链接）
        <button className="btn primary sm" style={{ marginLeft: 12 }} disabled={busyPlan === 'confirm'} onClick={confirmStub}>
          {busyPlan === 'confirm' ? '处理中…' : '模拟支付并升级（confirm-stub）'}</button>
        <button className="btn sm" style={{ marginLeft: 8 }} onClick={() => setPendingOrder(null)}>取消</button>
      </div>}

      {plans.loading ? <div className="card"><Loading /></div>
        : plans.error ? <div className="card"><ErrorBox msg={plans.error} onRetry={plans.reload} /></div>
        : !plans.data?.length ? <div className="card"><Empty text="暂无套餐" /></div>
        : <div className="plan-grid mb">{plans.data.map(p => (
            <div key={p.code} className={`plan ${e?.plan === p.code ? 'current' : ''}`}>
              <div className="row" style={{ justifyContent: 'space-between' }}><b>{p.name}</b>
                {e?.plan === p.code && <Badge tone="blue">当前套餐</Badge>}</div>
              <div className="price">¥{p.price_cny_month}<span className="small muted"> /月</span></div>
              <div className="muted small mono">{p.code}</div>
              <ul>{(p.features || []).map((f: string, i: number) => <li key={i}>{f}</li>)}</ul>
              <button className="btn primary" style={{ width: '100%' }} disabled={busyPlan === p.code || e?.plan === p.code}
                onClick={() => checkout(p.code)}>
                {e?.plan === p.code ? '使用中' : busyPlan === p.code ? '创建订单中…' : '升级 / 购买'}</button>
            </div>
          ))}</div>}

      <div className="card"><h3>订单列表</h3>
        {orders.loading ? <Loading /> : orders.error ? <ErrorBox msg={orders.error} onRetry={orders.reload} />
          : !orders.data?.length ? <Empty text="暂无订单" />
          : <div className="table-wrap" style={{ border: 'none' }}><table>
              <thead><tr><th>订单</th><th>套餐</th><th>金额</th><th>状态</th><th>时间</th></tr></thead>
              <tbody>{orders.data.map((o: any) => (
                <tr key={o.order_id || o.id}><td className="mono small">{o.order_id || o.id}</td>
                  <td>{o.plan}</td><td>¥{o.amount_cny ?? o.amount ?? '—'}</td>
                  <td><Badge tone={o.status === 'paid' ? 'green' : 'orange'}>{o.status}</Badge></td>
                  <td className="small">{fmtTime(o.created_at)}</td></tr>
              ))}</tbody></table></div>}
      </div>
    </div>
  );
}
