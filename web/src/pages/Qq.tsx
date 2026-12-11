import React, { useEffect, useRef, useState } from 'react';
import { api, copyText, showError, toast } from '../api';
import { useFallbackPoll, useRealtime } from '../realtime';
import { Badge, ConnBadge, Empty, ErrorBox, Loading, PageHead, RelTime, useLoad } from '../components/ui';
import { emptyProxy, ProxyBadge, ProxyEditor, ProxyFields, proxyPayload, ProxyForm } from '../components/ProxyFields';
import { Whitelist } from '../components/Whitelist';

export default function Qq() {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get('/api/qq/instances'));
  const [name, setName] = useState(''); const [busy, setBusy] = useState(false);
  const [created, setCreated] = useState<any>(null);
  const [selId, setSelId] = useState<string | null>(null);
  const [proxy, setProxy] = useState<ProxyForm>(emptyProxy());

  const create = async () => {
    setBusy(true);
    try {
      const p = proxyPayload(proxy);
      const r = await api.post('/api/qq/instances',
        { ...(name.trim() ? { name: name.trim() } : {}), ...(p ? { proxy: p } : {}) });
      setCreated(r); setSelId(r.id); setName(''); setProxy(emptyProxy());
      toast('QQ 实例已创建，请扫码登录', 'ok'); reload();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  return (
    <div>
      <PageHead title="QQ 实例" desc="模式 B 平台托管 · 只读监听白名单群与 QQ 频道子频道 · 不自动发消息">
        <button className="btn" onClick={reload}>刷新</button>
      </PageHead>
      <div className="alert warn">账号风险提示：QQ 个人账号接入存在被限制/封禁风险。系统仅只读监听你勾选的白名单群/频道子频道，发送类操作被服务端硬拦截。建议使用小号并控制监听群数量。</div>
      <div className="card mb"><h3>创建实例</h3>
        <div className="toolbar" style={{ marginBottom: 0 }}>
          <div className="field wide"><label>实例名称（可选）</label>
            <input name="si-qq-1" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如：QQ 小号 1" value={name} onChange={e => setName(e.target.value)} /></div>
          <button className="btn primary" disabled={busy} onClick={create}>{busy ? '创建中…' : '创建并扫码登录'}</button>
        </div>
        <ProxyFields value={proxy} onChange={setProxy} kind="qq" />
        {created?.onebot_token && <div className="alert info mt" style={{ marginBottom: 0 }}>
          OneBot Token（仅显示一次，请妥善保存）：<span className="mono">{created.onebot_token}</span>
          <button className="btn sm" style={{ marginLeft: 10 }} onClick={() => copyText(created.onebot_token, 'Token 已复制')}>复制</button>
        </div>}
      </div>

      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : !data?.length ? <div className="card"><Empty text="暂无 QQ 实例" hint="创建后扫码登录，再勾选要监听的群/频道白名单" /></div>
        : data.map(inst => (
          <div key={inst.id} className="card mb">
            <div className="row" style={{ justifyContent: 'space-between' }}>
              <div className="row"><b>{inst.name || 'QQ 实例'}</b><ConnBadge s={inst.state} />
                {inst.qq_uin && <Badge tone="outline">QQ {inst.qq_uin}</Badge>}
                <ProxyBadge proxy={inst.proxy} />
                <span className="muted small">心跳 <RelTime v={inst.last_heartbeat_at} /></span></div>
              <div className="btn-row">
                <button className="btn sm" onClick={() => setSelId(selId === inst.id ? null : inst.id)}>{selId === inst.id ? '收起' : '登录 / 白名单'}</button>
                {inst.state !== 'archived' && <>
                  <button className="btn sm" onClick={async () => {
                    try { await api.post(`/api/qq/instances/${inst.id}/restart`); toast('已请求重启', 'ok'); reload(); } catch (e) { showError(e); }
                  }}>重启</button>
                  <button className="btn sm" onClick={async () => {
                    if (!confirm('归档该实例？将停止容器并归档，登录卷保留；归档后可彻底删除。')) return;
                    try { await api.del(`/api/qq/instances/${inst.id}`); toast('已归档', 'ok'); if (selId === inst.id) setSelId(null); reload(); } catch (e) { showError(e); }
                  }}>归档</button>
                </>}
                {inst.state === 'archived' &&
                  <button className="btn sm danger" onClick={async () => {
                    if (!confirm('彻底删除该已归档实例？\n\n将删除：NapCat 容器、登录卷（QQ 登录态/配置）、实例记录、群白名单记录。\n已产生的线索保留（仅解除与该账号的关联）。\n此操作不可恢复。')) return;
                    try {
                      const r = await api.del(`/api/qq/instances/${inst.id}/purge`);
                      toast(`已彻底删除（群记录 ${r.communities_deleted ?? 0} 个，保留线索 ${r.leads_kept_unlinked ?? 0} 条）`, 'ok');
                      if (selId === inst.id) setSelId(null); reload();
                    } catch (e) { showError(e); }
                  }}>彻底删除</button>}
              </div>
            </div>
            <div className="small muted mono mt">{inst.id}</div>
            <ProxyEditor sourceId={inst.source_id} kind="qq" proxy={inst.proxy} onChanged={reload} />
            {selId === inst.id && <InstanceDetail id={inst.id} onStateChange={reload} />}
          </div>
        ))}
    </div>
  );
}

export function InstanceDetail({ id, onStateChange }: { id: string; onStateChange: () => void }) {
  const [inst, setInst] = useState<any>(null); const [qr, setQr] = useState<any>(null);
  const [groups, setGroups] = useState<any[]>([]); const [gLoading, setGLoading] = useState(false);
  const [guildNote, setGuildNote] = useState('');
  const [busy, setBusy] = useState('');

  const poll = async () => {
    try {
      const d = await api.get(`/api/qq/instances/${id}`); setInst(d);
      if (['awaiting_qr', 'provisioning', 'qr_scanned', 'needs_verify'].includes(d.state)
          && !d.qr_payload) {
        try { setQr(await api.get(`/api/qq/instances/${id}/login-qrcode`)); } catch { /* 二维码未就绪 */ }
      }
      if (d.state === 'online') onStateChange();
    } catch { /* 静默，下次事件/兜底重试 */ }
  };
  useEffect(() => { poll(); /* eslint-disable-next-line */ }, [id]);
  // QR/状态变化走 socket 推送（qq.instance 带完整 instance 视图含 qr_payload）
  useRealtime('qq.instance', (p: any) => {
    const d = p.instance;
    if (!d || d.id !== id) return;
    setInst((prev: any) => ({ ...(prev || {}), ...d }));
    if (d.state === 'online') onStateChange();
  });
  useRealtime('reconnected', poll);
  useFallbackPoll(poll, 10000); // socket 不通时兜底（QR 场景稍密）

  const gLoadingRef = useRef(false);
  const loadGroups = async () => {
    if (gLoadingRef.current) return; // 防重复：同步等待期间不并发请求
    gLoadingRef.current = true; setGLoading(true);
    try {
      const r = await api.get(`/api/qq/instances/${id}/groups`);
      setGroups(Array.isArray(r) ? r : (r.groups ?? []));
      setGuildNote(r?.guild_note ?? '');
      if (r?.sync_timeout) toast('同步超时，显示的是上次列表，可重试', 'err');
    } catch (e) { showError(e); } finally { gLoadingRef.current = false; setGLoading(false); }
  };
  useEffect(() => { if (inst?.state === 'online' && groups.length === 0) loadGroups(); /* eslint-disable-next-line */ }, [inst?.state]);

  const saveGroups = async () => {
    setBusy('save');
    try {
      const r = await api.put(`/api/qq/instances/${id}/groups`, { groups: groups.map(g => ({ external_id: g.external_id, name: g.name, enabled: !!g.enabled })) });
      if (Array.isArray(r?.groups)) setGroups(r.groups);
      toast(`白名单已保存（监听 ${groups.filter(g => g.enabled).length} 个群/子频道）`, 'ok');
    } catch (e) { showError(e); } finally { setBusy(''); }
  };

  const mockLogin = async () => {
    setBusy('mock');
    try { await api.post(`/api/qq/instances/${id}/mock-login`); toast('模拟扫码登录成功（mock）', 'ok'); await poll(); onStateChange(); }
    catch (e) { showError(e); } finally { setBusy(''); }
  };

  const state = inst?.state;
  return (
    <div className="mt" style={{ borderTop: '1px solid #e2e8f0', paddingTop: 16 }}>
      <div className="grid2">
        <div>
          <h3 style={{ marginTop: 0 }}>扫码登录</h3>
          <div className="row mb"><span className="muted small">当前状态</span><ConnBadge s={state} />
            {inst?.qr_expires_at && <span className="muted small">二维码过期 <RelTime v={inst.qr_expires_at} /></span>}</div>
          {inst?.anti_detect && <div className="row mb">
            <Badge tone="green">o3Hook · 反检测 已开启</Badge>
            <span className="muted small">o3HookMode=1、bypass 全部开启、packetBackend=auto；随创建/重启写入，存量实例重启后生效</span>
          </div>}
          {state === 'online' ? <div className="alert info">已在线{inst.qq_uin ? `（QQ ${inst.qq_uin}）` : ''}，可勾选右侧群/频道白名单开始监听。</div>
            : (
              <>
                <div className="qr-box">
                  {(qr?.qr_payload || inst?.qr_payload)?.startsWith('data:image')
                    ? <img src={qr?.qr_payload || inst.qr_payload} alt="QQ 登录二维码"
                        style={{ width: 220, height: 220, background: '#fff', padding: 8, borderRadius: 8 }} />
                    : (qr?.qr_payload || inst?.qr_payload)?.startsWith('http')
                      ? <div className="small">二维码链接：<a href={qr?.qr_payload || inst.qr_payload} target="_blank" rel="noreferrer">打开后用手机 QQ 扫码</a></div>
                      : <div className="qr-grid">{Array.from({ length: 81 }).map((_, i) => (
                          <i key={i} className={((i * 37 + (qr?.qr_payload?.length || 7) * 13) % 5) < 2 ? 'on' : ''} />))}</div>}
                  <div className="small">{state === 'qr_scanned' ? '已扫码，请在手机上确认' : state === 'needs_verify' ? '需要安全验证，请在手机上完成' : '请用手机 QQ 扫码登录'}</div>
                </div>
                {inst?.last_error && <div className="alert warn mt">实例错误：{inst.last_error}</div>}
                {!(qr?.qr_payload || inst?.qr_payload) &&
                  <div className="small muted mt">等待二维码生成…（NapCat 容器启动后自动出现，状态实时推送；超过 5 分钟未扫码实例将过期归档，需重新创建）</div>}
                {inst?.driver === 'mock' && <>
                  <div className="alert warn mt">Mock / 演示环境提示：后端 mock 驱动时无需真实扫码，点击下方按钮模拟登录。</div>
                  <button className="btn primary" disabled={busy === 'mock'} onClick={mockLogin}>
                    {busy === 'mock' ? '模拟中…' : '模拟扫码登录（mock）'}</button>
                </>}
              </>
            )}
        </div>
        <div>
          <div className="row" style={{ justifyContent: 'space-between' }}>
            <h3 style={{ marginTop: 0 }}>群 / 频道白名单</h3>
            <button className="btn sm" disabled={gLoading} onClick={loadGroups}>{gLoading ? '同步中…' : '同步群/频道列表'}</button>
          </div>
          {gLoading && groups.length === 0 ? <Loading text="向实例请求群/频道列表…" />
            : groups.length === 0 ? <>
                <div className="small muted mb">新群/子频道默认关闭：打开开关并保存后才监听，未启用的消息直接丢弃。</div>
                <Empty text="暂无群/频道列表" hint={state === 'online' ? '点击「同步群/频道列表」' : '登录在线后可同步列表'} />
              </>
            : <>
                {guildNote && <div className="alert warn mb">{guildNote}</div>}
                <Whitelist items={groups} onChange={setGroups} noun="群/子频道" />
                <button className="btn primary mt" disabled={busy === 'save'} onClick={saveGroups}>
                  {busy === 'save' ? '保存中…' : `保存白名单（已选 ${groups.filter(g => g.enabled).length}/共 ${groups.length}）`}</button>
              </>}
        </div>
      </div>
    </div>
  );
}
