import React, { useCallback, useEffect, useState } from 'react';
import { api, getToken, registerToast, registerUnauthorized, setToken, showError, toast } from './api';
import { Badge, Loading } from './components/ui';
import { Desk, Sites, Library, Quick, Report } from './chat/Admin';
import Inbox from './pages/Inbox';
import Channels from './pages/Channels';
import Dialogs from './chat/Dialogs';
import { Icon } from './components/icons';
import Keywords from './pages/Keywords';
import Offer from './pages/Offer';
import Roi from './pages/Roi';
import Billing from './pages/Billing';
import Settings from './pages/Settings';
import { connectRealtime, disconnectRealtime, useFallbackPoll, useRealtime, useRealtimeConnected } from './realtime';

const NAV: { group: string; items: { path: string; label: string; icon: string }[] }[] = [
  { group: '线索', items: [
    { path: 'inbox', label: '线索收件箱', icon: 'inbox' },
    { path: 'roi', label: 'ROI 看板', icon: 'chart' },
  ]},
  { group: '在线客服', items: [
    { path: 'desk', label:'接待工作台',icon:'chat' },
    { path: 'sites', label:'站点管理',icon:'gear' },
    { path: 'knowledge', label:'知识库',icon:'offer' },
    { path: 'quick', label:'快捷回复',icon:'spark' },
    { path: 'chat-stats', label:'客服统计',icon:'chart' },
  ]},
  { group: '渠道', items: [
    { path: 'channels', label: '渠道端', icon: 'channels' },
    { path: 'dialogs', label: '渠道会话', icon: 'chat' },
  ]},
  { group: '配置', items: [
    { path: 'keywords', label: '关键词包', icon: 'key' },
    { path: 'offer', label: 'Offer Profile', icon: 'offer' },
    { path: 'billing', label: '套餐计费', icon: 'wallet' },
    { path: 'settings', label: '设置', icon: 'gear' },
  ]},
];
const PAGES: Record<string, React.ComponentType> = {
  desk:Desk,sites:Sites,knowledge:Library,quick:Quick,'chat-stats':Report,
  inbox: Inbox, roi: Roi, channels: Channels, dialogs: Dialogs,
  keywords: Keywords, offer: Offer,
  billing: Billing, settings: Settings,
  // legacy hashes land on the unified channel wall
  manual: Inbox, sources: Channels, qq: Channels, telegram: Channels, health: Channels,
};

const params = new URLSearchParams(window.location.search);
const EMBED = params.get('embed') === 'erp';

function useHashRoute() {
  const read = () => window.location.hash.replace(/^#\/?/, '').split('?')[0] || 'inbox';
  const [route, setRoute] = useState(read);
  useEffect(() => {
    const fn = () => setRoute(read());
    window.addEventListener('hashchange', fn);
    return () => window.removeEventListener('hashchange', fn);
  }, []);
  return route;
}

export default function App() {
  const route = useHashRoute();
  const [me, setMe] = useState<any>(null);
  const [booting, setBooting] = useState(true);
  const [sys, setSys] = useState<any>(null);
  const [toasts, setToasts] = useState<{ id: number; msg: string; kind: string }[]>([]);
  const [menuOpen, setMenuOpen] = useState(false);

  useEffect(() => {
    registerToast((msg, kind = 'info') => {
      const id = Date.now() + Math.random();
      setToasts(t => [...t, { id, msg, kind }]);
      setTimeout(() => setToasts(t => t.filter(x => x.id !== id)), 4200);
    });
    registerUnauthorized(() => { setMe(null); toast('登录已过期，请重新登录', 'err'); });
  }, []);

  const loadMe = useCallback(async () => {
    if (!getToken()) { setMe(null); setBooting(false); return; }
    try { setMe(await api.get('/api/me')); }
    catch { setToken(null); setMe(null); }
    finally { setBooting(false); }
  }, []);

  // ERP ticket 自动登录：?ticket=xxx -> exchange 换 token
  useEffect(() => {
    (async () => {
      const ticket = params.get('ticket');
      if (ticket) {
        try {
          const r = await api.post('/api/integration/erp/ticket/exchange', { ticket });
          if (r.token) setToken(r.token);
          // 清除 URL 中的 ticket，避免刷新重复兑换（单次使用）
          const url = new URL(window.location.href);
          url.searchParams.delete('ticket');
          window.history.replaceState(null, '', url.toString());
        } catch (e) { showError(e); }
      }
      await loadMe();
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // socket.io realtime: connect once logged in; server pushes
  // notify/system.status/channel/lead events. REST only for initial
  // load + one reconcile after reconnect.
  useEffect(() => {
    if (!me) return;
    connectRealtime();
    api.get('/api/system/status').then(setSys).catch(() => setSys(null));
  }, [me]);
  useRealtime('notify', (p: any) => toast(p.msg, p.kind || 'info'));
  useRealtime('system.status', (p: any) => setSys((s: any) => ({ ...(s || {}), ...p })));
  useRealtime('reconnected', () => {
    api.get('/api/system/status').then(setSys).catch(() => {});
  });
  // socket down (e.g. nginx websocket not configured): low-freq poll
  useFallbackPoll(() => {
    if (me) api.get('/api/system/status').then(setSys).catch(() => {});
  }, 60000);
  useRealtime('chat.updated', (v:any)=>{if(route!=='desk'&&['waiting','offline'].includes(v.status))toast('在线客服有新的待接待消息','info')});
  const rtUp = useRealtimeConnected();

  const logout = () => { disconnectRealtime(); setToken(null); setMe(null); window.location.hash = '#/inbox'; };

  if (booting) return <div className="auth-wrap"><div className="auth-card"><Loading text="正在加载…" /></div></div>;
  if (!me) return <><ToastBox toasts={toasts} /><AuthPage onDone={loadMe} /></>;

  const Page = PAGES[route] || Inbox;
  const tenant = me.tenant || {}; const user = me.user || {};
  const plan = me.entitlements?.plan || tenant.plan;

  return (
    <div className={`layout ${EMBED ? 'embed' : ''}`}>
      <ToastBox toasts={toasts} />
      <aside className={`sidebar ${menuOpen ? 'open' : ''}`}>
        {!EMBED && <div className="brand"><h2>Signal Inbox</h2><p>线索雷达 · 在线客服</p></div>}
        <nav className="nav">
          {NAV.map(g => (
            <React.Fragment key={g.group}>
              <div className="nav-group">{g.group}</div>
              {g.items.map(it => (
                <a key={it.path} href={`#/${it.path}`} className={route === it.path ? 'active' : ''}
                  onClick={() => setMenuOpen(false)}><Icon name={it.icon} size={17}/>{it.label}</a>
              ))}
            </React.Fragment>
          ))}
        </nav>
        {!EMBED && <div style={{ padding: '12px 18px', fontSize: 12, color: '#475569', borderTop: '1px solid #1e293b' }}>
          {sys ? <>v{sys.version || '—'} · {sys.store || ''}{sys.demo_mode ? ' · DEMO' : ''}</> : '系统状态未知'}
        </div>}
      </aside>
      <div className="main">
        <header className="topbar">
          <button className="menu-btn" onClick={() => setMenuOpen(!menuOpen)}><Icon name="menu" size={22}/></button>
          <span className="tenant">{tenant.name || '我的租户'}</span>
          {plan && <Badge tone="blue">{plan}</Badge>}
          {EMBED && <Badge tone="cyan">ERP 内嵌</Badge>}
          <span className="grow" />
          {me && !rtUp && <Badge tone="orange">实时连接未通（轮询兜底）</Badge>}
          {sys?.llm_degraded && <Badge tone="orange">LLM 降级中（规则评分）</Badge>}
          {sys && !sys.llm_configured && !sys.llm_degraded && <Badge tone="orange">LLM 未配置</Badge>}
          <span className="muted small hide-m">{user.email}</span>
          <button className="btn sm" onClick={logout}>退出</button>
        </header>
        <main className="content"><Page key={location.hash} /></main>
      </div>
    </div>
  );
}

function ToastBox({ toasts }: { toasts: { id: number; msg: string; kind: string }[] }) {
  return <div className="toasts">{toasts.map(t => <div key={t.id} className={`toast ${t.kind}`}>{t.msg}</div>)}</div>;
}

function AuthPage({ onDone }: { onDone: () => void }) {
  const [mode, setMode] = useState<'login' | 'register'>('login');
  const [tenantName, setTenantName] = useState(''); const [email, setEmail] = useState('');
  const [password, setPassword] = useState(''); const [busy, setBusy] = useState(false);

  const submit = async () => {
    if (!email.trim() || !password) return toast('请填写邮箱与密码', 'err');
    if (mode === 'register' && !tenantName.trim()) return toast('请填写租户/公司名称', 'err');
    setBusy(true);
    try {
      const r = mode === 'login'
        ? await api.post('/api/auth/login', { email: email.trim(), password })
        : await api.post('/api/auth/register', { tenant_name: tenantName.trim(), email: email.trim(), password });
      if (r.token) setToken(r.token);
      toast(mode === 'login' ? '登录成功' : '注册成功，欢迎使用', 'ok');
      onDone();
    } catch (e) { showError(e); } finally { setBusy(false); }
  };

  return (
    <div className="auth-wrap">
      <div className="auth-card">
        <h1>Signal Inbox</h1>
        <div className="sub">在线接待访客，发现购买信号，跟进销售线索</div>
        <div className="auth-tabs">
          <button className={mode === 'login' ? 'active' : ''} onClick={() => setMode('login')}>登录</button>
          <button className={mode === 'register' ? 'active' : ''} onClick={() => setMode('register')}>注册</button>
        </div>
        {mode === 'register' && <div className="field"><label>租户 / 公司名称</label>
          <input autoComplete="off" data-lpignore="true" name="si-tenant-name" placeholder="如：XX 跨境电商" value={tenantName} onChange={e => setTenantName(e.target.value)} /></div>}
        <div className="field"><label>邮箱</label>
          <input type="email" name="username" autoComplete="username" placeholder="you@example.com" value={email} onChange={e => setEmail(e.target.value)} /></div>
        <div className="field"><label>密码</label>
          <input type="password" name="password" autoComplete={mode === 'login' ? 'current-password' : 'new-password'} placeholder="请输入密码" value={password} onChange={e => setPassword(e.target.value)}
            onKeyDown={e => e.key === 'Enter' && submit()} /></div>
        <button className="btn primary" style={{ width: '100%', padding: 11 }} disabled={busy} onClick={submit}>
          {busy ? '处理中…' : mode === 'login' ? '登录' : '注册并开始使用'}</button>
        <div className="small muted mt" style={{ textAlign: 'center' }}>默认只读监听 · 按会话授权接待 · 发送可审计</div>
          <div className="mt" style={{ textAlign: 'center' }}>
            <a href="/docs/webchat/" target="_blank" rel="noreferrer">在线客服接入文档 ↗</a>
          </div>
      </div>
    </div>
  );
}
