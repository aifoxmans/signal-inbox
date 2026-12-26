import React, { useEffect, useRef, useState } from 'react';
import { fmtRelative, fmtTime } from '../api';
import { Icon } from './icons';

export const Loading = ({ text = '加载中…' }: { text?: string }) => (
  <div className="state"><div className="spinner" />{text}</div>
);
export const Empty = ({ text = '暂无数据', hint }: { text?: string; hint?: string }) => (
  <div className="state empty"><div className="empty-icon"><Icon name="inbox" size={34}/></div><div>{text}</div>{hint && <div className="muted small">{hint}</div>}</div>
);
export const ErrorBox = ({ msg, onRetry }: { msg: string; onRetry?: () => void }) => (
  <div className="state error-box"><div><Icon name="alert"/> {msg}</div>{onRetry && <button className="btn sm" onClick={onRetry}>重试</button>}</div>
);

export const Badge = ({ children, tone = 'gray' }: { children: React.ReactNode; tone?: string }) => (
  <span className={`badge tone-${tone}`}>{children}</span>
);

export const scoreTone = (s: number) => s >= 80 ? 'red' : s >= 60 ? 'orange' : s >= 40 ? 'yellow' : 'gray';
export const ScoreBadge = ({ score }: { score: number }) => (
  <span className={`score tone-${scoreTone(score ?? 0)}`}>{score ?? '—'}</span>
);

export const STATUS_LABEL: Record<string, string> = {
  new: '新线索', viewed: '已查看', replied: '已回复', connected: '已加好友',
  negotiating: '洽谈中', won: '已成交', lost: '已流失', invalid: '无效',
};
export const statusTone = (s: string) => ({ new: 'blue', viewed: 'gray', replied: 'purple', connected: 'cyan', negotiating: 'orange', won: 'green', lost: 'gray', invalid: 'gray' } as any)[s] || 'gray';
export const StatusBadge = ({ status }: { status: string }) => <Badge tone={statusTone(status)}>{STATUS_LABEL[status] || status}</Badge>;

export const PLATFORM_LABEL: Record<string, string> = { qq: 'QQ', qq_guild: 'QQ频道', telegram: 'TG', discord: 'Discord', reddit: 'Reddit', webchat: 'Web 客服', manual: '手动' };
export const PlatformBadge = ({ p }: { p: string }) => <Badge tone="outline">{PLATFORM_LABEL[p] || p}</Badge>;

export const connTone = (s?: string) => {
  if (!s) return 'gray';
  if (['online', 'active', 'connected', 'ok', 'healthy'].includes(s)) return 'green';
  if (['degraded', 'awaiting_verify', 'awaiting_qr', 'qr_scanned', 'needs_verify', 'awaiting_code', 'provisioning', 'pending'].includes(s)) return 'orange';
  if (['offline', 'error', 'disconnected', 'archived'].includes(s)) return 'red';
  return 'gray';
};
export const CONN_LABEL: Record<string, string> = {
  online: '在线', offline: '离线', degraded: '降级', provisioning: '开通中', awaiting_qr: '等待扫码',
  qr_scanned: '已扫码', needs_verify: '需验证', archived: '已归档', awaiting_code: '等待验证码', awaiting_verify: '需重新验证', awaiting_password: '等待2FA',
  active: '活跃', connected: '已连接', disconnected: '已断开', error: '异常', pending: '待处理',
};
export const ConnBadge = ({ s }: { s?: string }) => <Badge tone={connTone(s)}>{CONN_LABEL[s || ''] || s || '未知'}</Badge>;

/** 相对时间（hover 显示完整时间），每 30 秒本地重渲染，不发请求 */
export const RelTime = ({ v }: { v?: string | number | null }) => {
  const [, setTick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => setTick(x => x + 1), 30000);
    return () => clearInterval(t);
  }, []);
  if (!v) return <>—</>;
  return <span title={fmtTime(v)}>{fmtRelative(v)}</span>;
};

/** 简单数据加载 hook：仅首次加载显示 loading，reload 静默更新不闪烁 */
export function useLoad<T>(fn: () => Promise<T>, deps: any[] = []) {
  const [data, setData] = useState<T | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [tick, setTick] = useState(0);
  const hasData = useRef(false);
  const reload = () => setTick(t => t + 1);
  useEffect(() => {
    let alive = true;
    if (!hasData.current) setLoading(true); // 已有数据时静默刷新，界面不闪
    fn().then(d => { if (alive) { hasData.current = true; setData(d); setError(''); setLoading(false); } })
      .catch(e => { if (alive) { if (!hasData.current) setError(e?.message || '加载失败'); setLoading(false); } });
    return () => { alive = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, tick]);
  return { data, setData, loading, error, reload };
}

export const Switch = ({ checked, onChange, disabled }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean }) => (
  <button type="button" role="switch" aria-checked={checked} disabled={disabled}
    className={`switch ${checked ? 'on' : ''}`} onClick={() => onChange(!checked)}><span /></button>
);

export const PageHead = ({ title, desc, children }: { title: string; desc?: string; children?: React.ReactNode }) => (
  <div className="page-head"><div><h1>{title}</h1>{desc && <p>{desc}</p>}</div><div className="head-actions">{children}</div></div>
);

export const Modal = ({ title, onClose, children, wide }: {
  title: string; onClose: () => void; children: React.ReactNode; wide?: boolean;
}) => {
  useEffect(() => {
    const fn = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', fn);
    return () => window.removeEventListener('keydown', fn);
  }, [onClose]);
  return (<>
    <div className="modal-mask" onClick={onClose} />
    <div className={`modal ${wide ? 'wide' : ''}`} role="dialog" aria-label={title}>
      <div className="modal-head"><h2>{title}</h2>
        <button className="btn sm ghost" onClick={onClose}><Icon name="x" size={16}/> 关闭</button></div>
      <div className="modal-body">{children}</div>
    </div>
  </>);
};
