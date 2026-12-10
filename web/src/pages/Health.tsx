import React from 'react';
import { api, fmtTime } from '../api';
import { Badge, ConnBadge, Empty, ErrorBox, Loading, PageHead, PlatformBadge, useLoad } from '../components/ui';

const isDown = (s?: string) => ['offline', 'error', 'disconnected', 'archived'].includes(s || '');

export default function Health() {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get('/api/health/connections'));
  const down = (data || []).filter(c => isDown(c.status));
  return (
    <div>
      <PageHead title="连接健康" desc="各数据源连接状态与心跳；掉线请尽快重新登录，避免漏线索">
        <button className="btn" onClick={reload}>↻ 刷新</button>
      </PageHead>
      {down.length > 0 && <div className="alert err">⚠ {down.length} 个连接已掉线/异常：{down.map(c => c.name).join('、')}。请到 QQ 实例 / Telegram 页重新登录。</div>}
      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : !data?.length ? <div className="card"><Empty text="暂无连接" hint="创建数据源并登录后，这里会显示心跳与最近消息时间" /></div>
        : <div className="table-wrap"><table>
            <thead><tr><th>状态</th><th>名称</th><th>平台</th><th>最近心跳</th><th>最近消息</th><th>错误码</th></tr></thead>
            <tbody>{data.map(c => (
              <tr key={c.source_id} style={isDown(c.status) ? { background: '#fef2f2' } : undefined}>
                <td><span className={`dot ${isDown(c.status) ? 'r' : c.status === 'online' || c.status === 'active' ? 'g' : 'o'}`} />{' '}
                  <ConnBadge s={c.status} />{isDown(c.status) && <Badge tone="red">掉线</Badge>}</td>
                <td><b>{c.name}</b><div className="small muted mono">{c.source_id}</div></td>
                <td><PlatformBadge p={c.kind} /></td>
                <td className="small">{fmtTime(c.last_heartbeat_at)}</td>
                <td className="small">{fmtTime(c.last_message_at)}</td>
                <td className="mono small">{c.error_code || '—'}</td>
              </tr>
            ))}</tbody>
          </table></div>}
    </div>
  );
}
