import React, { useCallback, useEffect, useState } from 'react';
import { api, copyText, fmtTime, qs, showError, toast } from '../api';
import { Badge, Empty, ErrorBox, Loading, Modal, PageHead, PlatformBadge, RelTime, ScoreBadge, STATUS_LABEL, StatusBadge } from '../components/ui';
import { useFallbackPoll, useRealtime } from '../realtime';
import { Icon } from '../components/icons';

const NEXT: Record<string, string[]> = {
  new: ['viewed', 'replied', 'connected', 'negotiating', 'won', 'lost', 'invalid'],
  viewed: ['replied', 'connected', 'negotiating', 'won', 'lost', 'invalid'],
  replied: ['connected', 'negotiating', 'won', 'lost', 'invalid'],
  connected: ['negotiating', 'won', 'lost', 'invalid'],
  negotiating: ['won', 'lost', 'invalid'],
  won: [], lost: [], invalid: ['new'],
};

export default function Inbox() {
  const [status, setStatus] = useState(''); const [platform, setPlatform] = useState('');
  const [minScore, setMinScore] = useState(''); const [q, setQ] = useState('');
  const [applied, setApplied] = useState({ status: '', platform: '', minScore: '', q: '' });
  const [items, setItems] = useState<any[]>([]); const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(true); const [error, setError] = useState('');
  const [offset, setOffset] = useState(0); const LIMIT = 30;
  const [detailId, setDetailId] = useState<string | null>(new URLSearchParams(location.hash.split('?')[1]).get('lead'));
  const [manualOpen, setManualOpen] = useState(false);

  const [loaded, setLoaded] = useState(false);
  const load = useCallback(async () => {
    if (!loaded) setLoading(true);
    try {
      const d = await api.get(`/api/leads${qs({ status: applied.status, platform: applied.platform, min_score: applied.minScore, q: applied.q, limit: LIMIT, offset })}`);
      setItems(d.items || []); setTotal(d.total ?? (d.items || []).length); setError('');
    } catch (e: any) { if (!loaded) setError(e.message); }
    finally { setLoading(false); setLoaded(true); }
  }, [applied, offset, loaded]);
  useEffect(() => { load(); }, [load]);

  // socket 增量：新线索原地插入（符合当前筛选且在第一页），更新原地合并
  const matches = (l: any) =>
    (!applied.status || l.status === applied.status) &&
    (!applied.platform || l.platform === applied.platform) &&
    (!applied.minScore || l.score >= Number(applied.minScore)) &&
    (!applied.q || `${l.text} ${l.author_name} ${l.community_name}`.includes(applied.q));
  useRealtime('lead.created', (p: any) => {
    const l = p.lead; if (!l) return;
    setTotal(t => t + 1);
    if (offset === 0 && matches(l))
      setItems(prev => prev.some((x: any) => x.id === l.id) ? prev : [l, ...prev].slice(0, LIMIT));
  });
  useRealtime('lead.updated', (p: any) => {
    const l = p.lead; if (!l) return;
    setItems(prev => prev.map((x: any) => x.id === l.id ? { ...x, ...l } : x));
  });
  useRealtime('reconnected', load);
  useFallbackPoll(load, 30000);

  const apply = () => { setOffset(0); setApplied({ status, platform, minScore, q }); };

  return (
    <div>
      <PageHead title="线索收件箱" desc="来自已授权群/社区的购买意向线索，按分数优先处理" >
        <button className="btn primary" onClick={() => setManualOpen(true)}><Icon name="manual" size={15}/> 手动提交</button>
        <button className="btn" onClick={load}><Icon name="refresh" size={15}/> 刷新</button>
      </PageHead>
      <div className="toolbar card" style={{ padding: 14 }}>
        <div className="field"><label>状态</label>
          <select name="si-inbox-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={status} onChange={e => setStatus(e.target.value)}>
            <option value="">全部状态</option>
            {Object.entries(STATUS_LABEL).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
          </select></div>
        <div className="field"><label>平台</label>
          <select name="si-inbox-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={platform} onChange={e => setPlatform(e.target.value)}>
            <option value="">全部平台</option><option value="qq">QQ</option><option value="qq_guild">QQ频道</option><option value="telegram">TG</option>
            <option value="discord">Discord</option><option value="reddit">Reddit</option><option value="webchat">Web 在线客服</option><option value="manual">手动</option>
          </select></div>
        <div className="field"><label>最低分</label>
          <input name="si-inbox-3" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="number" min={0} max={100} placeholder="如 60" value={minScore} onChange={e => setMinScore(e.target.value)} /></div>
        <div className="field wide"><label>搜索原文 / 作者 / 群</label>
          <input name="si-inbox-4" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="输入关键词回车搜索" value={q} onChange={e => setQ(e.target.value)}
            onKeyDown={e => e.key === 'Enter' && apply()} /></div>
        <button className="btn primary" onClick={apply}>筛选</button>
        <button className="btn" onClick={() => { setStatus(''); setPlatform(''); setMinScore(''); setQ(''); setOffset(0); setApplied({ status: '', platform: '', minScore: '', q: '' }); }}>重置</button>
      </div>

      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={load} /></div>
        : items.length === 0 ? <div className="card"><Empty text="暂无线索" hint="接入渠道并启用群白名单后，命中的购买意向会出现在这里；也可点上方「手动提交」试一条" /></div>
        : (
          <>
            <div className="table-wrap"><table>
              <thead><tr><th>分数</th><th>线索</th><th>品类/意图</th><th>来源</th><th>时间</th><th>状态</th></tr></thead>
              <tbody>
                {items.map(l => (
                  <tr key={l.id} className="clickable" onClick={() => setDetailId(l.id)}>
                    <td><ScoreBadge score={l.score} /></td>
                    <td><div className="lead-text">{l.text}</div>
                      <div className="row small muted" style={{ marginTop: 4 }}>
                        <span>{l.author_name || l.author_external_id || '未知作者'}</span>
                        {l.scoring_degraded && <Badge tone="orange">规则降级评分</Badge>}
                        {l.erp_pushed && <Badge tone="cyan">已推 ERP</Badge>}
                        {l.feedback && <Badge tone="purple">{{ is_customer: '是客户', not_customer: '不是客户', vendor_pitch: '同行广告' }[l.feedback as string] || l.feedback}</Badge>}
                      </div></td>
                    <td>{l.category || '—'}<div className="small muted">{l.intent_type || ''}{l.urgency ? ` · 紧急度 ${l.urgency}` : ''}</div></td>
                    <td><PlatformBadge p={l.platform} /><div className="small muted" style={{ marginTop: 4 }}>{l.community_name || l.community_external_id || '—'}</div></td>
                    <td className="small" style={{ whiteSpace: 'nowrap' }}><RelTime v={l.created_at} /></td>
                    <td><StatusBadge status={l.status} /></td>
                  </tr>
                ))}
              </tbody>
            </table></div>
            <div className="row mt" style={{ justifyContent: 'space-between' }}>
              <span className="muted small">共 {total} 条</span>
              <span className="row">
                <button className="btn sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - LIMIT))}>上一页</button>
                <button className="btn sm" disabled={offset + LIMIT >= total} onClick={() => setOffset(offset + LIMIT)}>下一页</button>
              </span>
            </div>
          </>
        )}
      {manualOpen && <ManualModal onClose={() => setManualOpen(false)} onDone={load} />}
      {detailId && <LeadDrawer id={detailId} onClose={() => setDetailId(null)} onChanged={load} />}
    </div>
  );
}


function ManualModal({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [text, setText] = useState(''); const [source, setSource] = useState('');
  const [author, setAuthor] = useState(''); const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<any>(null);
  const submit = async () => {
    if (!text.trim()) return;
    setBusy(true); setResult(null);
    try {
      const r = await api.post('/api/manual/submit', {
        text: text.trim(),
        ...(source.trim() ? { source_label: source.trim() } : {}),
        ...(author.trim() ? { author_label: author.trim() } : {}),
      });
      setResult(r);
      if (r.is_lead) { toast('判定为线索，已进入收件箱', 'ok'); onDone(); }
    } catch (e) { showError(e); } finally { setBusy(false); }
  };
  return (
    <Modal title="手动提交线索" onClose={onClose} wide>
      <div className="small muted mb">粘贴任意群聊/私信文本，立即走预筛 + 评分管线；判定为线索自动进入收件箱。也适合验证关键词包效果。</div>
      <label>文本内容</label>
      <textarea name="si-inbox-5" autoComplete="off" data-lpignore="true" data-1p-ignore="true" rows={6} placeholder="例如：求推荐一款适合小户型的扫地机器人，预算 2000 左右，这周就要下单"
        value={text} onChange={e => setText(e.target.value)} />
      <div className="grid2 mt">
        <div><label>来源标签（可选）</label><input name="si-inbox-6" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如：XX 行业交流群" value={source} onChange={e => setSource(e.target.value)} /></div>
        <div><label>作者标签（可选）</label><input name="si-inbox-7" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如：群友小王" value={author} onChange={e => setAuthor(e.target.value)} /></div>
      </div>
      {result && <div className="mt" style={{ borderTop: '1px solid #eef2f7', paddingTop: 14 }}>
        <div className="row mb"><ScoreBadge score={result.score} />
          <Badge tone={result.is_lead ? 'green' : 'gray'}>{result.is_lead ? '判定为线索' : '非线索'}</Badge>
          {result.degraded && <Badge tone="orange">规则降级评分（LLM 未配置/不可用）</Badge>}</div>
        <div className="quote">{result.reason || '—'}</div>
      </div>}
      <div className="btn-row mt">
        <button className="btn primary" disabled={busy || !text.trim()} onClick={submit}>
          {busy ? '评分中…' : '提交并评分'}</button>
        {result && <button className="btn" onClick={() => { setText(''); setResult(null); }}>继续提交下一条</button>}
        <button className="btn" onClick={onClose}>关闭</button>
      </div>
    </Modal>
  );
}

function LeadDrawer({ id, onClose, onChanged }: { id: string; onClose: () => void; onChanged: () => void }) {
  const [data, setData] = useState<any>(null); const [loading, setLoading] = useState(true);
  const [error, setError] = useState(''); const [busy, setBusy] = useState('');
  const [assignee, setAssignee] = useState(''); const [deal, setDeal] = useState('');
  const [draft, setDraft] = useState<any>(null);

  const load = useCallback(async () => {
    try { const d = await api.get(`/api/leads/${id}`); setData(d); setAssignee(d.lead?.assignee_id || ''); setError(''); }
    catch (e: any) { setError(e.message); } finally { setLoading(false); }
  }, [id]);
  useEffect(() => { load(); }, [load]);
  useEffect(() => {
    const fn = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', fn); return () => window.removeEventListener('keydown', fn);
  }, [onClose]);

  const act = async (key: string, fn: () => Promise<any>, okMsg?: string) => {
    setBusy(key);
    try { await fn(); if (okMsg) toast(okMsg, 'ok'); await load(); onChanged(); }
    catch (e) { showError(e); } finally { setBusy(''); }
  };

  const lead = data?.lead;
  const lc = lead?.locate_card;
  return (
    <>
      <div className="drawer-mask" onClick={onClose} />
      <aside className="drawer">
        <div className="drawer-head">
          <div><h2>线索详情</h2><div className="muted small mono">{id}</div></div>
          <button className="btn sm" onClick={onClose}>关闭</button>
        </div>
        {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={load} /> : lead && (
          <>
            <div className="row mb">
              <ScoreBadge score={lead.score} /><StatusBadge status={lead.status} /><PlatformBadge p={lead.platform} />
              {lead.category && <Badge tone="blue">{lead.category}</Badge>}
              {lead.scoring_degraded && <Badge tone="orange">LLM 不可用 · 规则降级评分</Badge>}
              {lead.erp_pushed && <Badge tone="cyan">已推 ERP</Badge>}
            </div>

            {['qq','telegram'].includes(lead.platform) && lead.source_id && <a className="btn primary mb" href={'#/dialogs?source='+lead.source_id+'&peer='+encodeURIComponent(lead.community_external_id)}>进入渠道会话</a>}
            {lead.platform==='webchat' && <a className="btn primary mb" href={'#/desk?conversation='+lead.community_external_id}>返回客服会话</a>}
            {lc && (
              <div className="locate">
                <h4>QQ 3 秒定位卡 — 在 QQ 里快速找到这条发言</h4>
                <dl className="kv">
                  <dt>群名</dt><dd>{lc.group_name || '—'}</dd>
                  <dt>群号</dt><dd className="row"><span className="mono">{lc.group_id || '—'}</span>
                    {lc.group_id && <button className="btn sm" onClick={() => copyText(String(lc.group_id), '群号已复制')}>复制群号</button>}</dd>
                  <dt>发言人</dt><dd>{lc.author_name || '—'}</dd>
                  <dt>精确时间</dt><dd>{fmtTime(lc.occurred_at)}</dd>
                  <dt>原文</dt><dd>{lc.text}</dd>
                </dl>
                <div className="btn-row mt">
                  <button className="btn sm" onClick={() => copyText(lc.text || '', '原文已复制，去群里搜索定位')}>复制原文去群内搜索</button>
                </div>
                <div className="small muted mt">提示：打开 QQ 群 → 聊天记录搜索 → 粘贴原文或按发言人+时间定位。</div>
              </div>
            )}

            <div className="section"><h4>原文与上下文</h4>
              {(lead.context_before || lc?.context_before) && <><div className="small muted">上文</div><div className="context mb">{lead.context_before || lc?.context_before}</div></>}
              <div className="quote">{lead.text}</div>
              <dl className="kv mt">
                <dt>作者</dt><dd>{lead.author_name || '—'} <span className="muted mono small">{lead.author_external_id || ''}</span></dd>
                <dt>来源群</dt><dd>{lead.community_name || '—'} <span className="muted mono small">{lead.community_external_id || ''}</span></dd>
                <dt>创建时间</dt><dd><RelTime v={lead.created_at} /></dd>
                {lead.first_replied_at && <><dt>首次回复</dt><dd><RelTime v={lead.first_replied_at} /></dd></>}
                {lead.budget_signal && <><dt>预算信号</dt><dd>{lead.budget_signal}</dd></>}
                {lead.deal_amount_cny != null && <><dt>成交金额</dt><dd>¥{lead.deal_amount_cny}</dd></>}
              </dl>
            </div>

            <div className="section"><h4>判定理由</h4>
              <div>{lead.reason || '—'}</div>
              {lead.reply_angle && <div className="mt"><span className="muted small">回复切入点：</span>{lead.reply_angle}</div>}
              <div className="row mt small muted"><span>意图 {lead.intent_type || '—'}</span><span>紧急度 {lead.urgency ?? '—'}</span></div>
            </div>

            <div className="section"><h4>状态流转</h4>
              {(NEXT[lead.status] || []).length === 0
                ? <div className="muted small">已是终态（{STATUS_LABEL[lead.status]}），不可再流转。</div>
                : <div className="btn-row">
                    {(NEXT[lead.status] || []).map(s => (
                      <button key={s} className={`btn sm ${s === 'won' ? 'primary' : ''}`} disabled={!!busy}
                        onClick={() => act('st' + s, () => api.post(`/api/leads/${id}/status`,
                          { status: s, ...(s === 'won' && deal ? { deal_amount_cny: Number(deal) } : {}) }), `已流转到「${STATUS_LABEL[s]}」`)}>
                        → {STATUS_LABEL[s]}</button>
                    ))}
                  </div>}
              <div className="row mt"><div style={{ width: 200 }}><label>成交金额（¥，流转到已成交时带上）</label>
                <input name="si-inbox-8" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="number" min={0} placeholder="如 5000" value={deal} onChange={e => setDeal(e.target.value)} /></div></div>
            </div>

            <div className="section"><h4>快速标注（校准评分）</h4>
              <div className="btn-row">
                {([['is_customer', '是客户'], ['not_customer', '不是客户'], ['vendor_pitch', '同行广告']] as const).map(([v, label]) => (
                  <button key={v} className={`btn sm ${lead.feedback === v ? 'primary' : ''}`} disabled={!!busy}
                    onClick={() => act('fb' + v, () => api.post(`/api/leads/${id}/feedback`, { feedback: v }), '已标注')}>{label}</button>
                ))}
              </div>
            </div>

            <div className="section"><h4>负责人</h4>
              <div className="row"><div className="grow"><input name="si-inbox-9" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="负责人用户 ID（assignee_id）" value={assignee} onChange={e => setAssignee(e.target.value)} /></div>
                <button className="btn" disabled={!!busy || !assignee.trim()}
                  onClick={() => act('assign', () => api.post(`/api/leads/${id}/assign`, { assignee_id: assignee.trim() }), '已分配')}>分配</button></div>
              <div className="small muted mt">当前负责人：{lead.assignee_id || '未分配'}</div>
            </div>

            <div className="section"><h4>回复草稿（群内版 + 私聊版）</h4>
              <button className="btn primary" disabled={busy === 'draft'} onClick={async () => {
                setBusy('draft');
                try { setDraft(await api.post(`/api/leads/${id}/draft`)); }
                catch (e) { showError(e); } finally { setBusy(''); }
              }}>{busy === 'draft' ? '生成中…' : '生成双版草稿'}</button>
              {draft && <div className="mt">
                {draft.degraded && <div className="alert warn">模板生成（LLM 未配置/降级），发送前请人工润色。</div>}
                <label>群内回复</label><div className="quote">{draft.group_reply}</div>
                <div className="btn-row mt mb"><button className="btn sm" onClick={() => copyText(draft.group_reply || '', '群内版已复制')}>复制群内版</button></div>
                <label>私聊开场</label><div className="quote">{draft.private_reply}</div>
                <div className="btn-row mt"><button className="btn sm" onClick={() => copyText(draft.private_reply || '', '私聊版已复制')}>复制私聊版</button></div>
                <div className="small muted mt">系统不会自动发送，请复制后由你本人发送。</div>
              </div>}
            </div>

            <div className="section"><h4>更多操作</h4>
              <div className="btn-row">
                <button className="btn" disabled={!!busy} onClick={() => act('erp', async () => {
                  const r = await api.post(`/api/leads/${id}/push-erp`);
                  toast(r.stub ? `已推送（stub 模式，ref: ${r.erp_ref || '—'}）` : `已推送 ERP（ref: ${r.erp_ref || '—'}）`, 'ok');
                })}>推送到 ERP</button>
                <button className="btn" disabled={!!busy} onClick={() => {
                  if (confirm(`抑制作者「${lead.author_name || lead.author_external_id}」？之后其发言不再产生线索。`))
                    act('suppress', () => api.post(`/api/leads/${id}/suppress-author`), '已抑制该作者');
                }}>抑制作者</button>
              </div>
            </div>

            <div className="section"><h4>作者历史（{data.author_history?.length || 0}）</h4>
              {!data.author_history?.length ? <div className="muted small">该作者暂无其他线索记录。</div>
                : data.author_history.map((h: any) => (
                  <div key={h.id} className="row" style={{ borderBottom: '1px solid #eef2f7', padding: '7px 0', alignItems: 'flex-start' }}>
                    <ScoreBadge score={h.score} /><div className="grow"><div className="lead-text">{h.text}</div>
                      <div className="small muted"><RelTime v={h.created_at} /> · {h.community_name || ''}</div></div>
                    <StatusBadge status={h.status} />
                  </div>))}
            </div>

            <div className="section"><h4>事件时间线</h4>
              {!data.events?.length ? <div className="muted small">暂无事件。</div>
                : <ul className="timeline">{data.events.map((ev: any) => (
                  <li key={ev.id}><div>{ev.event_type}
                    {ev.from_status && <>：{STATUS_LABEL[ev.from_status] || ev.from_status} → {STATUS_LABEL[ev.to_status] || ev.to_status}</>}
                    {ev.note && <span className="muted">（{ev.note}）</span>}</div>
                    <div className="small muted"><RelTime v={ev.created_at} />{ev.actor_id ? ` · ${ev.actor_id}` : ''}</div></li>
                ))}</ul>}
            </div>
          </>
        )}
      </aside>
    </>
  );
}
