import React, { useEffect, useState } from 'react';
import { api, showError, toast } from '../api';
import { ErrorBox, Loading, PageHead, useLoad } from '../components/ui';

export default function Offer() {
  const { data, loading, error, reload } = useLoad<any>(() => api.get('/api/offer-profile'));
  const [content, setContent] = useState(''); const [hook, setHook] = useState('');
  const [forbidden, setForbidden] = useState(''); const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (data) {
      setContent(data.content || ''); setHook(data.hook || '');
      setForbidden(Array.isArray(data.forbidden_words) ? data.forbidden_words.join('，') : (data.forbidden_words || ''));
    }
  }, [data]);

  const save = async () => {
    setBusy(true);
    try {
      const r = await api.put('/api/offer-profile', {
        content, hook,
        forbidden_words: forbidden.split(/[,，、\n]/).map(s => s.trim()).filter(Boolean),
      });
      if (r) { setContent(r.content || ''); setHook(r.hook || '');
        setForbidden(Array.isArray(r.forbidden_words) ? r.forbidden_words.join('，') : (r.forbidden_words || '')); }
      toast('Offer Profile 已保存，草稿生成将注入新档案', 'ok'); reload();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  return (
    <div>
      <PageHead title="Offer Profile · 业务档案" desc="评分与回复草稿都会注入这份档案：你卖什么、凭什么打动客户、什么不能说" />
      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : <div className="card" style={{ maxWidth: 860 }}>
            {!data && <div className="alert info">尚未设置业务档案，填写后保存即可生效。</div>}
            <div className="mb"><label>业务档案（产品/服务、目标客户、价格带、优势）</label>
              <textarea name="si-offer-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" rows={7} placeholder="例如：我们做跨境电商 ERP，服务月销 10 万美金以上的 TikTok Shop 卖家，核心是达人建联与订单履约自动化，价格带 299-999 元/月…"
                value={content} onChange={e => setContent(e.target.value)} /></div>
            <div className="mb"><label>钩子 Hook（引流/首单优惠/免费诊断等）</label>
              <textarea name="si-offer-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" rows={3} placeholder="例如：免费帮你诊断店铺达人建联转化率，附一份竞品达人名单样本"
                value={hook} onChange={e => setHook(e.target.value)} /></div>
            <div className="mb"><label>禁用词（逗号分隔，草稿中禁止出现）</label>
              <input name="si-offer-3" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如：最低价，包过，内部渠道" value={forbidden} onChange={e => setForbidden(e.target.value)} /></div>
            <button className="btn primary" disabled={busy} onClick={save}>{busy ? '保存中…' : '保存档案'}</button>
          </div>}
    </div>
  );
}
