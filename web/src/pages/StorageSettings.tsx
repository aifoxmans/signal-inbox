import { useState } from 'react';
import { api, showError, toast } from '../api';
import { Badge, ErrorBox, Loading, useLoad } from '../components/ui';
import { Icon } from '../components/icons';

const path = '/api/s3c-settings';
type Storage = {
  can_manage: boolean;
  configured: boolean;
  source: 'env' | 'tenant' | 'none';
  base_url: string;
  base_urls: string[];
  bucket: string;
  prefix: string;
};
export default function StorageSettings() {
  const { data, loading, error, reload } = useLoad<Storage>(() => api.get(path));
  if (loading) return <Loading />;
  if (error || !data) return <ErrorBox msg={error} onRetry={reload} />;
  if (!data.can_manage) return null;
  return <StorageForm key={JSON.stringify(data)} initial={data} refresh={reload} />;
}
function StorageForm({ initial, refresh }: { initial: Storage; refresh: () => void }) {
  const [base, setBase] = useState(initial.base_url);
  const [bucket, setBucket] = useState(initial.bucket);
  const [prefix, setPrefix] = useState(initial.prefix);
  const [token, setToken] = useState('');
  const [busy, setBusy] = useState('');
  const [tested, setTested] = useState(false);
  const custom = initial.source === 'tenant';
  const submit = async (mode: 'save' | 'probe' | 'reset') => {
    if (
      mode === 'reset' &&
      !confirm('删除当前租户的 S3C 配置并恢复服务器默认值？请先确认默认凭据可读取历史附件。')
    )
      return;
    if (
      mode === 'save' &&
      custom &&
      (base !== initial.base_url ||
        bucket.trim() !== initial.bucket ||
        prefix.trim() !== initial.prefix ||
        token.trim()) &&
      !confirm('更新配置后不会迁移已有文件。请确认新凭据仍有历史文件的读取和清理权限。')
    )
      return;
    setBusy(mode);
    setTested(false);
    const payload = { base_url: base, bucket: bucket.trim(), prefix: prefix.trim(), token: token.trim() };
    try {
      if (mode === 'probe') {
        await api.post(path + '/test', payload);
        setTested(true);
      } else {
        if (mode === 'reset') await api.del(path);
        else await api.put(path, payload);
        setToken('');
        refresh();
        toast(mode === 'reset' ? '已恢复服务器默认配置' : 'S3C 配置已保存', 'ok');
      }
    } catch (e) {
      showError(e);
    } finally {
      setBusy('');
    }
  };
  return (
    <section className="card mb" aria-label="S3C 附件存储">
      <h3>
        <Icon name="inbox" size={17} /> S3C 附件存储{' '}
        <Badge tone={initial.configured ? 'green' : 'orange'}>
          {!initial.configured ? (custom ? '需要重新配置' : '未配置') : custom ? '租户配置' : '服务器默认'}
        </Badge>
      </h3>
      <p className="muted small">
        Web 客服和渠道会话共用此配置。文件通过签名直传存储端，Token 加密保存，仅在服务端使用。
      </p>
      <fieldset
        disabled={!!busy}
        style={{ border: 0, margin: 0, padding: 0, minWidth: 0 }}
        onChange={() => setTested(false)}
      >
        <div className="grid2">
          <div style={{ minWidth: 0 }}>
            <label htmlFor="s3c-base">控制 API 地址</label>
            <select id="s3c-base" value={base} onChange={(e) => setBase(e.target.value)}>
              {!initial.base_urls.includes(base) && (
                <option disabled value={base}>
                  请选择已授权的地址
                </option>
              )}
              {initial.base_urls.map((u) => (
                <option key={u} value={u}>
                  {u}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="s3c-token">S3C Token</label>
            <input
              id="s3c-token"
              type="password"
              autoComplete="new-password"
              data-lpignore="true"
              data-1p-ignore="true"
              value={token}
              onChange={(e) => setToken(e.target.value)}
              placeholder={
                custom && base === initial.base_url && initial.configured
                  ? '留空保留当前 Token'
                  : '填写租户专用 Token，无需 Bearer 前缀'
              }
            />
          </div>
          <div>
            <label htmlFor="s3c-bucket">逻辑桶</label>
            <input
              id="s3c-bucket"
              value={bucket}
              onChange={(e) => setBucket(e.target.value)}
              placeholder="assets"
            />
          </div>
          <div>
            <label htmlFor="s3c-prefix">对象前缀</label>
            <input
              id="s3c-prefix"
              value={prefix}
              onChange={(e) => setPrefix(e.target.value)}
              placeholder="signal-inbox"
            />
          </div>
        </div>
        {tested && (
          <div role="status" className="small mt">
            签名测试通过，测试会话已取消，未上传文件。
          </div>
        )}
        <div className="btn-row mt">
          <button className="btn primary" onClick={() => submit('save')}>
            {busy === 'save' ? '保存中…' : '保存 S3C'}
          </button>
          <button className="btn" onClick={() => submit('probe')}>
            {busy === 'probe' ? '测试中…' : '测试签名'}
          </button>
          {custom && (
            <button className="btn ghost" onClick={() => submit('reset')}>
              恢复服务器默认
            </button>
          )}
        </div>
      </fieldset>
    </section>
  );
}
