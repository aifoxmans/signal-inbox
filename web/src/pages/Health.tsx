import React from 'react';
import { api } from '../api';
import { useFallbackPoll, useRealtime } from '../realtime';
import { Badge, ConnBadge, Empty, ErrorBox, Loading, PageHead, PlatformBadge, RelTime, useLoad } from '../components/ui';

const isDown = (s?: string) => ['offline', 'error', 'disconnected', 'archived'].includes(s || '');

export default function Health() {
  const { data, setData, loading, error, reload } = useLoad<any[]>(() => api.get('/api/health/connections'));
  useRealtime('channel.updated', (p: any) => {
    const ch = p.channel; if (!ch?.source_id) return;
    setData((prev: any) => (prev || []).map((c: any) => c.source_id === ch.source_id
      ? { ...c, status: ch.status, name: ch.name, kind: ch.kind,
          last_message_at: ch.last_message_at ?? c.last_message_at,
          error_code: ch.last_error ?? c.error_code } : c));
  });
  useRealtime('reconnected', reload);
  useFallbackPoll(reload, 30000);
  const down = (data || []).filter(c => isDown(c.status));
  return (
    <div>
      <PageHead title="连接健康" desc="各渠道连接状态与心跳（与渠道端状态一致）；掉线请尽快重新登录">
        <button className="btn" onClick={reload}>刷新</button>
      </PageHead>
      {down.length > 0 && <div className="alert err">{down.length} 个连接已掉线/异常：{down.map(c => c.name).join('、')}。请到渠道端重新验证登录。</div>}
      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : !data?.length ? <div className="card"><Empty text="暂无连接" hint="创建渠道并登录后，这里会显示心跳与最近消息时间" /></div>
        : <div className="table-wrap"><table>
            <thead><tr><th>状态</th><th>名称</th><th>平台</th><th>最近心跳</th><th>最近消息</th><th>错误码</th></tr></thead>
            <tbody>{data.map(c => (
              <tr key={c.source_id} style={isDown(c.status) ? { background: '#fef2f2' } : undefined}>
                <td><span className={`dot ${isDown(c.status) ? 'r' : c.status === 'online' || c.status === 'active' ? 'g' : 'o'}`} />{' '}
                  <ConnBadge s={c.status} />{isDown(c.status) && <Badge tone="red">掉线</Badge>}</td>
                <td><b>{c.name}</b><div className="small muted mono">{c.source_id}</div></td>
                <td><PlatformBadge p={c.kind} /></td>
                <td className="small"><RelTime v={c.last_heartbeat_at} /></td>
                <td className="small"><RelTime v={c.last_message_at} /></td>
                <td className="mono small">{c.error_code || '—'}</td>
              </tr>
            ))}</tbody>
          </table></div>}
    </div>
  );
}
