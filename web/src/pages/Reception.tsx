import { useEffect, useRef, useState } from 'react';
import { api, copyText, fmtTime, showError, toast } from '../api';
import { Badge, ErrorBox, Loading, useLoad } from '../components/ui';
import { Icon } from '../components/icons';
import './reception.css';

const path = '/api/webchat/reception';
const fields = [
  ['app_id', 'AppID（AgentId）', '自建应用的数字 AgentId'],
  ['app_secret', 'AppSecret', '自建应用的 Secret'],
  ['token', '回调 Token', '1 至 32 位字母或数字'],
  ['aes_key', 'EncodingAESKey', '43 位回调加密密钥'],
] as const;
type Agent = { id: string; email: string };
type Binding = { agent: string; userid: string };
type Config = {
  can_manage: boolean;
  enabled: boolean;
  configured: boolean;
  agents: Agent[];
  bindings: Binding[] | null;
  corp_id: string | null;
  masked: Record<string, string>;
  callback: string;
  status?: { error: string; at: number };
};

export default function Reception() {
  const { data, loading, error, reload } = useLoad<Config>(() => api.get(path));
  if (loading) return <Loading />;
  if (!data || error) return <ErrorBox msg={error} onRetry={reload} />;
  return data.can_manage ? <Form initial={data} /> : null;
}

function Form({ initial }: { initial: Config }) {
  const focus = location.hash.includes('reception=1');
  const ref = useRef<HTMLElement>(null);
  const [open, setOpen] = useState(focus);
  const [config, setConfig] = useState(initial);
  const [enabled, enable] = useState(initial.enabled);
  const [corp, setCorp] = useState(initial.corp_id || '');
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [rows, setRows] = useState<Binding[]>(
    initial.bindings || [{ agent: initial.agents[0]?.id || '', userid: '' }],
  );
  const [busy, setBusy] = useState('');
  const [dirty, setDirty] = useState(false);
  const [target, setTarget] = useState(initial.bindings?.[0]?.agent || '');
  const url = location.origin + config.callback;
  useEffect(() => {
    if (focus) ref.current?.scrollIntoView({ block: 'start' });
  }, [focus]);
  const edit = (i: number, patch: Partial<Binding>) => {
    setRows(rows.map((r, j) => (j === i ? { ...r, ...patch } : r)));
    setDirty(true);
  };
  const submit = async (mode: 'save' | 'test' | 'reset') => {
    if (mode === 'reset' && !confirm('清除企业微信凭据和所有成员绑定，停止企业微信接待？')) return;
    setBusy(mode);
    try {
      if (mode === 'test') {
        await api.post(path + '/test', { agent: target });
        toast('企业微信已接受测试消息，请在应用会话中确认收信', 'ok');
        return;
      }
      const next =
        mode === 'reset'
          ? await api.del<Config>(path)
          : await api.put<Config>(path, {
              provider: 'wecom',
              enabled,
              corp_id: corp,
              bindings: rows,
              ...keys,
            });
      setConfig(next);
      setCorp(next.corp_id || '');
      enable(next.enabled);
      setKeys({});
      setRows(next.bindings || [{ agent: next.agents[0]?.id || '', userid: '' }]);
      setTarget(next.bindings?.[0]?.agent || '');
      setDirty(false);
      toast(mode === 'reset' ? '已清除企业微信配置' : '接待配置已保存', 'ok');
    } catch (e) {
      showError(e);
    } finally {
      setBusy('');
    }
  };
  return (
    <section className="card mb wc-reception" aria-label="客服接待对接" ref={ref}>
      <div className="row">
        <h3>
          <Icon name="chat" size={17} /> 客服接待对接
        </h3>
        <Badge tone={config.enabled ? 'green' : 'gray'}>
          {config.enabled ? '企业微信已启用' : config.configured ? '已停用' : '未配置'}
        </Badge>
        <span className="grow" />
        <button className="btn sm" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? '收起' : '配置接待'}
        </button>
      </div>
      <p className="muted small">
        在企业微信自建应用中接收待人工会话，直接输入指令认领、回复或转接。适用于当前租户的全部客服站点。
      </p>
      {config.status?.error && (
        <div className="alert warn">
          上次推送异常 · {fmtTime(config.status.at)} · {config.status.error}
        </div>
      )}
      {open && (
        <fieldset disabled={!!busy}>
          <div className="wc-tabs" role="group" aria-label="接待应用">
            <button aria-pressed="true">企业微信</button>
            <button disabled>Signal APP · 待开放</button>
          </div>
          <div className="wc-line">
            <strong>自建应用</strong>
            <label className="wc-enabled">
              <input
                type="checkbox"
                checked={enabled}
                onChange={(e) => {
                  enable(e.target.checked);
                  setDirty(true);
                }}
              />
              启用企业微信接待
            </label>
          </div>
          <p className="muted small">
            在企业微信管理后台创建自建应用，设置成员可见范围及企业可信
            IP。保存后只显示凭据首尾，留空沿用。更换应用时请重新填写对应凭据。
          </p>
          <div className="grid2" onChange={() => setDirty(true)}>
            <label>
              企业 ID（CorpID）
              <input
                autoComplete="off"
                placeholder="我的企业 → 企业信息"
                value={corp}
                onChange={(e) => setCorp(e.target.value)}
              />
            </label>
            {fields.map(([key, label, hint]) => (
              <label key={key}>
                {label}
                <input
                  type={key === 'app_id' ? 'text' : 'password'}
                  autoComplete="new-password"
                  data-lpignore="true"
                  placeholder={config.masked[key] || hint}
                  value={keys[key] || ''}
                  onChange={(e) => setKeys({ ...keys, [key]: e.target.value })}
                />
              </label>
            ))}
            <div>
              <label htmlFor="wc-url">接收消息服务器 URL</label>
              <div className="row">
                <output id="wc-url">{url}</output>
                <button className="btn" onClick={() => copyText(url)}>
                  复制地址
                </button>
              </div>
            </div>
          </div>
          <p className="muted small">
            先在这里保存，再将 URL 和相同的 Token、EncodingAESKey 填入应用的「接收消息」。停用时也能验证
            URL。
          </p>
          <div className="wc-line">
            <strong>客服账号绑定</strong>
            <button
              className="btn sm"
              disabled={rows.length >= config.agents.length}
              onClick={() => {
                setRows([
                  ...rows,
                  {
                    agent: config.agents.find((a) => !rows.some((r) => r.agent === a.id))?.id || '',
                    userid: '',
                  },
                ]);
                setDirty(true);
              }}
            >
              ＋ 添加客服
            </button>
          </div>
          {rows.map((r, i) => (
            <div className="wc-binding" key={i}>
              <select
                aria-label={'客服账号 ' + (i + 1)}
                value={r.agent}
                onChange={(e) => edit(i, { agent: e.target.value })}
              >
                {config.agents.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.email}
                  </option>
                ))}
              </select>
              <input
                aria-label={'成员 UserID ' + (i + 1)}
                value={r.userid}
                autoComplete="off"
                onChange={(e) => edit(i, { userid: e.target.value })}
                placeholder="企业微信通讯录中的成员 UserID"
              />
              <button
                className="btn sm"
                disabled={rows.length === 1}
                onClick={() => {
                  setRows(rows.filter((_, j) => j !== i));
                  setDirty(true);
                }}
              >
                移除
              </button>
            </div>
          ))}
          <p className="muted small">
            待人工消息通知所有绑定成员，认领后仅通知负责人。仅绑定可查看访客消息的客服，核对 UserID
            后再启用。
          </p>
          <div className="btn-row mt">
            <button className="btn primary" onClick={() => submit('save')}>
              保存接待配置
            </button>
            {config.configured && (
              <>
                <select aria-label="测试接收人" value={target} onChange={(e) => setTarget(e.target.value)}>
                  {config.bindings?.map((b) => (
                    <option key={b.agent} value={b.agent}>
                      {b.userid}
                    </option>
                  ))}
                </select>
                <button className="btn" disabled={dirty || !target} onClick={() => submit('test')}>
                  发送测试消息
                </button>
                <button className="btn ghost" onClick={() => submit('reset')}>
                  清除配置
                </button>
              </>
            )}
          </div>
          <div className="wc-help">
            <strong>直接回复文字或图片</strong>
            <div>
              收到访客消息后 5
              分钟内，仅有一位访客时可直接回复，首次回复会自动认领。多位访客同时咨询时，先进入指定会话。
            </div>
            <div>进入 编号　·　当前　·　退出</div>
            <div>固定会话后，文字和图片始终发给该访客，直到退出、转接或结束。退出会保留认领。</div>
            <div>
              帮助　·　列表　·　查看 编号　·　认领 编号　·　回复 编号 内容　·　转接 编号 UserID　·　结束
              编号
            </div>
            <code>回复 12ab34cd 您好，请问需要什么帮助？</code>
            <div>请替换为通知中的编号。访客图片会上传至企业微信临时素材，客服发图经 S3C 存储后送达。</div>
          </div>
        </fieldset>
      )}
    </section>
  );
}
