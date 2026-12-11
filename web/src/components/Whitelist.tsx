import React, { useMemo, useState } from 'react';
import { Badge, Empty, Switch } from './ui';

/**
 * 群/会话白名单列表（QQ 群、Telegram 群/频道共用，风格与 Sources 页一致）：
 * 顶部说明 + 名称/ID 搜索 + 全选/清空（只作用于当前可见项）+ 已选计数 +
 * 每项「监听中」绿徽标 /「未启用」灰徽标。开关只是本地勾选，点保存才生效。
 */
export function Whitelist({ items, onChange, noun, extraNote }: {
  items: any[];
  onChange: (items: any[]) => void;
  noun: string; // 如「群」「群/频道」
  extraNote?: string;
}) {
  const [query, setQuery] = useState('');
  const q = query.trim().toLowerCase();
  const visible = useMemo(
    () => !q ? items : items.filter(g =>
      String(g.name || '').toLowerCase().includes(q) ||
      String(g.external_id || '').toLowerCase().includes(q) ||
      (g.kind === 'guild_channel' && 'qq频道 频道'.includes(q))),
    [items, q]);
  const selected = items.filter(g => g.enabled).length;
  const filtering = q.length > 0;

  const toggle = (g: any, v: boolean) =>
    onChange(items.map(x => x.external_id === g.external_id ? { ...x, enabled: v } : x));
  // 全选/清空只作用于搜索过滤后可见的项，不动被过滤掉的勾选状态。
  const setVisible = (v: boolean) => {
    const ids = new Set(visible.map(g => g.external_id));
    onChange(items.map(x => ids.has(x.external_id) ? { ...x, enabled: v } : x));
  };

  return (
    <div>
      <div className="small muted mb">
        新{noun}默认关闭（未启用）：打开开关并点「保存白名单」后才开始监听，未启用的{noun}消息直接丢弃。
        {extraNote ? <> {extraNote}</> : null}
      </div>
      <div className="toolbar" style={{ marginBottom: 8 }}>
        <div className="field wide">
          <input name="si-whitelist-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder={`搜索${noun}名称或 ID`} value={query}
            onChange={e => setQuery(e.target.value)} />
        </div>
        <button className="btn sm" disabled={!visible.length} onClick={() => setVisible(true)}>
          {filtering ? '全选可见' : '全选'}</button>
        <button className="btn sm" disabled={!visible.length} onClick={() => setVisible(false)}>
          {filtering ? '清空可见' : '清空'}</button>
        <span className="muted small">已选 {selected}/共 {items.length}</span>
      </div>
      {filtering && <div className="small muted mb">
        正在过滤：显示 {visible.length}/{items.length} 个；全选/清空只作用于可见项，被过滤掉的勾选不受影响。</div>}
      {visible.length === 0
        ? <Empty text={`没有匹配的${noun}`} hint="换个关键词，或清空搜索框" />
        : <div style={{ maxHeight: 380, overflowY: 'auto' }}>
            {visible.map(g => (
              <div key={g.external_id} className="row"
                style={{ padding: '8px 0', borderBottom: '1px solid #eef2f7' }}>
                <Switch checked={!!g.enabled} onChange={v => toggle(g, v)} />
                <div className="grow"><b>{g.name}</b>
                  <div className="small muted mono">{g.external_id}</div></div>
                {g.kind === 'guild_channel' && <Badge tone="purple">QQ频道</Badge>}
                {g.kind === 'group' && <Badge tone="outline">群</Badge>}
                <Badge tone={g.enabled ? 'green' : 'gray'}>{g.enabled ? '监听中' : '未启用'}</Badge>
              </div>
            ))}
          </div>}
    </div>
  );
}
