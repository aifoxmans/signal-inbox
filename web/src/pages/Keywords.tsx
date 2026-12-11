import React, { useState } from 'react';
import { api, showError, toast } from '../api';
import { Badge, Empty, ErrorBox, Loading, PageHead, useLoad } from '../components/ui';

const KINDS: Record<string, { label: string; desc: string; tone: string }> = {
  include: { label: '品类词 include', desc: '命中才进入评分（你卖什么）', tone: 'blue' },
  intent: { label: '意图词 intent', desc: '购买意向信号（求推荐/预算/下单…）', tone: 'green' },
  exclude: { label: '排除词 exclude', desc: '命中直接过滤（广告/招聘/闲聊…）', tone: 'red' },
};

export default function Keywords() {
  const { data, loading, error, reload } = useLoad<any>(() => api.get('/api/keywords'));
  const [term, setTerm] = useState(''); const [kind, setKind] = useState('include');
  const [weight, setWeight] = useState(''); const [busy, setBusy] = useState(false);

  const add = async () => {
    if (!term.trim()) return toast('请填写关键词', 'err');
    setBusy(true);
    try {
      await api.post('/api/keywords', { term: term.trim(), kind, ...(weight ? { weight: Number(weight) } : {}) });
      toast('已添加，预筛器已热更新', 'ok'); setTerm(''); setWeight(''); reload();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  const keywords: any[] = data?.keywords || [];
  const packs: any[] = data?.packs || [];
  const packName = (id: any) => packs.find(p => p.id === id)?.name;

  return (
    <div>
      <PageHead title="关键词包" desc="预筛规则：品类词决定看什么，意图词决定是不是想买，排除词过滤噪声">
        <button className="btn" onClick={reload}>刷新</button>
      </PageHead>
      <div className="card mb"><h3>新增关键词</h3>
        <div className="toolbar" style={{ marginBottom: 0 }}>
          <div className="field wide"><label>关键词</label>
            <input name="si-keywords-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如：扫地机器人 / 求推荐 / 广告勿扰" value={term} onChange={e => setTerm(e.target.value)}
              onKeyDown={e => e.key === 'Enter' && add()} /></div>
          <div className="field"><label>类型</label>
            <select name="si-keywords-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={kind} onChange={e => setKind(e.target.value)}>
              {Object.entries(KINDS).map(([k, v]) => <option key={k} value={k}>{v.label}</option>)}
            </select></div>
          <div className="field" style={{ minWidth: 100 }}><label>权重（可选）</label>
            <input name="si-keywords-3" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="number" step="0.1" placeholder="1.0" value={weight} onChange={e => setWeight(e.target.value)} /></div>
          <button className="btn primary" disabled={busy} onClick={add}>{busy ? '添加中…' : '添加'}</button>
        </div>
      </div>

      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : keywords.length === 0 ? <div className="card"><Empty text="暂无关键词" hint="先添加你的品类词与意图词，否则预筛会放行/拦截异常" /></div>
        : <div className="grid3">
            {Object.entries(KINDS).map(([k, meta]) => {
              const list = keywords.filter(w => w.kind === k);
              return (
                <div key={k} className="card">
                  <h3><Badge tone={meta.tone}>{meta.label}</Badge> <span className="muted small">{list.length} 个</span></h3>
                  <div className="small muted mb">{meta.desc}</div>
                  {list.length === 0 ? <div className="muted small">暂无</div> : list.map(w => (
                    <div key={w.id} className="row" style={{ padding: '7px 0', borderBottom: '1px solid #eef2f7', justifyContent: 'space-between' }}>
                      <span>{w.term}
                        {w.weight != null && <span className="muted small"> · w={w.weight}</span>}
                        {packName(w.pack_id) && <span className="muted small"> · {packName(w.pack_id)}</span>}
                        {w.enabled === false && <Badge tone="gray">已停用</Badge>}</span>
                      <button className="btn sm ghost" onClick={async () => {
                        try { await api.del(`/api/keywords/${w.id}`); toast('已删除', 'ok'); reload(); } catch (e) { showError(e); }
                      }}>删除</button>
                    </div>
                  ))}
                </div>
              );
            })}
          </div>}
    </div>
  );
}
