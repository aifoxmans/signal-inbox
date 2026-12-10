import React, { useState } from 'react';
import { api, showError } from '../api';
import { Badge, PageHead, ScoreBadge } from '../components/ui';

export default function Manual() {
  const [text, setText] = useState(''); const [source, setSource] = useState(''); const [author, setAuthor] = useState('');
  const [busy, setBusy] = useState(false); const [result, setResult] = useState<any>(null);

  const submit = async () => {
    if (!text.trim()) return;
    setBusy(true); setResult(null);
    try {
      setResult(await api.post('/api/manual/submit', {
        text: text.trim(),
        ...(source.trim() ? { source_label: source.trim() } : {}),
        ...(author.trim() ? { author_label: author.trim() } : {}),
      }));
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  return (
    <div>
      <PageHead title="手动提交" desc="粘贴任意群聊/私信文本，立即走预筛 + 评分管线（也适合验证关键词包效果）" />
      <div className="grid2">
        <div className="card"><h3>提交文本</h3>
          <label>文本内容</label>
          <textarea rows={8} placeholder="例如：求推荐一款适合小户型的扫地机器人，预算 2000 左右，这周就要下单" value={text} onChange={e => setText(e.target.value)} />
          <div className="grid2 mt">
            <div><label>来源标签（可选）</label><input placeholder="如：XX 行业交流群" value={source} onChange={e => setSource(e.target.value)} /></div>
            <div><label>作者标签（可选）</label><input placeholder="如：群友小王" value={author} onChange={e => setAuthor(e.target.value)} /></div>
          </div>
          <button className="btn primary mt" disabled={busy || !text.trim()} onClick={submit}>{busy ? '评分中…' : '提交并评分'}</button>
        </div>
        <div className="card"><h3>评分结果</h3>
          {!result ? <div className="muted">提交后这里展示分数、是否判定为线索与理由。判定为线索时会自动进入收件箱。</div>
            : <div>
                <div className="row mb"><ScoreBadge score={result.score} />
                  <Badge tone={result.is_lead ? 'green' : 'gray'}>{result.is_lead ? '判定为线索' : '非线索'}</Badge>
                  {result.degraded && <Badge tone="orange">规则降级评分（LLM 不可用）</Badge>}</div>
                <div className="quote">{result.reason || '—'}</div>
                {result.lead_id && <div className="mt small">已生成线索 <span className="mono">{result.lead_id}</span>，
                  <a href="#/inbox">去收件箱查看 →</a></div>}
              </div>}
        </div>
      </div>
    </div>
  );
}
