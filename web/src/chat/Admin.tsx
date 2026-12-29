import React, { useCallback, useEffect, useRef, useState } from 'react';
import QRCode from 'qrcode';
import { api, copyText, getToken, qs, showError, toast } from '../api';
import { useRealtime, useFallbackPoll } from '../realtime';
import { Badge, PageHead, Empty, Switch } from '../components/ui';
import { Bubble, clientId, normalizeLogo, upload } from './shared';
import { guideUrl, integrationPrompt, type IdentityMode } from './integration';

const base = '/api/webchat/';
const query = (name: string) => new URLSearchParams(location.hash.split('?')[1]).get(name) || '';
const platform: any = { web: '网站', h5: '手机 H5', wechat: '微信小程序', alipay: '支付宝小程序' };
const status: any = {
  ai: 'AI 接待',
  human: '人工接待',
  waiting: '待接待',
  offline: '离线留言',
  closed: '已结束',
};
const link = (id: string) => location.origin + '/chat/' + id;
const empty = {
  name: '',
  color: '#126559',
  lang: 'auto',
  enabled: true,
  origins: [],
  wechat: [],
  alipay: [],
};
function useSites(all = false) {
  const [sites, set] = useState<any[]>([]),
    [loadState, setLoadState] = useState<'pending' | 'ready' | 'failed'>('pending'),
    [selected, select] = useState(query('site'));
  const reload = useCallback(
    () =>
      api
        .get(base + 'sites')
        .then((rows) => {
          set(rows);
          setLoadState('ready');
        })
        .catch((e) => {
          setLoadState((previous) => (previous === 'ready' ? previous : 'failed'));
          showError(e);
        }),
    [],
  );
  useEffect(() => {
    reload();
  }, [reload]);
  const key = selected || (!all ? sites[0]?.id : '') || '';
  const picker = (
    <select aria-label="选择站点" value={key} onChange={(e) => select(e.target.value)}>
      {all && <option value="">全部站点</option>}
      {sites.map((s) => (
        <option key={s.id} value={s.id}>
          {s.name}
        </option>
      ))}
    </select>
  );
  return { sites, key, picker, select, reload, loadState };
}
const blank = <Empty text="从创建客服站点开始" hint="进入站点管理，创建站点后即可接待访客。" />;
function snippet(site: any) {
  return '<script async src="' + location.origin + '/widget.js" data-site-id="' + site.id + '"></script>';
}
function Copy({ value }: { value: string }) {
  return (
    <div className="sc-copy">
      <code>{value}</code>
      <button className="btn sm" onClick={() => copyText(value)}>
        复制
      </button>
    </div>
  );
}
export function Sites() {
  const { sites, select, key, reload, loadState } = useSites();
  const [site, set] = useState<any>(null),
    [identity, setIdentity] = useState<IdentityMode>('ask'),
    [tab, tabTo] = useState(0),
    [qr, setQr] = useState(''),
    [secret, setSecret] = useState(''),
    [busy, setBusy] = useState(false);
  const binding = query('bind') === '1';
  useEffect(() => {
    if (loadState === 'ready') set(sites.find((x) => x.id === key) || { ...empty, bound: binding });
  }, [sites, key, loadState]);
  useEffect(() => {
    if (site?.id) QRCode.toDataURL(link(site.id), { width: 210 }).then(setQr);
  }, [site?.id]);
  if (loadState === 'failed')
    return (
      <button className="btn" onClick={reload}>
        重新加载站点
      </button>
    );
  if (!site) return <p role="status">正在加载站点…</p>;
  function edit(k: string, v: any) {
    set({ ...site, [k]: v });
  }
  async function save(patch: any = {}) {
    setBusy(true);
    try {
      const result = await api.post(base + 'sites', {
        ...site,
        origins: site.origins.filter((s: string) => s.trim()),
        ...patch,
      });
      setSecret(result.signing_key || '');
      select(result.id);
      set(result);
      await reload();
      toast('站点已保存', 'ok');
      if (!site.id) tabTo(1);
    } catch (e) {
      showError(e);
    } finally {
      setBusy(false);
    }
  }
  const app = tab === 3 ? 'wechat' : 'alipay';
  const mode = tab === 5 ? 'member' : tab === 2 ? 'anonymous' : identity;
  return (
    <>
      <PageHead title="站点管理" desc="每个站点拥有独立的访客、会话与知识库">
        <select
          style={{ width: 'auto' }}
          aria-label="AI 接入身份方式"
          value={mode}
          disabled={tab === 2 || tab === 5}
          onChange={(e) => setIdentity(e.target.value as IdentityMode)}
        >
          <option value="ask">身份方式 · 由 AI 询问</option>
          <option value="member">会员签名</option>
          <option value="anonymous">匿名接入</option>
        </select>
        <a className="btn" href={guideUrl(site.id, mode)} target="_blank" rel="noreferrer">
          公开接入文档 ↗
        </a>
        {site.id && (
          <button
            className="btn"
            title="仅包含公开站点 ID、服务地址和文档链接"
            onClick={() =>
              copyText(
                integrationPrompt(
                  site.id,
                  ['', '网站悬浮窗', '独立 H5', '微信小程序', '支付宝小程序', '会员签名'][tab],
                  mode,
                ),
                '已复制 AI 接入指令，不含密钥',
              )
            }
          >
            复制 AI 接入指令
          </button>
        )}
        <button
          className="btn primary"
          onClick={() => {
            set({ ...empty, bound: binding });
            tabTo(0);
            setSecret('');
          }}
        >
          ＋ 新建站点
        </button>
      </PageHead>
      {binding && (
        <div className="alert info">
          选择已有站点并绑定，或新建站点。绑定后访客文本将参与关键词预筛与线索评分。
        </div>
      )}
      <div className="sc-settings">
        <aside className="card">
          {sites.map((s) => (
            <button
              className={'sc-item ' + (site.id === s.id ? 'selected' : '')}
              key={s.id}
              onClick={() => {
                select(s.id);
                set(s);
                setSecret('');
                tabTo(0);
              }}
            >
              <strong>{s.name}</strong>
              <small>
                {s.enabled ? '服务中' : '已停用'} · {s.bound ? '已绑定渠道' : '独立服务'}
              </small>
            </button>
          ))}
          {!sites.length && <p className="muted">尚无站点</p>}
        </aside>
        <section className="card sc-form">
          {site.id && (
            <div className="row">
              <h3>{site.name}</h3>
              <span className="grow" />
              <a className="btn" href={'#/desk?site=' + site.id}>
                进入接待
              </a>
              <button className="btn" disabled={busy} onClick={() => save({ bound: !site.bound })}>
                {site.bound ? '解除绑定' : '绑定渠道端'}
              </button>
            </div>
          )}
          {secret && (
            <div className="alert warn">
              请将签名密钥交给业务后端妥善保存。管理员之后可在「会员签名」中再次复制。
              <Copy value={secret} />
            </div>
          )}
          <div className="row">
            {['站点与外观', '网站接入', 'H5 链接', '微信小程序', '支付宝小程序', '会员签名', 'AI 接待'].map(
              (t, i) => (
                <button
                  key={i}
                  disabled={!site.id && i > 0}
                  className={'btn sm ' + (tab === i ? 'primary' : '')}
                  onClick={() => tabTo(i)}
                >
                  {t}
                </button>
              ),
            )}
          </div>
          {tab === 0 && (
            <>
              <div className="grid2">
                {[
                  ['name', '站点名称'],
                  ['welcome', '欢迎语（留空自动翻译）'],
                  ['offline', '离线提示（留空使用默认文案）'],
                ].map(([k, title]) => (
                  <label key={k}>
                    {title}
                    <input value={site[k] || ''} onChange={(e) => edit(k, e.target.value)} />
                  </label>
                ))}
                <label>
                  访客语言
                  <select value={site.lang} onChange={(e) => edit('lang', e.target.value)}>
                    <option value="auto">跟随浏览器</option>
                    <option value="zh">简体中文</option>
                    <option value="tw">繁體中文</option>
                    <option value="en">English</option>
                  </select>
                </label>
                <label>
                  主题色
                  <input
                    type="color"
                    style={{ height: 40 }}
                    value={site.color}
                    onChange={(e) => edit('color', e.target.value)}
                  />
                </label>
              </div>
              <label>
                站点头像
                <textarea
                  rows={2}
                  placeholder="HTTPS 地址或 data:image/webp;base64,…"
                  value={site.logo || ''}
                  onChange={(e) => {
                    edit('logo', normalizeLogo(e.target.value));
                  }}
                />
                <small>
                  可直接粘贴 WebP、PNG、JPEG 或 GIF 的 Base64，带或不带前缀均可。图片最大 256
                  KiB，留空使用默认头像。
                </small>
              </label>
              <div className="row">
                <Switch checked={site.enabled} onChange={(v) => edit('enabled', v)} />
                开放访客接入
                {!site.id && (
                  <>
                    <Switch checked={!!site.bound} onChange={(v) => edit('bound', v)} />
                    同时绑定渠道端
                  </>
                )}
              </div>
              <div className="sc-preview">
                <strong style={{ background: site.color }}>
                  {/^(https:\/\/|data:image\/(webp|png|jpe?g|gif);base64,)/i.test(site.logo || '') && (
                    <img src={site.logo} alt="头像预览" referrerPolicy="no-referrer" />
                  )}
                  {site.name || '在线客服'}
                </strong>
                <p>{site.welcome || '你好，有什么可以帮你？'}</p>
              </div>
            </>
          )}
          {tab === 1 && (
            <>
              <label>
                允许嵌入的网站来源，每行一个，包含协议和端口
                <textarea
                  placeholder="https://shop.example.com"
                  value={site.origins.join('\n')}
                  onChange={(e) => edit('origins', e.target.value.split('\n'))}
                />
              </label>
              <Copy value={snippet(site)} />
              <a href={link(site.id)} target="_blank" rel="noreferrer">
                预览聊天页 ↗
              </a>
            </>
          )}
          {tab === 2 && (
            <>
              <p>独立链接仅用于匿名咨询。业务系统需要会员签名时，请使用网站挂件或原生小程序。</p>
              <Copy value={link(site.id)} />
              <a href={qr} download="support.png">
                <img src={qr} alt="客服二维码" />
                <br />
                下载二维码
              </a>
            </>
          )}
          {(tab === 3 || tab === 4) && (
            <>
              <label>
                {platform[app]} AppID，每行一个
                <textarea
                  value={site[app].join('\n')}
                  onChange={(e) => edit(app, e.target.value.split('\n'))}
                />
              </label>
              <p>
                配置客服 HTTPS 和 WSS 域名，并把 S3C
                所有候选存储域名加入请求、下载白名单。网页接入另需配置业务域名。
              </p>
              <Copy value={location.origin + '\n' + location.origin.replace('https:', 'wss:')} />
              <Copy
                value={JSON.stringify({
                  siteId: site.id,
                  baseUrl: location.origin,
                  appId: site[app][0] || 'APP_ID',
                })}
              />
              <a href={'/sdk/' + app + '.zip'} download>
                下载原生组件和示例工程 ↓
              </a>
            </>
          )}
          {tab === 5 && (
            <>
              <p>会员 ID 由业务后端签名。请勿在网页或小程序内保存签名密钥。</p>
              <button
                className="btn primary"
                disabled={busy}
                onClick={async () => {
                  setBusy(true);
                  try {
                    const result = await api.post(base + 'sites/' + site.id + '/signing-key');
                    try {
                      await navigator.clipboard.writeText(result.signing_key);
                      toast('已复制当前密钥，原签名继续有效', 'ok');
                    } catch {
                      window.prompt('浏览器禁止自动复制，请手动复制当前签名密钥', result.signing_key);
                    }
                  } catch (e) {
                    showError(e);
                  } finally {
                    setBusy(false);
                  }
                }}
              >
                复制当前签名密钥
              </button>
              <Copy
                value={`const payload = JSON.stringify({site:"${site.id}", member:String(user.id), name:user.name, nonce:crypto.randomUUID(), exp:Math.floor(Date.now()/1000)+120})
const signature = crypto.createHmac("sha256", process.env.CHAT_SECRET).update(payload).digest("hex")
return {payload,signature}`}
              />
              <button
                className="btn danger"
                onClick={() => confirm('旧密钥立即失效，确认轮换？') && save({ rotate: true })}
              >
                轮换签名密钥
              </button>
            </>
          )}
          {tab === 6 && (
            <p>
              优先依据本站已发布的知识回答。无法回答或访客要求人工时转接。{' '}
              <a href={'#/knowledge?site=' + site.id}>管理知识与测试回答</a> ·{' '}
              <a href="#/settings">配置模型</a>
            </p>
          )}
          {[0, 1, 3, 4].includes(tab) && (
            <button disabled={busy || !site.name.trim()} className="btn primary" onClick={() => save()}>
              {site.id ? '保存设置' : '创建站点'}
            </button>
          )}
        </section>
      </div>
    </>
  );
}
export function Quick() {
  return <Library quick />;
}
export function Library({ quick = false }: { quick?: boolean }) {
  const { key, picker } = useSites();
  const fresh = { title: '', text: '', published: false };
  const [items, set] = useState<any[]>([]),
    [item, edit] = useState<any>(fresh),
    [q, question] = useState(''),
    [output, answer] = useState('');
  const load = () =>
    api
      .get(base + 'knowledge?site=' + key)
      .then((d) => set(quick ? d.quick : d.knowledge))
      .catch(showError);
  useEffect(() => {
    edit(fresh);
    answer('');
    set([]);
    if (key) load();
  }, [key]);
  function save(patch: any = {}) {
    api
      .post(base + 'knowledge', { ...item, site: key, quick, ...patch })
      .then(() => {
        edit(fresh);
        load();
        toast('已保存', 'ok');
      })
      .catch(showError);
  }
  return (
    <>
      <PageHead
        title={quick ? '快捷回复' : '知识库'}
        desc={quick ? '供本站客服选择并编辑后发送' : '只有发布的资料会参与本站 AI 接待'}
      >
        {picker}
      </PageHead>
      {!key ? (
        blank
      ) : (
        <div className="sc-settings">
          <aside className="card">
            <button className="btn primary mb" onClick={() => edit(fresh)}>
              ＋ 新建{quick ? '回复' : '知识'}
            </button>
            {items.map((v) => (
              <button
                className={'sc-item ' + (v.id === item.id ? 'selected' : '')}
                key={v.id}
                onClick={() => edit(v)}
              >
                {v.title || v.text.slice(0, 50)}
                {!quick && <small>{v.published ? '已发布' : '草稿'}</small>}
              </button>
            ))}
          </aside>
          <div className="card sc-form">
            <label>
              标题 / 常见问题
              <input value={item.title} onChange={(e) => edit({ ...item, title: e.target.value })} />
            </label>
            <label>
              内容
              <textarea
                rows={10}
                value={item.text}
                onChange={(e) => edit({ ...item, text: e.target.value })}
              />
            </label>
            {!quick && (
              <label>
                导入 TXT 或 Markdown
                <input
                  type="file"
                  accept=".txt,.md"
                  onChange={async (e) => {
                    const f = e.target.files?.[0];
                    if (f) edit({ ...fresh, title: f.name, text: await f.text() });
                  }}
                />
              </label>
            )}
            <div className="row">
              <button disabled={!item.text.trim()} className="btn primary" onClick={() => save()}>
                {item.published || quick ? '保存' : '保存草稿'}
              </button>
              {!quick && (
                <button
                  className="btn"
                  disabled={!item.text.trim()}
                  onClick={() => save({ published: !item.published })}
                >
                  {item.published ? '停用' : '发布'}
                </button>
              )}
              {item.id && (
                <button
                  className="btn danger"
                  onClick={() => confirm('删除该条目？') && save({ delete: true })}
                >
                  删除
                </button>
              )}
            </div>
            {!quick && (
              <>
                <label>
                  测试已发布内容
                  <input value={q} onChange={(e) => question(e.target.value)} />
                </label>
                <button
                  className="btn"
                  onClick={() => {
                    answer('生成中…');
                    api
                      .post(base + 'knowledge/test', { site: key, question: q })
                      .then((r) => answer(r.answer || '未找到可靠答案或模型不可用，将转人工。'))
                      .catch(showError);
                  }}
                >
                  测试回答
                </button>
                {output}
              </>
            )}
          </div>
        </div>
      )}
    </>
  );
}
function platforms(value: string, set: (s: string) => void) {
  return (
    <select aria-label="平台" value={value} onChange={(e) => set(e.target.value)}>
      <option value="">全部平台</option>
      {Object.keys(platform).map((k) => (
        <option key={k} value={k}>
          {platform[k]}
        </option>
      ))}
    </select>
  );
}
export function Report() {
  const { key, picker } = useSites(true);
  const [rows, set] = useState<any[]>([]),
    [agents, setAgents] = useState<any[]>([]),
    [agent, assign] = useState(''),
    [source, choose] = useState(''),
    [from, start] = useState(''),
    [to, end] = useState('');
  useEffect(() => {
    api
      .get(base + 'conversations')
      .then((r) => setAgents(r.agents))
      .catch(showError);
  }, []);
  useEffect(() => {
    api
      .get(
        base +
          'stats' +
          qs({
            site: key,
            assignee: agent,
            platform: source,
            from: from ? new Date(from + 'T00:00').getTime() : undefined,
            to: to ? new Date(to + 'T00:00').getTime() + 86400000 : undefined,
          }),
      )
      .then(set)
      .catch(showError);
  }, [key, agent, source, from, to]);
  const count = (f: (v: any) => boolean) => rows.filter(f).length;
  const pct = (n: number, d = rows.length) => (d ? ((100 * n) / d).toFixed(1) + '%' : '—');
  const avg = (k: string) => {
    const a = rows.filter((v) => v[k] != null);
    return a.length ? Math.round(a.reduce((s, v) => s + v[k], 0) / a.length / 1000) + ' 秒' : '—';
  };
  const metrics: any = {
    访客数: new Set(rows.map((v) => v.visitor)).size,
    咨询会话: rows.length,
    待接待: count((v) => ['offline', 'waiting'].includes(v.status)),
    平均首响: avg('response'),
    平均会话时长: avg('duration'),
    'AI 独立解决率': pct(
      count((v) => v.ai),
      count((v) => v.status === 'closed'),
    ),
    转人工率: pct(count((v) => v.human)),
    有效线索: count((v) => v.lead),
    线索转化率: pct(count((v) => v.lead)),
    '成交金额 ¥': rows.reduce((n, v) => n + (v.amount || 0), 0),
  };
  return (
    <>
      <PageHead title="客服统计" desc="按会话创建时间与当前负责人统计，AI 独立解决率以已结束会话为分母" />
      <div className="row sc-filters mb">
        {picker}
        {platforms(source, choose)}
        <select value={agent} onChange={(e) => assign(e.target.value)}>
          <option value="">全部客服</option>
          {agents.map((a) => (
            <option key={a.id} value={a.id}>
              {a.email}
            </option>
          ))}
        </select>
        <input type="date" value={from} onChange={(e) => start(e.target.value)} /> 至{' '}
        <input type="date" value={to} onChange={(e) => end(e.target.value)} />
      </div>
      <div className="grid3 mb">
        {Object.entries(metrics).map(([label, value]) => (
          <div key={label} className="card">
            {label}
            <h2>{String(value)}</h2>
          </div>
        ))}
      </div>
      <div className="card">
        <h3>咨询来源</h3>
        {Object.keys(platform).map((k) => (
          <p key={k}>
            {platform[k]}　<progress max={rows.length || 1} value={count((v) => v.platform === k)} />　
            {count((v) => v.platform === k)}
          </p>
        ))}
      </div>
    </>
  );
}

export function Desk() {
  const { key, sites, picker } = useSites(true);
  const [data, set] = useState<any>({ items: [], agents: [] }),
    [selected, choose] = useState(query('conversation')),
    [filter, tab] = useState(''),
    [term, search] = useState(''),
    [source, platformTo] = useState(''),
    [show, toggle] = useState(false),
    [online, available] = useState(true);
  const refresh = useCallback(() => {
    api
      .get(base + 'conversations')
      .then(set)
      .catch(showError);
  }, []);
  useEffect(refresh, [refresh]);
  useRealtime('chat.updated', refresh);
  useRealtime('reconnected', refresh);
  useFallbackPoll(refresh, 5000);
  useEffect(() => {
    const ping = (value: boolean) => api.post(base + 'presence', { online: value }).catch(() => {});
    ping(online);
    const timer = setInterval(() => ping(online), 18000);
    return () => {
      clearInterval(timer);
      ping(false);
    };
  }, [online]);
  useEffect(() => {
    choose(query('conversation'));
  }, [key, source]);
  const list = data.items.filter(
    (v: any) =>
      (!key || v.site === key) &&
      (!source || v.platform === source) &&
      [v.profile?.member, v.profile?.name, v.preview, v.contact]
        .join(' ')
        .toLowerCase()
        .includes(term.toLowerCase()),
  );
  const match = (v: any, k: string) =>
    !k || (k === 'mine' ? v.assignee === data.me && v.status === 'human' : v.status === k);
  const items = list.filter((v: any) => match(v, filter));
  const c = list.find((v: any) => v.id === selected);
  const site = sites.find((s) => s.id === c?.site);
  const name = (v: any) =>
    v.profile?.member ? v.profile.name || v.profile.member : '访客 ' + v.visitor.slice(0, 5);
  const act = async (action: string, params: any = {}) => {
    try {
      await api.post(base + 'conversations', { action, conversation: c.id, ...params });
      refresh();
    } catch (e) {
      showError(e);
      refresh();
    }
  };
  return (
    <>
      <PageHead title="接待工作台" desc="AI 优先接待 · 全员协作">
        <a className="btn sm" href="#/settings?reception=1">
          接待对接
        </a>
        <Switch checked={online} onChange={available} />
        {online ? '接待在线' : '暂离'}
      </PageHead>
      {!sites.length ? (
        blank
      ) : (
        <div className={'sc-desk ' + (c ? 'in-thread ' : '') + (show ? 'info' : '')}>
          <aside>
            <div className="sc-filters">
              {picker}
              {platforms(source, platformTo)}
            </div>
            <input
              placeholder="搜索访客、联系信息、最近消息"
              value={term}
              onChange={(e) => search(e.target.value)}
            />
            <div className="sc-tabs">
              {Object.entries({
                '': '全部',
                waiting: '待接待',
                mine: '我的',
                ai: 'AI',
                offline: '留言',
                closed: '已结束',
              }).map(([k, label]) => (
                <button
                  key={k}
                  className={filter === k ? 'selected' : ''}
                  onClick={() => {
                    tab(k);
                    choose('');
                  }}
                >
                  {label} {list.filter((v: any) => match(v, k)).length}
                </button>
              ))}
            </div>
            {items.map((v: any) => (
              <button
                key={v.id}
                className={'sc-item ' + (selected === v.id ? 'selected' : '')}
                onClick={() => {
                  choose(v.id);
                  toggle(false);
                }}
              >
                <strong>{name(v)}</strong> {v.unread > 0 && <Badge tone="red">{v.unread}</Badge>}
                <small>
                  {platform[v.platform]} · {status[v.status]} ·{' '}
                  {new Date(v.updated).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
                </small>
                <span>{v.preview}</span>
              </button>
            ))}
            {!items.length && <Empty text="暂无相关会话" />}
          </aside>
          {!c ? (
            <Empty text="选择一个会话开始接待" hint="访客发送第一条消息后，会话会自动出现在左侧。" />
          ) : (
            <>
              <section>
                <header className="row">
                  <button className="btn sm sc-back" onClick={() => choose('')}>
                    ‹
                  </button>
                  <b>{name(c)}</b>
                  <Badge tone="cyan">{status[c.status]}</Badge>
                  <span className="grow" />
                  <button className="btn sm sc-back" onClick={() => toggle(!show)}>
                    资料
                  </button>
                  {c.status !== 'closed' && !c.assignee && (
                    <button className="btn primary sm" onClick={() => act('claim')}>
                      {c.status === 'ai' ? '人工接管' : '认领'}
                    </button>
                  )}
                </header>
                <Thread
                  key={c.id}
                  c={c}
                  mine={c.status === 'human' && c.assignee === data.me}
                  refresh={refresh}
                />
              </section>
              <aside>
                <button className="btn sc-back" onClick={() => toggle(false)}>
                  返回聊天
                </button>
                <h3>访客资料</h3>
                {Object.entries({
                  站点: site?.name,
                  平台: platform[c.platform],
                  来源: c.page,
                  会员: c.profile?.member,
                  订单: c.profile?.order,
                  商品: c.profile?.product,
                  语言: c.lang,
                  联系: c.contact,
                  接入时间: new Date(c.created).toLocaleString(),
                  负责人: data.agents.find((a: any) => a.id === c.assignee)?.email,
                }).map(([k, v]) => (
                  <p key={k}>
                    <small>{k}</small>
                    <br />
                    {String(v || '—')}
                  </p>
                ))}
                {c.status === 'human' && c.assignee === data.me && (
                  <select value="" onChange={(e) => act('transfer', { agent: e.target.value })}>
                    <option value="" disabled>
                      转接给其他客服…
                    </option>
                    {data.agents
                      .filter((a: any) => a.id !== data.me)
                      .map((a: any) => (
                        <option key={a.id} value={a.id}>
                          {a.email} · {a.online ? '在线' : '离线'}
                        </option>
                      ))}
                  </select>
                )}
                <div className="row mt">
                  {c.lead ? (
                    <a href={'#/inbox?lead=' + c.lead}>查看关联线索 ↗</a>
                  ) : (
                    site?.bound && (
                      <button
                        className="btn"
                        onClick={() => {
                          const text = prompt('商机摘要', c.last_text);
                          if (text) act('lead', { text });
                        }}
                      >
                        转为线索
                      </button>
                    )
                  )}
                  {c.status !== 'closed' && (!c.assignee || c.assignee === data.me) && (
                    <button className="btn" onClick={() => act('close')}>
                      结束会话
                    </button>
                  )}
                </div>
                <h3>历史会话</h3>
                {list
                  .filter((v: any) => v.visitor === c.visitor && v.id !== c.id)
                  .map((v: any) => (
                    <button
                      className="sc-item"
                      key={v.id}
                      onClick={() => {
                        choose(v.id);
                        toggle(false);
                      }}
                    >
                      {new Date(v.created).toLocaleString()}
                      <span>{v.preview}</span>
                    </button>
                  ))}
              </aside>
            </>
          )}
        </div>
      )}
    </>
  );
}
function Thread({ c, mine, refresh }: any) {
  const [rows, set] = useState<any[]>([]),
    [more, older] = useState(false),
    [body, edit] = useState(''),
    [quick, list] = useState<any[]>([]),
    [busy, sending] = useState(false);
  const end = useRef<HTMLDivElement>(null),
    pending = useRef<any>(null);
  useEffect(() => {
    api
      .get(base + 'knowledge?site=' + c.site)
      .then((r) => list(r.quick))
      .catch(showError);
  }, [c.site]);
  const load = (before = '', after = ''): Promise<void> =>
    api
      .get(base + 'messages' + qs({ conversation: c.id, before, after }))
      .then((r) => {
        set((prev) => {
          const byId = new Map([...prev, ...r.messages].map((m) => [m.id, m]));
          return Array.from(byId.values()).sort((a, b) => a.seq - b.seq);
        });
        if (before || (!after && !rows.length)) older(r.messages.length === 80);
        if (after && r.messages.length === 80) return load('', r.messages.at(-1).id);
        if (!before && c.unread && !document.hidden)
          api
            .post(base + 'conversations', { action: 'read', conversation: c.id, seq: r.conversation.seq })
            .catch(showError);
      })
      .catch(showError);
  useEffect(() => {
    const latest = () => load('', rows.at(-1)?.id);
    latest();
    const onShow = () => {
      if (!document.hidden) latest();
    };
    document.addEventListener('visibilitychange', onShow);
    return () => document.removeEventListener('visibilitychange', onShow);
  }, [c.seq, c.unread]);
  useEffect(() => {
    end.current?.scrollIntoView({ block: 'nearest' });
  }, [rows.at(-1)?.id]);
  async function send(file?: File) {
    if (busy || !mine || (!file && !body.trim())) return;
    sending(true);
    try {
      if (file || !pending.current || pending.current.text !== body)
        pending.current = {
          conversation: c.id,
          text: body,
          client_id: clientId(),
          file: file ? await upload(file, getToken()!) : undefined,
        };
      await api.post(base + 'messages', pending.current);
      pending.current = null;
      edit('');
      refresh();
      load();
    } catch (e) {
      showError(e);
    } finally {
      sending(false);
    }
  }
  return (
    <>
      <div className="sc-log">
        {more && (
          <button className="btn sm" onClick={() => load(rows[0].id)}>
            更早的消息
          </button>
        )}
        {rows.map((m) => (
          <Bubble key={m.id} m={m} token={getToken()} read={c.visitor_read} />
        ))}
        <div ref={end} />
      </div>
      {mine ? (
        <footer>
          <div className="row mb">
            <label className="btn sm">
              图片
              <input
                hidden
                type="file"
                accept="image/png,image/jpeg,image/webp"
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (f) send(f);
                  e.target.value = '';
                }}
              />
            </label>
            <select style={{ width: 160 }} value="" onChange={(e) => edit(e.target.value)}>
              <option value="">快捷回复</option>
              {quick.map((v) => (
                <option key={v.id} value={v.text}>
                  {v.title || v.text.slice(0, 20)}
                </option>
              ))}
            </select>
          </div>
          <div className="sc-compose">
            <textarea
              disabled={busy}
              rows={3}
              placeholder="Enter 发送，Shift + Enter 换行"
              value={body}
              onChange={(e) => edit(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  send();
                }
              }}
            />
            <button disabled={busy || !body.trim()} className="btn primary" onClick={() => send()}>
              发送
            </button>
          </div>
        </footer>
      ) : (
        <p className="sc-note">
          {c.status === 'closed'
            ? '本次会话已结束'
            : c.assignee
              ? '其他客服正在接待'
              : '接管或认领后即可回复'}
        </p>
      )}
    </>
  );
}
