import React, { useCallback, useEffect, useState } from 'react';
import { api, getToken, registerToast, registerUnauthorized, setToken, showError, toast } from './api';
import { Badge, Loading } from './components/ui';
import Inbox from './pages/Inbox';
import Sources from './pages/Sources';
import Qq from './pages/Qq';
import Telegram from './pages/Telegram';
import Manual from './pages/Manual';
import Keywords from './pages/Keywords';
import Offer from './pages/Offer';
import Health from './pages/Health';
import Roi from './pages/Roi';
import Billing from './pages/Billing';
import Settings from './pages/Settings';

const NAV: { group: string; items: { path: string; label: string; icon: string }[] }[] = [
  { group: '线索', items: [
    { path: 'inbox', label: '线索收件箱', icon: '◎' },
    { path: 'manual', label: '手动提交', icon: '✎' },
    { path: 'roi', label: 'ROI 看板', icon: '▦' },
  ]},
  { group: '数据源', items: [
    { path: 'sources', label: '数据源', icon: '⬢' },
    { path: 'qq', label: 'QQ 实例', icon: '◉' },
    { path: 'telegram', label: 'Telegram', icon: '✈' },
    { path: 'health', label: '连接健康', icon: '♥' },
  ]},
  { group: '配置', items: [
    { path: 'keywords', label: '关键词包', icon: '⚿' },
    { path: 'offer', label: 'Offer Profile', icon: '▤' },
    { path: 'billing', label: '套餐计费', icon: '¥' },
    { path: 'settings', label: '设置', icon: '⚙' },
  ]},
];
const PAGES: Record<string, React.ComponentType> = {
  inbox: Inbox, manual: Manual, roi: Roi, sources: Sources, qq: Qq,
  telegram: Telegram, health: Health, keywords: Keywords, offer: Offer,
  billing: Billing, settings: Settings,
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

  useEffect(() => {
    if (!me) return;
    api.get('/api/system/status').then(setSys).catch(() => setSys(null));
    const t = setInterval(() => api.get('/api/system/status').then(setSys).catch(() => {}), 60000);
    return () => clearInterval(t);
  }, [me]);

  const logout = () => { setToken(null); setMe(null); window.location.hash = '#/inbox'; };

  if (booting) return <div className="auth-wrap"><div className="auth-card"><Loading text="正在加载…" /></div></div>;
  if (!me) return <><ToastBox toasts={toasts} /><AuthPage onDone={loadMe} /></>;

  const Page = PAGES[route] || Inbox;
  const tenant = me.tenant || {}; const user = me.user || {};
  const plan = me.entitlements?.plan || tenant.plan;

  return (
    <div className={`layout ${EMBED ? 'embed' : ''}`}>
      <ToastBox toasts={toasts} />
      <aside className={`sidebar ${menuOpen ? 'open' : ''}`}>
        {!EMBED && <div className="brand"><h2>Signal Inbox</h2><p>群线索雷达 · 只读监听</p></div>}
        <nav className="nav">
          {NAV.map(g => (
            <React.Fragment key={g.group}>
              <div className="nav-group">{g.group}</div>
              {g.items.map(it => (
                <a key={it.path} href={`#/${it.path}`} className={route === it.path ? 'active' : ''}
                  onClick={() => setMenuOpen(false)}><span>{it.icon}</span>{it.label}</a>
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
          <button className="menu-btn" onClick={() => setMenuOpen(!menuOpen)}>☰</button>
          <span className="tenant">{tenant.name || '我的租户'}</span>
          {plan && <Badge tone="blue">{plan}</Badge>}
          {EMBED && <Badge tone="cyan">ERP 内嵌</Badge>}
          <span className="grow" />
          {sys?.llm_degraded && <Badge tone="orange">⚠ LLM 降级中（规则评分）</Badge>}
          {sys && !sys.llm_configured && !sys.llm_degraded && <Badge tone="orange">LLM 未配置</Badge>}
          <span className="muted small hide-m">{user.email}</span>
          <button className="btn sm" onClick={logout}>退出</button>
        </header>
        <main className="content"><Page key={route} /></main>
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
        <div className="sub">授权群购买信号雷达 — 监听你有权的群，第一时间发现想买的人</div>
        <div className="auth-tabs">
          <button className={mode === 'login' ? 'active' : ''} onClick={() => setMode('login')}>登录</button>
          <button className={mode === 'register' ? 'active' : ''} onClick={() => setMode('register')}>注册</button>
        </div>
        {mode === 'register' && <div className="field"><label>租户 / 公司名称</label>
          <input placeholder="如：XX 跨境电商" value={tenantName} onChange={e => setTenantName(e.target.value)} /></div>}
        <div className="field"><label>邮箱</label>
          <input type="email" placeholder="you@example.com" value={email} onChange={e => setEmail(e.target.value)} /></div>
        <div className="field"><label>密码</label>
          <input type="password" placeholder="请输入密码" value={password} onChange={e => setPassword(e.target.value)}
            onKeyDown={e => e.key === 'Enter' && submit()} /></div>
        <button className="btn primary" style={{ width: '100%', padding: 11 }} disabled={busy} onClick={submit}>
          {busy ? '处理中…' : mode === 'login' ? '登录' : '注册并开始使用'}</button>
        <div className="small muted mt" style={{ textAlign: 'center' }}>仅监听已授权群 · 不自动发消息 · 人工确认回复</div>
      </div>
    </div>
  );
}
