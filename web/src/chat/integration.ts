// These strings can be shared externally. Never pass the site's settings object.
export const isSiteId = (value: string) => /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(value);

export type IdentityMode = 'ask' | 'member' | 'anonymous';
export function guideUrl(site?: string, mode: IdentityMode = 'ask') {
  const url = new URL('/docs/webchat/', location.origin);
  if (site && isSiteId(site)) url.searchParams.set('site', site);
  if (mode !== 'ask') url.searchParams.set('identity', mode);
  return url.href;
}

export function integrationPrompt(site: string, target?: string, mode: IdentityMode = 'ask') {
  const id = isSiteId(site) ? site : 'SITE_ID（待提供）';
  return [
    '请为当前项目接入 Signal Inbox 在线客服' +
      (target ? '，目标为' + target : '，请按项目类型选择入口') +
      '。',
    '客服服务地址 ' + location.origin,
    '公开站点 ID ' + id,
    '请先读取 AI 接入说明 ' + location.origin + '/docs/webchat-ai.md',
    '完整接口与代码示例 ' + location.origin + '/docs/webchat.md',
    '将示例客服根地址和独立的 SITE_ID 占位符替换为上述值。若无法访问文档，请让我提供 Markdown 文件。',
    mode === 'member' || target === '会员签名'
      ? '身份方式已选择会员签名。对接业务登录态，实现已鉴权的 POST /api/support/identity（或复用现有路由）。CHAT_SITE_ID 使用上述公开 ID，CHAT_SECRET 仅从业务后端环境读取。按文档签发一次性 HMAC-SHA256 凭据，前端调用 identify，退出和切换账号调用 logout。验证跨端续聊和账号隔离，不得静默降级为匿名或将凭据放入 H5 链接。'
      : mode === 'anonymous'
        ? '身份方式已选择匿名接入。保留匿名续聊，无需接入会员签名或申请密钥。'
        : '接入前先确认身份方式，提供「会员签名」和「匿名接入」两个选项。已有登录体系的业务系统推荐会员签名。不要自行假定匿名。',
    '保留现有业务逻辑。不要索取、输出或提交任何密钥。',
    '请给出修改文件、域名或 AppID 配置、验证结果和待实测项。未经授权不要部署或向真实访客发消息。',
  ].join('\n');
}
