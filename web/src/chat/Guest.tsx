import React, { useEffect, useRef, useState } from 'react';
import { Bubble, clientId, request, upload } from './shared';
import './chat.css';
const languages = {
  zh: [
    '在线客服',
    '你好，有什么可以帮你？',
    '转人工',
    '输入消息…',
    '发送',
    '暂时无人在线，请留言，我们会在这里回复。',
    '联系方式（选填）',
    '正在等待人工客服',
    '已结束，发送消息可重新咨询',
    '智能助手',
    '人工客服',
    '重试',
    '更早的消息',
    '访客',
    '已读',
    '图片',
    '连接中…',
  ],
  tw: [
    '線上客服',
    '你好，有什麼可以幫你？',
    '轉人工',
    '輸入訊息…',
    '傳送',
    '暫時無人在線，請留言，我們會在這裡回覆。',
    '聯絡方式（選填）',
    '正在等候客服',
    '對話結束，傳送訊息可重新諮詢',
    '智慧助理',
    '客服人員',
    '重試',
    '更早的訊息',
    '訪客',
    '已讀',
    '圖片',
    '連線中…',
  ],
  en: [
    'Support',
    'Hi! How can we help?',
    'Talk to a person',
    'Write a message…',
    'Send',
    'Our team is away. Leave a message and check back here for a reply.',
    'Contact details (optional)',
    'Waiting for an agent',
    'Chat ended. Send a message to start again.',
    'AI assistant',
    'Agent',
    'Retry',
    'Earlier messages',
    'Guest',
    'Read',
    'Image',
    'Connecting…',
  ],
};
const site = location.pathname.split('/')[2],
  parentOrigin = new URLSearchParams(location.search).get('embed') || '';
const embedded = window.parent !== window;
const storageKey = 'sc:' + site + ':' + parentOrigin;
function post(type: string, data?: any) {
  if (embedded && parentOrigin) window.parent.postMessage({ type, data }, parentOrigin);
}
function cached() {
  try {
    return localStorage.getItem(storageKey);
  } catch {
    return null;
  }
}
function cache(value: string) {
  try {
    if (value) localStorage.setItem(storageKey, value);
    else localStorage.removeItem(storageKey);
  } catch {}
}
export default function Guest() {
  const [config, setConfig] = useState<any>({}),
    [token, setToken] = useState(''),
    [state, setState] = useState<any>({}),
    [messages, setMessages] = useState<any[]>([]);
  const [body, setBody] = useState(''),
    [contact, setContact] = useState(''),
    [busy, setBusy] = useState(false),
    [error, setError] = useState(''),
    [visible, setVisible] = useState(!embedded),
    [failed, setFailed] = useState<any>(null);
  const [more, setMore] = useState(false);
  const end = useRef<HTMLDivElement>(null),
    sync = useRef<() => void>(() => {}),
    active = useRef(''),
    last = useRef('');
  const lang =
    config.lang === 'auto' || !config.lang
      ? /zh/i.test(navigator.language)
        ? /tw|hk|hant/i.test(navigator.language)
          ? 'tw'
          : 'zh'
        : 'en'
      : config.lang;
  const l = languages[lang as keyof typeof languages] || languages.zh;
  useEffect(() => {
    let cancelled = false,
      page = location.href,
      chain = Promise.resolve();
    function start(identity?: any, reset = false) {
      chain = chain
        .then(async () => {
          if (cancelled) return;
          setError('');
          setState({});
          setMessages([]);
          setBody('');
          setContact('');
          setFailed(null);
          setToken('');
          active.current = '';
          last.current = '';
          if (reset || identity) {
            const previous = cached();
            cache('');
            if (previous) await request('/logout', previous, {}).catch(() => {});
          }
          const init = {
            site,
            identity,
            page,
            lang: navigator.language,
            platform: embedded ? 'web' : 'h5',
            origin: parentOrigin,
          };
          let r;
          try {
            r = await request('/session', '', { ...init, resume: cached() });
          } catch (e: any) {
            if (e.status !== 401 || identity) throw e;
            r = await request('/session', '', init);
          }
          if (cancelled) return;
          setConfig(r.site);
          document.title = r.site.name;
          post('color', r.site.color);
          cache(r.token);
          active.current = r.token;
          setToken(r.token);
        })
        .catch((e) => {
          if (!cancelled) setError(e.message);
        });
    }
    function fitViewport() {
      if (!embedded)
        document.documentElement.style.setProperty(
          '--chat-height',
          (window.visualViewport?.height || innerHeight) + 'px',
        );
    }
    fitViewport();
    window.visualViewport?.addEventListener('resize', fitViewport);
    function receive(e: MessageEvent) {
      if (!embedded || e.origin !== parentOrigin || e.source !== window.parent) return;
      const { type, data } = e.data || {};
      if (type === 'init') {
        page = data.page;
        setVisible(data.visible);
        start();
      }
      if (type === 'identify') start(data);
      if (type === 'logout') start(undefined, true);
      if (type === 'visible') setVisible(!!data);
    }
    if (embedded) {
      window.addEventListener('message', receive);
      request('/config/' + site)
        .then((s) => {
          if (cancelled) return;
          if (!s.origins.includes(parentOrigin)) throw Error('Domain not allowed');
          post('ready');
        })
        .catch((e) => setError(e.message));
    } else start();
    return () => {
      cancelled = true;
      window.visualViewport?.removeEventListener('resize', fitViewport);
      window.removeEventListener('message', receive);
    };
  }, []);
  useEffect(() => {
    if (!token) return;
    let stopped = false,
      ws: WebSocket | undefined,
      timer = 0,
      loading = false,
      again = false;
    async function refresh() {
      if (loading) {
        again = true;
        return;
      }
      loading = true;
      try {
        const after = last.current;
        const data = await request('/messages' + (after ? '?after=' + after : ''), token);
        if (stopped) return;
        if (!after) setMore(data.messages.length >= 80);
        if (after && data.messages.length === 80) again = true;
        if (data.messages.length) {
          last.current = data.messages.at(-1).id;
          setMessages((prev) => (after ? [...prev, ...data.messages] : data.messages));
        }
        setState(data);
        post('unread', data.unread);
        if (!again && data.unread && visible && !document.hidden)
          await request('/read', token, { conversation: data.conversation, seq: data.seq });
      } catch (e: any) {
        if (!stopped) {
          setError(e.message);
          if (e.status === 401) {
            cache('');
            setToken('');
            setMessages([]);
            active.current = '';
          }
        }
      } finally {
        loading = false;
        if (!stopped && again) {
          again = false;
          refresh();
        }
      }
    }
    function connect() {
      ws = new WebSocket(location.origin.replace(/^http/, 'ws') + '/ws/webchat');
      ws.onopen = () => ws?.send(token);
      ws.onmessage = refresh;
      ws.onclose = () => {
        if (!stopped) timer = window.setTimeout(connect, 4000);
      };
    }
    sync.current = refresh;
    refresh();
    connect();
    const poll = setInterval(() => {
      if (ws?.readyState !== 1) refresh();
    }, 5000);
    document.addEventListener('visibilitychange', refresh);
    return () => {
      stopped = true;
      clearInterval(poll);
      clearTimeout(timer);
      ws?.close();
      document.removeEventListener('visibilitychange', refresh);
    };
  }, [token, visible]);
  useEffect(() => {
    end.current?.scrollIntoView();
  }, [messages.at(-1)?.id, visible, state.status]);
  async function send(data: any, file?: File) {
    if (busy || !token) return;
    setBusy(true);
    setError('');
    setFailed(null);
    try {
      if (file && !data.file) data.file = await upload(file, token);
      await request('/messages', token, data);
      if (active.current === token) {
        setBody('');
        setContact('');
        sync.current();
      }
    } catch (e: any) {
      if (active.current === token) {
        setError(e.message);
        setFailed({ data, file });
      }
    } finally {
      setBusy(false);
    }
  }
  const status = state.status,
    offline = status === 'offline' || (status === 'waiting' && !state.online);
  const submit = () => {
    if (body.trim()) send({ text: body, contact, client_id: clientId() });
  };
  return (
    <main className="sc-guest" style={{ '--accent': config.color } as React.CSSProperties}>
      <header>
        {config.logo ? <img src={config.logo} referrerPolicy="no-referrer" /> : <b>✦</b>}
        <div>
          <strong>{config.name || l[0]}</strong>
          <small>
            {!token ? l[16] : status === 'human' ? l[10] : status === 'ai' || !status ? l[9] : l[0]}
          </small>
        </div>
        {embedded && (
          <button aria-label="Close" onClick={() => post('close')}>
            ×
          </button>
        )}
      </header>
      <div className="sc-log" aria-live="polite">
        {more && (
          <button
            className="sc-link"
            onClick={async () => {
              const data = await request('/messages?before=' + messages[0].id, token);
              if (token === active.current) {
                setMore(data.messages.length === 80);
                setMessages((m) => [...data.messages, ...m]);
              }
            }}
          >
            {l[12]}
          </button>
        )}
        {!more && (
          <article className="sc-line">
            <div>{config.welcome || l[1]}</div>
          </article>
        )}
        {messages.map((m) => (
          <Bubble
            key={m.id}
            m={m}
            visitor
            token={token}
            read={state.conversation === m.conversation ? state.read : 0}
            labels={{ guest: l[13], agent: l[10], read: l[14] }}
          />
        ))}
        {['offline', 'waiting', 'closed'].includes(status) && (
          <p className="sc-note">{offline ? config.offline || l[5] : status === 'waiting' ? l[7] : l[8]}</p>
        )}
        <div ref={end} />
      </div>
      {error && (
        <div role="alert" className="sc-error">
          {error}{' '}
          <button onClick={() => (failed ? send(failed.data, failed.file) : location.reload())}>
            {l[11]}
          </button>
        </div>
      )}
      <footer>
        {offline && <input placeholder={l[6]} value={contact} onChange={(e) => setContact(e.target.value)} />}
        <div>
          <label className="sc-link">
            {l[15]}
            <input
              type="file"
              hidden
              accept="image/png,image/jpeg,image/webp"
              disabled={!token || busy}
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) send({ client_id: clientId(), contact }, file);
                e.target.value = '';
              }}
            />
          </label>
          {(!status || status === 'ai' || status === 'closed') && (
            <button
              className="sc-link"
              disabled={!token || busy}
              onClick={() => send({ text: l[2], human: true, client_id: clientId() })}
            >
              {l[2]}
            </button>
          )}
        </div>
        <div>
          <textarea
            rows={2}
            disabled={!token || busy}
            placeholder={l[3]}
            value={body}
            onChange={(e) => setBody(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                submit();
              }
            }}
          />
          <button disabled={!body.trim() || busy} onClick={submit}>
            {l[4]}
          </button>
        </div>
      </footer>
    </main>
  );
}
