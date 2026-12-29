# Signal Inbox · AI 编程助手接入任务

目标是在现有项目中接入在线客服访客入口。先阅读项目结构和同域的 [完整接口说明](/docs/webchat.md)，离线时读取同目录的 `webchat.md`。按目标平台选择一种入口。保留现有登录流程、页面布局、路由和构建方式。

## 输入

- 客服根地址 `https://support.example.com`，替换为实际部署的客服来源，末尾不含斜线。如果通过 URL 读取本文件，可使用该 URL 的来源。
- 公开站点标识 `SITE_ID`，由站点管理员提供。不要编造 ID 或使用其他站点。
- 目标为网站悬浮窗、H5、微信小程序或支付宝小程序。未指定时依据工程判断。
- 无需管理后台账号、Token、签名密钥或 AppSecret。缺少实际配置时使用占位符，列出待填项目，不索要任何密钥明文。

## 先选择访客身份

遵循接入指令中已选择的身份方式。若未指定，先请业务方二选一，确认后再实现。交付时注明所选方式。

- **会员签名**（推荐已有登录体系的业务系统）。确认登录态来源、稳定的会员 ID 字段和业务后端签发路由（建议 `POST /api/support/identity`）。在业务后端配置 `CHAT_SITE_ID` 和仅服务端可读的 `CHAT_SECRET`。按完整指南的「会员签名」实现后端签发、前端识别、退出和账号切换。缺少后端时列出待接接口，不能在客户端签名或擅自改成匿名。独立 H5 和二维码仅支持匿名，会员场景请选网站挂件或原生 SDK。
- **匿名接入**。直接使用访客端入口并验证刷新续聊，无需签名路由或密钥。

可填写的接入信息为「目标平台 ___，访客身份（会员签名 / 匿名接入）___，公开站点 ID ___，会员 ID 字段 ___，签发接口路径 ___」。最后两项只在会员模式填写。不要在表单或提示词中填入凭据。

## 选择接入方式

1. 网站或移动 Web 在全局布局引入一次以下脚本。先让管理员在站点登记实际网页来源（协议、域名和非默认端口）。若存在 CSP，放行客服来源的 script-src 和 frame-src。

```html
<script async src="https://support.example.com/widget.js" data-site-id="SITE_ID"></script>
```

2. 自定义按钮可给脚本加 `data-button="hidden"`。先判断 `window.SignalChat` 是否存在，否则监听一次 `signalchat:ready`。可调用 `open()`、`close()`，`on('unread', handler)` 的返回值用于取消订阅。不要杜撰 npm 包、事件、Promise 返回值或自行访问 iframe 内部状态。
3. 独立 H5 或二维码使用 `https://support.example.com/chat/SITE_ID`。链接只包含公开站点 ID，不附加会员凭据。
4. 小程序按目标下载同一客服服务的 [微信 SDK](/sdk/wechat.zip) 或 [支付宝 SDK](/sdk/alipay.zip)。完整复制 signal 目录，合并 pages、usingComponents 与应用生命周期，不覆盖宿主配置。signal/config.js 导出 `{siteId, baseUrl, appId}`。登记真实 AppID，配置 HTTPS、WSS 与存储白名单。示例见包内 pages/home 和 README.md。
5. 自建界面才使用 `/api/public/chat` 访客协议。只按完整文档实现。WebSocket 接收 sync 后再拉取消息，HTTP 负责发送。重试复用 client_id。发送图片前必须完成签名直传并确认提交。不要调用租户管理接口。

## 身份与安全

会员模式由业务方实现已认证的签发路由。CHAT_SECRET 只从服务端环境或密钥管理器读取。用已验证登录态构造 `{site,member,name,nonce,exp}`，member 为非空字符串，每次用新 nonce，exp 使用当前 Unix 秒加 120。JSON 序列化一次，对原始 UTF-8 字符串执行 HMAC-SHA256，输出小写十六进制。客户端原样传递 `{payload,signature}`，一次一签。网页用 `SignalChat.identify(proof)`，原生小程序用 `await sdk.init()` 后 `await sdk.identify(proof)`。退出和切换用户时先调用对应的 logout，避免旧账号的请求回写。禁止输出或记录密钥、访客令牌、签名、聊天正文或临时存储地址。

## 交付

列出修改文件、外部配置清单、测试结果和未验证项。使用测试环境验证打开、双向消息、未读、刷新续聊、转人工和断网恢复。涉及会员时验证切换账号无历史串读，涉及图片时验证上传和重载。没有真机或测试账号时注明限制。未经授权不操作生产站点、不发送真实客户消息。
