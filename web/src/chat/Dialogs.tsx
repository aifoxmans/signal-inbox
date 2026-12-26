import React, { useEffect, useRef, useState } from 'react';
import { api, showError, getToken, toast } from '../api';
import { Modal, Empty, PageHead, Loading } from '../components/ui';
import { useFallbackPoll, useRealtime } from '../realtime';
import { FileImage, clientId } from './shared';
import './dialogs.css';

const base = '/api/dialogs';
const modes: Record<string, string> = {
  monitor: '仅监听',
  manual: '人工接待',
  assist: 'AI 辅助',
  auto: 'AI 自动接待',
  off: '已停用',
};
const receipts: Record<string, string> = {
  sent: '平台已接收',
  simulated: '模拟成功 · 未外发',
  failed: '发送失败',
  unknown: '结果未知，请在原客户端核实',
  sending: '等待回执',
};
const channel = (s: any) => (s?.platform === 'qq' ? 'QQ' : 'Telegram');
const stamp = (n: number) =>
  new Date(n).toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
const query = () => new URLSearchParams(location.hash.split('?')[1]);
function Settings({ initial, data, close, saved }: any) {
  const [form, set] = useState<any>({
    mode: 'monitor',
    kind: 'group',
    source: data.sources[0]?.id,
    peer: '',
    cooldown: 30,
    ...initial,
    ack: false,
    tg_consent: false,
    auto_ack: false,
  });
  const [busy, wait] = useState(false);
  const change = (patch: any) => set({ ...form, ack: false, tg_consent: false, auto_ack: false, ...patch });
  const src = data.sources.find((x: any) => x.id === form.source);
  const groups = data.groups.filter((x: any) => x.source_id === form.source);
  const auto = form.mode === 'auto',
    ai = auto || form.mode === 'assist';
  async function save(e: React.FormEvent) {
    e.preventDefault();
    wait(true);
    try {
      const res = await api.post(base, {
        ...form,
        site: ai && form.site ? form.site : null,
        cooldown: Number(form.cooldown),
      });
      saved(res);
      toast('会话授权已更新', 'ok');
    } catch (e) {
      showError(e);
    } finally {
      wait(false);
    }
  }
  return (
    <Modal title={initial.id ? '会话设置' : '开通会话'} onClose={close}>
      {!data.sources.length ? (
        <p>
          请先在 <a href="#/channels">渠道端</a> 接入 QQ 或 Telegram 账号。
        </p>
      ) : (
        <form className="dc-form" onSubmit={save}>
          <label>
            接入账号
            <select
              required
              disabled={!!initial.id}
              value={form.source}
              onChange={(e) => change({ source: e.target.value, peer: '' })}
            >
              {data.sources.map((s: any) => (
                <option key={s.id} value={s.id}>
                  {channel(s)} · {s.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            会话类型
            <select
              disabled={!!initial.id}
              value={form.kind}
              onChange={(e) => change({ kind: e.target.value, peer: '' })}
            >
              <option value="group">群聊</option>
              <option value="private">私聊</option>
            </select>
          </label>
          {form.kind === 'group' ? (
            <label>
              已启用的群
              <select
                disabled={!!initial.id}
                required
                value={form.peer}
                onChange={(e) => change({ peer: e.target.value })}
              >
                <option value="">{groups.length ? '选择一个群' : '请先在渠道端启用白名单群'}</option>
                {groups.map((g: any) => (
                  <option key={g.id} value={g.external_id}>
                    {g.name} · {g.external_id}
                  </option>
                ))}
              </select>
            </label>
          ) : (
            <>
              <label>
                联系人数字 ID
                <input
                  required
                  inputMode="numeric"
                  pattern="[0-9]+"
                  disabled={!!initial.id}
                  value={form.peer}
                  onChange={(e) => change({ peer: e.target.value.trim() })}
                />
              </label>
              <label>
                联系人备注
                <input
                  maxLength={80}
                  value={form.name || ''}
                  onChange={(e) => change({ name: e.target.value })}
                />
              </label>
              <small>按联系人单独授权，仅接收开通后的消息。对方先发来消息后才能回聊。</small>
            </>
          )}
          <label>
            接待模式
            <select value={form.mode} onChange={(e) => change({ mode: e.target.value })}>
              {Object.keys(modes)
                .filter((k) => k !== 'off')
                .map((k) => (
                  <option key={k} value={k}>
                    {modes[k]}
                  </option>
                ))}
            </select>
          </label>
          {ai && (
            <label>
              知识库站点
              <select
                required={auto}
                value={form.site || ''}
                onChange={(e) => change({ site: e.target.value })}
              >
                <option value="">{auto ? '请选择已发布知识的站点' : '不绑定，仅生成草稿'}</option>
                {data.sites.map((s: any) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </label>
          )}
          {auto && (
            <label>
              自动回复间隔（秒）
              <input
                required
                type="number"
                min={5}
                max={3600}
                value={form.cooldown}
                onChange={(e) => change({ cooldown: e.target.value })}
              />
            </label>
          )}
          <label className="dc-check">
            <input
              type="checkbox"
              checked={!!form.vision}
              onChange={(e) => change({ vision: e.target.checked })}
            />
            识别图片文字和内容，用于意向分析
          </label>
          <small>
            开通后，租户成员可查看历史。图片存入
            S3C。智能功能会向租户配置的模型提交相关内容，按日额度计费。修改配置会解除原有认领。
          </small>
          {src?.platform === 'telegram' && (ai || form.vision) && (
            <label className="dc-check">
              <input
                required
                type="checkbox"
                checked={form.tg_consent}
                onChange={(e) => set({ ...form, tg_consent: e.target.checked })}
              />
              已获 Telegram 对本会话的 AI 例外许可，且所有相关用户已明确知情、持续同意。授权撤回时须停用。
            </label>
          )}
          {auto && (
            <label className="dc-check">
              <input
                required
                type="checkbox"
                checked={form.auto_ack}
                onChange={(e) => set({ ...form, auto_ack: e.target.checked })}
              />
              允许用此账号自动回复私聊或群内提及、引用。无知识依据时转人工。
            </label>
          )}
          <label className="dc-check">
            <input
              required
              type="checkbox"
              checked={form.ack}
              onChange={(e) => set({ ...form, ack: e.target.checked })}
            />
            确认已获账号和会话授权，允许按所选模式接收、分析及回复消息。
          </label>
          <button className="btn primary" disabled={busy}>
            保存授权
          </button>
        </form>
      )}
    </Modal>
  );
}
export default function Dialogs() {
  const [data, set] = useState<any>(),
    [edit, configure] = useState<any>(null),
    [selected, select] = useState(''),
    [filter, search] = useState(''),
    [focus, open] = useState(!!query().get('peer')),
    [source, switchSource] = useState(query().get('source') || '');
  const serial = useRef(0);
  const load = async () => {
    const n = ++serial.current;
    try {
      const list = await api.get(base);
      if (n === serial.current) {
        set(list);
        if(!query().has('peer'))select(prev=>prev||list.rooms.find((room:any)=>!source||room.source===source)?.id||'');
      }
    } catch (e) {
      showError(e);
    }
  };
  useEffect(() => {
    load();
  }, []);
  useRealtime('dialog.updated', load);
  useRealtime('reconnected', load);
  useFallbackPoll(load, 8000);
  if (!data) return <Loading />;
  const peer = query().get('peer') || '',
    kind = peer.startsWith('private:') ? 'private' : 'group',
    target = peer.replace(/^private:/, '');
  const rooms = data.rooms.filter((r: any) => !source || source === r.source);
  const visible = rooms.filter((r: any) =>
    (r.name + ' ' + r.peer + ' ' + r.preview).toLowerCase().includes(filter.toLowerCase()),
  );
  const room =
    rooms.find((r: any) => r.id === selected) ||
    (target ? rooms.find((r: any) => r.peer === target && r.kind === kind) : rooms[0]);
  const add = () => configure({ source: source || data.sources[0]?.id, kind, peer: target });
  const choose = (r: any) => {
    select(r.id);
    open(true);
  };
  return (
    <div className="dc-page">
      <PageHead title="渠道会话" desc="接待已授权的 QQ 和 Telegram 群聊与私聊">
        <a className="btn" href="#/desk">
          Web 接待
        </a>
        {data.admin && (
          <button className="btn primary" onClick={add}>
            ＋ 开通会话
          </button>
        )}
      </PageHead>
      <div className={'card dc-shell ' + (focus ? 'dc-focus' : '')}>
        <aside className="dc-list">
          <select
            aria-label="筛选账号"
            value={source}
            onChange={(e) => {
              switchSource(e.target.value);
              select('');
            }}
          >
            <option value="">全部账号</option>
            {data.sources.map((s: any) => (
              <option key={s.id} value={s.id}>
                {channel(s)} · {s.name}
              </option>
            ))}
          </select>
          <input
            type="search"
            placeholder="搜索会话、ID 或最近消息"
            value={filter}
            onChange={(e) => search(e.target.value)}
          />
          <div className="dc-scroll">
            {visible.map((r: any) => (
              <button
                key={r.id}
                className={'dc-row ' + (room?.id === r.id ? 'chosen' : '')}
                onClick={() => choose(r)}
              >
                <span className={'dc-mark ' + r.platform}>{r.platform === 'qq' ? 'QQ' : 'TG'}</span>
                <span>
                  <b>{r.name}</b>
                  <small>{r.preview || '等待新消息'}</small>
                  <small>
                    {r.kind === 'private' ? '私聊' : '群聊'} · {modes[r.mode]}
                  </small>
                </span>
                <span>
                  {r.due && <em>跟进</em>}
                  {r.waiting ? <em>待接管</em> : r.seq > (r.read || 0) && <i>{r.seq - (r.read || 0)}</i>}
                </span>
              </button>
            ))}
            {!visible.length && <p className="muted">{filter ? '未找到匹配会话' : '暂无已开通的会话'}</p>}
          </div>
        </aside>
        {room ? (
          <Conversation
            key={room.id+room.version}
            {...{ room, data, load, configure }}
            back={() => {
              open(false);
              if (target) location.hash = '#/dialogs';
            }}
          />
        ) : (
          <div className="dc-empty">
            <Empty
              text={target ? '此线索尚未开通会话' : '选择一个渠道会话'}
              hint="原有白名单仍只做线索监听。开通会话后可查看新消息和图片。"
            />
            {data.admin && (
              <button className="btn primary" onClick={add}>
                {target ? '开通此会话' : '选择账号和会话'}
              </button>
            )}
          </div>
        )}
      </div>
      {edit && (
        <Settings
          initial={edit}
          data={data}
          close={() => configure(null)}
          saved={(r: any) => {
            configure(null);
            switchSource(r.source);
            choose(r);
            load();
          }}
        />
      )}
    </div>
  );
}

function Conversation({ data, room: r, load, configure, back }: any) {
  const [messages, update] = useState<any[]>([]),
    [busy, wait] = useState(false),
    [more, setMore] = useState(false),
    [quote, reply] = useState<any>(),
    [text, edit] = useState(''),
    [hint, setHint] = useState('');
  const list = useRef<HTMLDivElement>(null),
    pending = useRef<any>(null),
    serial = useRef(0);
  const path = base + '/' + r.id;
  const refresh = async (before?: string) => {
    const n = ++serial.current;
    try {
      const { messages: rows } = await api.get(path + (before ? '?before=' + before : ''));
      if (n !== serial.current) return;
      const node = list.current,
        height = node?.scrollHeight || 0,
        scroll = node?.scrollTop || 0,
        atBottom = !node || height - scroll - node.clientHeight < 70;
      if (before || !messages.length) setMore(rows.length === 80);
      update((old) => {
        if (before) return [...rows, ...old];
        if (!old.length || !rows.length) return rows;
        const cut = old.findIndex((m) => m.id === rows[0].id);
        return cut > 0 ? [...old.slice(0, cut), ...rows] : rows;
      });
      requestAnimationFrame(() => {
        if (node && (atBottom || before))
          node.scrollTop = before ? node.scrollHeight - height + scroll : node.scrollHeight;
      });
    } catch (e) {
      showError(e);
    }
  };
  useEffect(() => {
    refresh();
  }, [r.seq, r.version]);
  useRealtime('dialog.updated', (d: any) => {
    if (d.room === r.id) refresh();
  });
  useFallbackPoll(() => refresh(), 9000);
  useRealtime('reconnected', () => refresh());
  const mine = r.assignee === data.me,
    enabled = !['monitor', 'off'].includes(r.mode),
    ai = ['assist', 'auto'].includes(r.mode);
  const agent = (id: string) => data.agents.find((a: any) => a.id === id)?.name || '成员';
  const source = data.sources.find((s: any) => s.id === r.source);
  const canSend = !!source && enabled && mine && (r.kind !== 'private' || r.received === r.version);
  const act = async (action: string, extra: any = {}) => {
    if (busy) return;
    wait(true);
    try {
      const res = await api.post(path, { action, ...extra });
      if (action === 'lead') toast('线索已保存，可在线索收件箱查看', 'ok');
      if (action === 'suggest' || action === 'topic') {
        edit(res.text);
        setHint(res.grounded ? '依据已发布知识，请核对后发送' : '模型草稿，请核对后发送');
      }
      if (action === 'send') {
        if (res.state === 'sent' || res.state === 'simulated') {
          edit('');
          reply(undefined);
          setHint('');
        } else toast(receipts[res.state] || '请核查平台接收状态', 'err');
        if (res.state !== 'sending') pending.current = undefined;
      }
      await Promise.all([load(), refresh()]);
    } catch (e) {
      showError(e);
    } finally {
      wait(false);
    }
  };
  function send() {
    const value = text.trim();
    if (!canSend || !value) return;
    const prev = pending.current;
    if (!prev || prev.text !== value || prev.reply !== quote?.id)
      pending.current = { text: value, reply: quote?.id, client_id: clientId() };
    if (confirm('通过 ' + source?.name + ' 发送至「' + r.name + '」？')) act('send', pending.current);
  }
  return (
    <section className="dc-main">
      <header>
        <div className="row">
          <button className="btn sm dc-back" onClick={back}>
            ‹ 列表
          </button>
          <strong>{r.name}</strong>
          <span className="dc-tag">{modes[r.mode]}</span>
          {r.waiting && <em>等待人工接管</em>}
          <span className="grow" />
          {data.admin && (
            <button
              className="btn sm"
              onClick={() => configure({ ...r, mode: r.mode === 'off' ? 'monitor' : r.mode })}
            >
              设置
            </button>
          )}
          {data.admin && r.mode !== 'off' && (
            <button
              className="btn sm danger"
              disabled={busy}
              onClick={() =>
                confirm('停止此会话的接收与发送？已启用的群仍按原白名单监听线索。') && act('off')
              }
            >
              停用
            </button>
          )}
        </div>
        <small>
          {channel(r)} · {source?.name || '账号已移除'} · {r.kind === 'private' ? '私聊' : '群聊'} {r.peer} ·{' '}
          {r.assignee ? agent(r.assignee) + ' 接待中' : '未认领'}
        </small>
        <div className="row">
          {enabled && (!r.assignee || data.admin) && !mine && (
            <button disabled={busy} className="btn sm primary" onClick={() => act('claim')}>
              人工接管
            </button>
          )}
          {mine && (
            <>
              <button
                disabled={busy}
                className="btn sm"
                onClick={() => {
                  if (r.mode !== 'auto' || confirm('确认恢复 AI 自动接待？')) act('release');
                }}
              >
                结束接管
              </button>
              <select
                disabled={busy}
                value=""
                aria-label="转交会话"
                onChange={(e) => act('transfer', { agent: e.target.value })}
              >
                <option value="">转交给…</option>
                {data.agents
                  .filter((a: any) => a.id !== data.me)
                  .map((a: any) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
              </select>
            </>
          )}
          {r.mode !== 'off' && (
            <select
              aria-label="设置跟进提醒"
              value=""
              disabled={busy}
              onChange={(e) => act('remind', { minutes: Number(e.target.value) })}
            >
              <option value="">
                {r.remind ? '提醒 ' + stamp(r.remind * 1000) : r.due ? '跟进时间已到' : '跟进提醒'}
              </option>
              <option value="15">15 分钟后</option>
              <option value="60">1 小时后</option>
              <option value="1440">明天此时</option>
              <option value="0">清除提醒</option>
            </select>
          )}
          {r.seq > (r.read || 0) && (
            <button className="btn sm" disabled={busy} onClick={() => act('read')}>
              标为已读
            </button>
          )}
        </div>
      </header>
      <div ref={list} className="dc-log">
        {more && (
          <button className="btn sm" onClick={() => refresh(messages[0].id)}>
            更早的消息
          </button>
        )}
        {!messages.length && <div className="dc-empty">等待新消息 · 不回溯开通前的聊天记录</div>}
        {messages.map((m) => (
          <article className={'dc-event ' + (m.role === 'in' ? '' : 'own')} key={m.id}>
            <small>
              {m.role === 'in' ? m.name || m.author : m.role === 'ai' ? 'AI 客服' : agent(m.actor)} ·{' '}
              {stamp(m.ts_ms)}
            </small>
            <div className="dc-bubble">
              {m.quote && <blockquote>{m.quote}</blockquote>}
              {m.file && <FileImage token={getToken()!} id={m.file} />}
              {m.photo && !m.file && !m.error && <small>正在处理图片…</small>}
              {m.text}
              {m.analysis && (
                <div className="dc-ocr">
                  <b>图片识别</b>
                  {m.analysis}
                </div>
              )}
              {m.error && <small>{m.error}</small>}
              {m.vision_error && <small>图片识别失败，请检查模型和额度</small>}
            </div>
            {m.role === 'in' ? (
              <div className="row">
                {enabled && <button onClick={() => reply(m)}>引用回复</button>}
                <button disabled={busy||m.lead} onClick={() => act('lead', { message: m.id })}>
                  {m.lead ? '已建线索' : '创建线索'}
                </button>
              </div>
            ) : (
              <small>{receipts[m.state==='sending' && Date.now()-m.ts_ms>45000?'unknown':m.state]}</small>
            )}
          </article>
        ))}
      </div>
      <footer>
        {ai && (
          <div className="row">
            <button disabled={busy} className="btn sm" onClick={() => act('suggest')}>
              ✧ 生成回复草稿
            </button>
            {r.kind === 'group' && (
              <button disabled={busy} className="btn sm" onClick={() => act('topic')}>
                建议讨论话题
              </button>
            )}
            <small>{hint}</small>
          </div>
        )}
        {quote && (
          <div className="row">
            <small>
              引用 {quote.name} · {quote.text.slice(0, 50) || '[图片]'}
            </small>
            <button className="btn sm" onClick={() => reply(undefined)}>
              取消引用
            </button>
          </div>
        )}
        {enabled ? (
          <>
            <textarea
              maxLength={2000}
              rows={3}
              disabled={busy}
              value={text}
              onChange={(e) => {
                edit(e.target.value);
                setHint('');
              }}
              placeholder="输入回聊内容…"
            />
            <div className="row">
              <small>
                {!mine ? '人工接管后才能发送' : !canSend ? '请等待对方先发消息' : '发送前请核对账号及会话'}
              </small>
              <span className="grow" />
              <button className="btn primary" disabled={!canSend || busy || !text.trim()} onClick={send}>
                确认发送
              </button>
            </div>
          </>
        ) : (
          <small>{r.mode === 'off' ? '此会话已停用' : '仅监听模式 · 请联系管理员开通回复权限'}</small>
        )}
      </footer>
    </section>
  );
}
