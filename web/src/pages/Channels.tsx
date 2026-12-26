import React, { useEffect, useState } from 'react';
import { api, ApiError, showError, toast } from '../api';
import { useFallbackPoll, useRealtime } from '../realtime';
import { Badge, ConnBadge, Empty, ErrorBox, Loading, Modal, PageHead, RelTime, Switch, useLoad } from '../components/ui';
import { Icon, channelIcon } from '../components/icons';
import { normalizeLogo } from '../chat/shared';
import { emptyProxy, ProxyBadge, ProxyEditor, ProxyFields, proxyPayload, ProxyForm } from '../components/ProxyFields';
import { InstanceDetail } from './Qq';
import { TgChats } from './Telegram';

const KIND_LABEL: Record<string, string> = {
  qq: 'QQ · NTQQ 实例', telegram: 'TG · MTProto', discord: 'Discord Bot',
  reddit: 'Reddit', manual: '手动提交',
};
const needsVerify = (c: any) =>
  c.status === 'awaiting_verify' || ['awaiting_qr', 'needs_verify', 'awaiting_code', 'awaiting_password', 'qr_scanned'].includes(c.raw_state);

export default function Channels() {
  const { data, setData, loading, error, reload } = useLoad<any[]>(() => api.get('/api/channels'));
  const [createOpen, setCreateOpen] = useState(false);
  const [drawerId, setDrawerId] = useState<string | null>(null);
  const setDrawer = (c: any) => setDrawerId(c?.channel_id ?? null);
  // socket 增量更新：原地合并单张卡片，稳定排序（created_at）不重排跳动
  useRealtime('channel.updated', (p: any) => {
    const ch = p.channel; if (!ch) return;
    setData((prev: any) => {
      const list = prev ? [...prev] : [];
      const i = list.findIndex((x: any) => x.channel_id === ch.channel_id);
      if (i >= 0) {
        // Counter-only updates omit the logo. An explicit empty value clears it.
        list[i] = ch.kind === 'webchat' && !('logo' in ch) ? { ...ch, logo: list[i].logo } : ch;
      } else list.push(ch);
      list.sort((a: any, b: any) => String(a.created_at).localeCompare(String(b.created_at)));
      return list;
    });
  });
  useRealtime('channel.removed', (p: any) =>
    setData((prev: any) => (prev || []).filter((x: any) => x.channel_id !== p.channel_id)));
  useRealtime('reconnected', reload); // 重连后全量对账一次
  useFallbackPoll(reload, 30000); // socket 不通时低频兜底
  const drawer = drawerId ? (data || []).find((c: any) => c.channel_id === drawerId) : null;
  const verifyCount = (data || []).filter(needsVerify).length;
  const down = (data || []).filter((c: any) => ['offline', 'error', 'degraded'].includes(c.status));
  return (
    <div>
      <PageHead title="渠道端" desc="统一管理接入账号与白名单 · QQ、Telegram 默认只读监听">
        <button className="btn" onClick={reload}><Icon name="refresh" size={15}/> 刷新</button>
        <button className="btn primary" onClick={() => setCreateOpen(true)}><Icon name="plus" size={15}/> 新增渠道</button>
      </PageHead>
      {verifyCount > 0 && <div className="alert warn"><Icon name="alert"/> {verifyCount} 个渠道需要重新扫码/验证码验证，点卡片上的「去验证」处理，避免漏线索。</div>}
      {down.length > 0 && <div className="alert err"><Icon name="alert"/> {down.length} 个渠道掉线/异常：{down.map((c: any) => c.name).join('、')}。请在下方卡片查看状态与错误信息，必要时重启或重新验证登录。</div>}
      {loading ? <div className="card"><Loading /></div>
        : error ? <div className="card"><ErrorBox msg={error} onRetry={reload} /></div>
        : !data?.length ? <div className="card"><Empty text="暂无渠道实例" hint="点「新增渠道」接入在线客服 / QQ / TG / Discord / Reddit" /></div>
        : <div className="channel-grid">
            {data.map(c => <ChannelCard key={c.channel_id} c={c} reload={reload} open={setDrawer} />)}
          </div>}
      {createOpen && <CreateModal onClose={() => setCreateOpen(false)} reload={reload} open={setDrawer} />}
      {drawer && <ChannelDrawer c={drawer} onClose={() => setDrawerId(null)} reload={reload} />}
    </div>
  );
}

function WebchatIcon({ logo }: { logo?: string | null }) {
  const [failed, setFailed] = useState(false);
  const src = React.useMemo(() => normalizeLogo(logo || ''), [logo]);
  useEffect(() => setFailed(false), [src]);
  if (!failed && /^(https:\/\/|data:image\/(webp|png|jpe?g|gif);base64,)/i.test(src)) {
    return <img className="channel-ico site-logo" src={src} alt="" referrerPolicy="no-referrer"
      onError={() => setFailed(true)} />;
  }
  return <div className="channel-ico webchat"><Icon name="chat" size={22}/></div>;
}

function ChannelCard({ c, reload, open }: { c: any; reload: () => void; open: (c: any) => void }) {
  if(c.kind==='webchat')return <div className={'channel-card st-'+c.status}>
    <div className="channel-head">
      <WebchatIcon logo={c.logo} />
      <div className="grow" style={{ minWidth: 0 }}>
        <div className="channel-name">{c.name}</div>
        <div className="channel-sub">Web 在线客服</div>
      </div>
      <Badge tone={c.status==='online'?'green':'gray'}>{c.status==='online'?'服务中':'已停用'}</Badge>
    </div>
    <div className="channel-meta"><span>在线客服 <b>{c.online}</b></span><span>待接待 <b>{c.waiting}</b></span><span>今日咨询 <b>{c.today}</b></span><span>今日线索 <b>{c.leads_today}</b></span></div>
    <div className="channel-actions"><a href={'#/desk?site='+c.channel_id} className="btn sm primary">接待</a><a className="btn sm" href={'#/sites?site='+c.channel_id}>站点设置</a><button className="btn sm" onClick={()=>{if(confirm('解除渠道绑定？客服继续运行，保留会话和线索。'))api.post('/api/webchat/sites',{id:c.channel_id,bound:false}).then(reload).catch(showError)}}>解绑</button></div>
  </div>
  const act = async (fn: () => Promise<any>, ok: string) => {
    try { const r = await fn(); toast(r?.message || ok, 'ok'); reload(); } catch (e) { showError(e); }
  };
  return (
    <div className={`channel-card st-${c.status}`}>
      <div className="channel-head">
        <div className={`channel-ico ${c.kind in KIND_LABEL ? c.kind : 'other'}`}><Icon name={channelIcon(c.kind)} size={22}/></div>
        <div className="grow" style={{ minWidth: 0 }}>
          <div className="channel-name">{c.name}</div>
          <div className="channel-sub">{KIND_LABEL[c.kind] || c.kind} · Tier {c.tier}</div>
        </div>
        <ConnBadge s={c.raw_state || c.status} />
      </div>
      {needsVerify(c) && <div className="verify-banner"><Icon name="alert" size={15}/>
        <span className="grow">需重新验证登录</span>
        <button className="btn sm primary" onClick={() => open(c)}>去验证</button></div>}
      <div className="channel-meta">
        <span>账号 <b>{c.account_label || '—'}</b></span>
        <span>今日线索 <b>{c.leads_today ?? 0}</b></span>
        <span>监听群 <b>{c.communities_enabled ?? 0}/{c.communities_total ?? 0}</b></span>
        <span>心跳 <b><RelTime v={c.last_heartbeat_at} /></b></span>
        <span>最近消息 <b><RelTime v={c.last_message_at} /></b></span>
        <span><ProxyBadge proxy={c.proxy} /></span>
        {c.kind === 'qq' && c.anti_detect && <span title="o3HookMode=1、反检测 bypass 全部开启、packetBackend=auto；随实例创建/重启写入 NapCat 配置，存量实例点「重启」后生效，可在 NapCat WebUI 系统配置核对">
          <Badge tone="green">o3Hook · 反检测 已开启</Badge></span>}
      </div>
      {c.last_error && <div className="small" style={{ color: '#b91c1c', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={c.last_error}>{c.last_error}</div>}
      <div className="channel-actions">
        {['qq','telegram'].includes(c.kind) && c.raw_state!=='archived' && <a className="btn sm" href={'#/dialogs?source='+c.source_id}>进入会话</a>}
        <button className="btn sm primary" onClick={() => open(c)}>
          {c.kind === 'qq' ? '登录 / 白名单' : c.kind === 'telegram' ? '验证 / 白名单' : '配置 / 白名单'}</button>
        {c.kind === 'qq' && c.raw_state !== 'archived' && <>
          <button className="btn sm" onClick={() => act(() => api.post(`/api/qq/instances/${c.channel_id}/restart`), '已请求重启')}>重启</button>
          <button className="btn sm" onClick={() => confirm('归档该实例？停止容器，登录卷保留；归档后可彻底删除。') &&
            act(() => api.del(`/api/qq/instances/${c.channel_id}`), '已归档')}>归档</button>
        </>}
        {c.kind === 'qq' && c.raw_state === 'archived' &&
          <button className="btn sm danger" onClick={() => confirm('彻底删除该已归档实例？容器、登录卷、实例与白名单记录将删除，线索保留。此操作不可恢复。') &&
            act(() => api.del(`/api/qq/instances/${c.channel_id}/purge`), '已彻底删除')}>彻底删除</button>}
        {c.kind === 'telegram' && <>
          <button className="btn sm" onClick={() => act(() => api.post(`/api/telegram/sessions/${c.channel_id}/reconnect`), '已请求重连')}>重连</button>
          <button className="btn sm" onClick={() => confirm('销毁该 TG 会话？记录与登录态彻底删除，线索保留。') &&
            act(() => api.del(`/api/telegram/sessions/${c.channel_id}`), '会话已销毁')}>销毁</button>
        </>}
        {!['qq', 'telegram'].includes(c.kind) && c.source_id &&
          <button className="btn sm" onClick={() => confirm(`删除渠道「${c.name}」？`) &&
            act(() => api.del(`/api/sources/${c.source_id}`), '已删除')}>删除</button>}
      </div>
    </div>
  );
}

function ChannelDrawer({ c, onClose, reload }: { c: any; onClose: () => void; reload: () => void }) {
  useEffect(() => {
    const fn = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', fn);
    return () => window.removeEventListener('keydown', fn);
  }, [onClose]);
  return (<>
    <div className="drawer-mask" onClick={onClose} />
    <aside className="drawer">
      <div className="drawer-head">
        <div className="row">
          <div className={`channel-ico ${c.kind in KIND_LABEL ? c.kind : 'other'}`}><Icon name={channelIcon(c.kind)} size={22}/></div>
          <div><h2>{c.name}</h2><div className="muted small">{KIND_LABEL[c.kind] || c.kind} · <ConnBadge s={c.raw_state || c.status} /></div></div>
        </div>
        <button className="btn sm" onClick={onClose}><Icon name="x" size={15}/> 关闭</button>
      </div>
      {c.source_id && c.kind !== 'manual' &&
        <div className="section"><ProxyEditor sourceId={c.source_id} kind={c.kind} proxy={c.proxy} onChanged={reload} /></div>}
      {c.kind === 'qq' && <div className="section"><InstanceDetail id={c.channel_id} onStateChange={reload} /></div>}
      {c.kind === 'telegram' && <>
        <TgVerify key={c.channel_id} c={c} reload={reload} />
        <div className="section"><TgChats id={c.channel_id} /></div>
      </>}
      {!['qq', 'telegram'].includes(c.kind) && c.source_id && <SourceCommunities sourceId={c.source_id} />}
    </aside>
  </>);
}

const fmtCountdown = (secs: number) => {
  const s = Math.max(0, Math.ceil(secs));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), ss = s % 60;
  const mm = h > 0 ? String(m).padStart(2, '0') : String(m);
  return `${h > 0 ? `${h}:` : ''}${mm}:${String(ss).padStart(2, '0')}`;
};

function TgVerify({ c, reload }: { c: any; reload: () => void }) {
  const [busy, setBusy] = useState(false);
  const [showPw, setShowPw] = useState(false);
  // Flood countdown: seeded from the channel view (persisted server
  // side) and from FLOOD_WAIT error responses; ticks locally.
  const [floodUntil, setFloodUntil] = useState(0);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const secs = c.flood_wait_remaining_secs;
    if (typeof secs === 'number' && secs > 0) setFloodUntil(Date.now() + secs * 1000);
  }, [c.flood_wait_remaining_secs, c.flood_wait_until]);
  const floodLeft = Math.max(0, Math.ceil((floodUntil - now) / 1000));
  useEffect(() => {
    if (floodLeft <= 0) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [floodLeft > 0]);
  if (!['awaiting_code', 'awaiting_password'].includes(c.raw_state)) return null;
  const flooding = floodLeft > 0;
  const passwordOnly = c.raw_state === 'awaiting_password';
  const submit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (busy || flooding) return;
    // Autofill can replace or clear a field without firing a React change event.
    const fields = new FormData(event.currentTarget);
    const code = String(fields.get('si-channels-1') ?? '').trim();
    const password = String(fields.get('si-tg-2fa') ?? '');
    if (!passwordOnly && !code) return toast('请填写验证码', 'err');
    setBusy(true);
    try {
      const r = await api.post(`/api/telegram/sessions/${c.channel_id}/verify`,
        { code, ...(password ? { password } : {}) });
      toast(r.state === 'awaiting_password' ? '验证码已通过，请填写 2FA 密码' : 'TG 会话已上线', 'ok');
    } catch (e) {
      if (e instanceof ApiError && e.code === 'FLOOD_WAIT' && e.retryAfterSecs)
        setFloodUntil(Date.now() + e.retryAfterSecs * 1000);
      showError(e);
    } finally {
      setBusy(false);
      reload();
    }
  };
  return (
    <div className="section"><h4>验证码登录</h4>
      {flooding
        ? <div className="alert warn">TG 限流中（FLOOD_WAIT），请等待 <b>{fmtCountdown(floodLeft)}</b> 后再验证。期间反复点击只会延长限流，按钮已禁用。</div>
        : <div className="alert info">{passwordOnly
          ? <>验证码已通过，请输入两步验证（2FA）密码{c.password_hint ? <>（密码提示：<b>{c.password_hint}</b>）</> : null}。只需填密码，不要再填验证码。</>
          : '请输入 TG 收到的验证码；开启两步验证的账号建议验证码与 2FA 密码一次填齐提交，一次完成登录。验证码与密码不落库。'}</div>}
      <form className="toolbar" style={{ marginBottom: 0 }} method="post" onSubmit={submit}>
        {!passwordOnly &&
          <div className="field"><label>验证码</label><input name="si-channels-1" autoComplete="one-time-code" required disabled={busy || flooding} /></div>}
        <div className="field wide"><label>{passwordOnly ? '2FA 密码' : '2FA 密码（可选）'}</label>
          <input type={showPw ? 'text' : 'password'} autoComplete="new-password" name="si-tg-2fa" data-lpignore="true" data-1p-ignore="true" required={passwordOnly} disabled={busy || flooding} />
          <button type="button" className="btn small" onClick={() => setShowPw(!showPw)}>{showPw ? '隐藏' : '显示'}密码</button></div>
        <button type="submit" className="btn primary" disabled={busy || flooding}>{busy ? '验证中…' : flooding ? `限流等待 ${fmtCountdown(floodLeft)}` : '验证并上线'}</button>
      </form>
    </div>
  );
}

function SourceCommunities({ sourceId }: { sourceId: string }) {
  const { data, loading, error, reload } = useLoad<any[]>(() => api.get(`/api/sources/${sourceId}/communities`), [sourceId]);
  const [extId, setExtId] = useState(''); const [name, setName] = useState('');
  return (
    <div className="section"><h4>群 / 社区白名单</h4>
      <div className="small muted mb">只有开启开关的群才会被监听（默认关闭）。</div>
      {loading ? <Loading /> : error ? <ErrorBox msg={error} onRetry={reload} />
        : !data?.length ? <Empty text="暂无群/社区" hint="在下方手动登记" />
        : data.map(cm => (
          <div key={cm.id} className="row" style={{ padding: '8px 0', borderBottom: '1px solid #e2e8f0' }}>
            <Switch checked={!!cm.enabled} onChange={async v => {
              try { await api.put(`/api/communities/${cm.id}`, { enabled: v }); reload(); } catch (e) { showError(e); }
            }} />
            <div className="grow"><b>{cm.name}</b> <span className="muted small mono">{cm.external_id}</span></div>
            <Badge tone={cm.enabled ? 'green' : 'gray'}>{cm.enabled ? '监听中' : '未启用'}</Badge>
          </div>))}
      <div className="toolbar mt" style={{ marginBottom: 0 }}>
        <div className="field"><label>外部 ID</label><input name="si-channels-2" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={extId} onChange={e => setExtId(e.target.value)} /></div>
        <div className="field wide"><label>名称</label><input name="si-channels-3" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={name} onChange={e => setName(e.target.value)} /></div>
        <button className="btn" disabled={!extId.trim()} onClick={async () => {
          try {
            await api.post(`/api/sources/${sourceId}/communities`,
              { external_id: extId.trim(), name: name.trim() || extId.trim() });
            toast('已登记（默认未启用）', 'ok'); setExtId(''); setName(''); reload();
          } catch (e) { showError(e); }
        }}>登记群</button>
      </div>
    </div>
  );
}

function CreateModal({ onClose, reload, open }: { onClose: () => void; reload: () => void; open: (c: any) => void }) {
  const [kind, setKind] = useState('qq'); const [name, setName] = useState('');
  const [phone, setPhone] = useState(''); const [riskAck, setRiskAck] = useState(false);
  const [guildId, setGuildId] = useState(''); const [botToken, setBotToken] = useState('');
  const [subreddit, setSubreddit] = useState(''); const [busy, setBusy] = useState(false);
  const [proxy, setProxy] = useState<ProxyForm>(emptyProxy());
  const tier2 = kind === 'qq' || kind === 'telegram';
  const create = async () => {
    if (tier2 && !riskAck) return toast('个人账号接入必须勾选风险确认', 'err');
    setBusy(true);
    try {
      const p = kind === 'manual' ? undefined : proxyPayload(proxy);
      let r: any;
      if (kind === 'qq') r = await api.post('/api/qq/instances', { ...(name.trim() ? { name: name.trim() } : {}), ...(p ? { proxy: p } : {}) });
      else if (kind === 'telegram') {
        if (!phone.trim()) return toast('请填写手机号（含国家码）', 'err');
        r = await api.post('/api/telegram/sessions', { phone: phone.trim(), risk_ack: true, ...(p ? { proxy: p } : {}) });
      } else if (kind === 'discord') r = await api.post('/api/discord/connect',
        { guild_id: guildId.trim() || undefined, bot_token: botToken || undefined, ...(p ? { proxy: p } : {}) });
      else if (kind === 'reddit') r = await api.post('/api/reddit/connect',
        { subreddit: subreddit.trim(), ...(p ? { proxy: p } : {}) });
      else r = await api.post('/api/sources', { kind, name: name.trim() || '手动提交', risk_ack: false });
      toast('渠道已创建', 'ok'); onClose(); reload();
      if (kind === 'qq' || kind === 'telegram') {
        const list = await api.get('/api/channels');
        const c = (list || []).find((x: any) => x.channel_id === r.id);
        if (c) open(c);
      }
    } catch (e) { showError(e); } finally { setBusy(false); }
  };
  return (
    <Modal title="新增渠道" onClose={onClose} wide>
      <div className="row mb">
        <a className="btn" href="#/sites?bind=1"><Icon name="chat"/> Web 在线客服</a>
        {Object.entries(KIND_LABEL).map(([k, label]) => (
          <button key={k} className={`btn ${kind === k ? 'primary' : ''}`} onClick={() => { setKind(k); setRiskAck(false); }}>
            <Icon name={channelIcon(k)} size={16}/> {label.split(' ·')[0]}</button>
        ))}
      </div>
      {kind === 'qq' && <div className="field"><label>实例名称（可选）</label>
        <input name="si-channels-4" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如：QQ 小号 1" value={name} onChange={e => setName(e.target.value)} /></div>}
      {kind === 'telegram' && <div className="field"><label>手机号（含国家码）</label>
        <input name="si-channels-5" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="+8613800000000" value={phone} onChange={e => setPhone(e.target.value)} /></div>}
      {kind === 'discord' && <div className="grid2">
        <div><label>Guild ID</label><input name="si-channels-6" autoComplete="off" data-lpignore="true" data-1p-ignore="true" value={guildId} onChange={e => setGuildId(e.target.value)} /></div>
        <div><label>Bot Token（不回显）</label><input name="si-channels-7" autoComplete="new-password" data-lpignore="true" data-1p-ignore="true" type="password" value={botToken} onChange={e => setBotToken(e.target.value)} /></div>
      </div>}
      {kind === 'reddit' && <div className="field"><label>Subreddit</label>
        <input name="si-channels-8" autoComplete="off" data-lpignore="true" data-1p-ignore="true" placeholder="如 crossborder" value={subreddit} onChange={e => setSubreddit(e.target.value)} /></div>}
      {kind === 'manual' && <div className="alert info">手动提交渠道：在线索收件箱点「手动提交」粘贴文本评分入库，无需登录。</div>}
      {kind !== 'manual' && <ProxyFields value={proxy} onChange={setProxy} kind={kind} />}
      {tier2 && <div className="alert warn mt">
        个人账号接入存在违反平台服务条款、账号被限制或封禁的风险。默认只读监听已启用的群。私聊接入、发送与 AI 接待需在「渠道会话」中分别授权。
        <label className="check-line mt"><input name="si-channels-9" autoComplete="off" data-lpignore="true" data-1p-ignore="true" type="checkbox" checked={riskAck} onChange={e => setRiskAck(e.target.checked)} />
          <span>我已知晓风险并确认已获授权</span></label>
      </div>}
      <div className="btn-row mt">
        <button className="btn primary" disabled={busy} onClick={create}>
          {busy ? '创建中…' : kind === 'qq' ? '创建并扫码登录' : kind === 'telegram' ? '发送验证码' : '创建'}</button>
        <button className="btn" onClick={onClose}>取消</button>
      </div>
    </Modal>
  );
}
