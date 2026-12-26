import { useState } from 'react';
import { api, fmtTime, showError, toast } from '../api';
import { Badge, Empty, ErrorBox, Loading, Modal, useLoad } from '../components/ui';
import { Icon } from '../components/icons';

type Policy = { can_manage: boolean; days: number; enabled: boolean };
type Entry = { id: string; created_at: string; action: string; preview: string };
type Page = { items: Entry[]; next_cursor: string | null };
const empty = { action: '', from: '', to: '' };
const path = '/api/audit-settings';

export default function AuditLogs() {
  const policy = useLoad<Policy>(() => api.get(path));
  const [manage, setManage] = useState(false);
  const [open, setOpen] = useState(false);
  const [revision, refresh] = useState(0);
  const p = policy.data;
  return (
    <section className="card" aria-label="审计日志">
      <div className="row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <h3 style={{ margin: 0 }}>
          <Icon name="list" size={17} /> 审计日志{' '}
          {p && (
            <Badge tone={p.enabled ? 'blue' : 'gray'}>
              {p.enabled ? '自动保留 ' + p.days + ' 天' : '定期清理已关闭'}
            </Badge>
          )}
        </h3>
        <div className="btn-row">
          {p?.can_manage && (
            <button className="btn sm" onClick={() => setManage(true)}>
              清理设置
            </button>
          )}
          {open && (
            <button className="btn sm" onClick={() => refresh(revision + 1)}>
              <Icon name="refresh" size={14} /> 刷新
            </button>
          )}
          <button className="btn sm" aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? '收起日志' : '查看日志'}
          </button>
        </div>
      </div>
      {policy.error && <ErrorBox msg={policy.error} onRetry={policy.reload} />}
      {open && <Browser key={revision} />}
      {manage && p && (
        <Retention
          p={p}
          close={() => setManage(false)}
          saved={() => {
            setManage(false);
            policy.reload();
            refresh(revision + 1);
          }}
        />
      )}
    </section>
  );
}

function Retention({ p, close, saved }: { p: Policy; close: () => void; saved: () => void }) {
  const [enabled, setEnabled] = useState(p.enabled);
  const [days, setDays] = useState(String(p.days));
  const [busy, setBusy] = useState(false);
  const n = Number(days);
  const valid = Number.isInteger(n) && n >= 1 && n <= 3650;
  const submit = async (manual: boolean) => {
    if (!valid) return;
    if (manual && !confirm('立即永久删除本租户 ' + n + ' 天前的审计记录？本次操作不会修改定期清理设置。'))
      return;
    if (
      !manual &&
      enabled &&
      (!p.enabled || n < p.days) &&
      !confirm('开启后系统每小时检查并永久删除 ' + n + ' 天前的审计记录，确认保存？')
    )
      return;
    setBusy(true);
    try {
      if (manual) {
        const res = await api.post('/api/audit-cleanup', { days: n, confirm: true });
        toast(
          '已清理 ' + res.deleted + ' 条日志' + (res.limit_reached ? '，已达单次上限，可继续清理' : ''),
          'ok',
        );
      } else {
        await api.put(path, { enabled, days: n });
        toast('定期清理设置已保存', 'ok');
      }
      saved();
    } catch (e) {
      showError(e);
      setBusy(false);
    }
  };
  return (
    <Modal
      title="审计日志清理"
      onClose={() => {
        if (!busy) close();
      }}
    >
      <div className="row mb">
        <button
          type="button"
          role="switch"
          className={'switch ' + (enabled ? 'on' : '')}
          aria-label="定期清理"
          aria-checked={enabled}
          onClick={() => setEnabled(!enabled)}
          disabled={busy}
        >
          <span />
        </button>
        定期清理
      </div>
      <label htmlFor="audit-days">保留天数</label>
      <input
        id="audit-days"
        type="number"
        min={1}
        max={3650}
        value={days}
        disabled={busy}
        onChange={(e) => setDays(e.target.value)}
      />
      {!valid && (
        <p className="small" role="alert">
          请输入 1 至 3650 之间的整数。
        </p>
      )}
      <p className="small muted">
        开启后每小时检查一次。立即清理只执行一次，使用上方保留天数。每次最多清理 10,000 条，删除后无法恢复。
      </p>
      <div className="btn-row mt">
        <button className="btn primary" disabled={!valid || busy} onClick={() => submit(false)}>
          保存清理设置
        </button>
        <button className="btn" disabled={!valid || busy} onClick={() => submit(true)}>
          立即清理过期日志
        </button>
      </div>
    </Modal>
  );
}

function Browser() {
  const [filters, setFilters] = useState(empty);
  const [applied, setApplied] = useState(empty);
  const [cursors, setCursors] = useState<string[]>([]);
  const [id, setId] = useState('');
  const apply = (v: typeof empty) => {
    setApplied(v);
    setFilters(v);
    setCursors([]);
  };
  const params = new URLSearchParams({
    ...applied,
    page: '1',
    limit: '25',
    cursor: cursors.at(-1) || '',
  }).toString();
  return (
    <>
      <form
        className="toolbar mt"
        onSubmit={(e) => {
          e.preventDefault();
          apply(filters);
        }}
      >
        <div className="field wide">
          <label htmlFor="audit-action">动作类型（包含）</label>
          <input
            id="audit-action"
            value={filters.action}
            onChange={(e) => setFilters({ ...filters, action: e.target.value })}
            placeholder="如 qq. 或 telegram."
          />
        </div>
        <div className="field">
          <label htmlFor="audit-from">起始日期（UTC）</label>
          <input
            id="audit-from"
            type="date"
            value={filters.from}
            max={filters.to}
            onChange={(e) => setFilters({ ...filters, from: e.target.value })}
          />
        </div>
        <div className="field">
          <label htmlFor="audit-to">结束日期（UTC）</label>
          <input
            id="audit-to"
            type="date"
            value={filters.to}
            min={filters.from}
            onChange={(e) => setFilters({ ...filters, to: e.target.value })}
          />
        </div>
        <button className="btn primary" type="submit">
          筛选
        </button>
        <button className="btn" type="button" onClick={() => apply(empty)}>
          重置
        </button>
      </form>
      <Rows key={params} params={params} show={setId} cursors={cursors} update={setCursors} />
      {id && <Detail id={id} close={() => setId('')} />}
    </>
  );
}
function Rows({
  params,
  show,
  cursors,
  update,
}: {
  params: string;
  show: (id: string) => void;
  cursors: string[];
  update: (items: string[]) => void;
}) {
  const { data, loading, error, reload } = useLoad<Page>(() => api.get('/api/audit-logs?' + params));
  if (loading) return <Loading />;
  if (error || !data) return <ErrorBox msg={error} onRetry={reload} />;
  const next = data.next_cursor;
  return (
    <>
      {!data.items.length ? (
        <Empty text="暂无审计日志" />
      ) : (
        data.items.map((l) => (
          <button
            key={l.id}
            className="audit-row"
            onClick={() => show(l.id)}
          >
            <span className="a-time">{fmtTime(l.created_at)}</span>
            <span className="a-action">{l.action}</span>
            <span className="a-detail">{l.preview}</span>
          </button>
        ))
      )}
      <div className="row mt" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <span className="small muted">第 {cursors.length + 1} 页 · 每页 25 条</span>
        <div className="btn-row">
          <button className="btn sm" disabled={!cursors.length} onClick={() => update(cursors.slice(0, -1))}>
            上一页
          </button>
          <button className="btn sm" disabled={!next} onClick={() => next && update([...cursors, next])}>
            下一页
          </button>
        </div>
      </div>
    </>
  );
}
function Detail({ id, close }: { id: string; close: () => void }) {
  const { data, loading, error, reload } = useLoad<Entry & { actor_id: string | null; detail: unknown }>(() =>
    api.get('/api/audit-logs/' + id),
  );
  return (
    <Modal title="审计详情" onClose={close} wide>
      {loading ? (
        <Loading />
      ) : error || !data ? (
        <ErrorBox msg={error} onRetry={reload} />
      ) : (
        <>
          <dl className="kv mb">
            <dt>时间</dt>
            <dd>{fmtTime(data.created_at)}</dd>
            <dt>动作</dt>
            <dd className="mono">{data.action}</dd>
            <dt>操作者</dt>
            <dd className="mono">{data.actor_id || '系统'}</dd>
            <dt>记录 ID</dt>
            <dd className="mono">{data.id}</dd>
          </dl>
          <pre className="json">{JSON.stringify(data.detail ?? {}, null, 2)}</pre>
        </>
      )}
    </Modal>
  );
}
