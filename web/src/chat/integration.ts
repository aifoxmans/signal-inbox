// These strings can be shared externally. Never pass the site's settings object.
export const isSiteId = (value: string) => /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(value);

export function guideUrl(site?: string) {
  const url = new URL('/docs/webchat/', location.origin);
  if (site && isSiteId(site)) url.searchParams.set('site', site);
  return url.href;
}

export function integrationPrompt(site: string, target?: string) {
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
    target === '会员签名'
      ? '基于已有登录态实现业务后端签名、访客端识别、退出和账号切换。'
      : '默认匿名接入，会员识别仅通过业务后端签名。',
    '保留现有业务逻辑。不要索取、输出或提交任何密钥。',
    '请给出修改文件、域名或 AppID 配置、验证结果和待实测项。未经授权不要部署或向真实访客发消息。',
  ].join('\n');
}
