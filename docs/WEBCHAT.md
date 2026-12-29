# Signal Inbox 多端在线客服

对外请分享客服域名下的 `/docs/webchat/`。登录页有公开入口，站点管理页可直接复制带公开站点 ID 的文档链接或 AI 接入指令。完整指南源文件为 [webchat.md](../web/public/docs/webchat.md)，构建时生成独立静态页面。AI 助手可从 [llms.txt](../web/public/llms.txt) 发现 [接入任务书](../web/public/docs/webchat-ai.md) 与完整协议。文档和 SDK 无需登录，反向代理需保留这些静态资源路径。

## 开通与试用

1. 租户管理员打开「在线客服 → 站点管理」，新建站点，将会员签名密钥保存到业务后端的密钥管理服务。后续可在「会员签名」点击「复制当前签名密钥」，读取操作会记入审计，原签名继续有效。仅在需要作废旧密钥时轮换。站点头像支持 HTTPS 地址、纯 Base64 或 `data:image/webp;base64,…` 等数据 URL。内嵌图片解码后最大 256 KiB，支持 WebP、PNG、JPEG、GIF，可含空格或换行。匿名接入不使用该密钥。
2. 在「H5 链接」复制地址，用未登录的手机浏览器或无痕窗口访问并发消息。该地址是公开入口，知道链接的人可以发起咨询。
3. 在「接待工作台」开启接待，认领访客并回复。全体租户成员可查看全部站点的会话，只有负责人可以回复和转接。切换页面会停止工作台值班心跳。无人值班时，访客可在下一条消息中附上联系方式，客服回复仍在聊天页内查看。
4. 在「设置」配置兼容 chat completions 的模型，在「知识库」选择站点并发布资料，用测试回答确认检索效果。仅为客服开通站点不需要渠道或模型。
5. 需要销售识别时，在「渠道端 → 新增渠道 → Web 在线客服」选择已有站点并绑定，或直接创建已绑定站点。该操作会让新访客文本参与关键词预筛。命中后按现有评分、抑制、提醒和 Webhook 配置处理，一次会话只关联一条线索。绑定前历史不补扫。解绑保留会话和线索。

## 网站

在站点设置中登记完整来源，如 `https://shop.example.com`，每行一个。复制站点生成的脚本。宿主若有 CSP，请为客服域名开放 script-src 和 frame-src。嵌入仅允许配置过的来源，独立 H5 入口保留公开访问。

```html
<script>
  window.addEventListener('signalchat:ready', () => {
    SignalChat.on('unread', count => console.log(count))
    document.getElementById('help').onclick = () => SignalChat.open()
  })
</script>
<button id="help">咨询客服</button>
<script async src="https://support.example.com/widget.js"
        data-site-id="SITE_ID" data-button="hidden"></script>
```

删除 data-button 属性可恢复悬浮按钮。每个页面加载一份脚本。调用 SignalChat.close() 折叠窗口。访客凭证由客服 iframe 管理，不写入宿主 URL。匿名续聊取决于浏览器的存储设置，不跨不同顶级站点或浏览器同步。可直接分享 `https://support.example.com/chat/SITE_ID` 或下载普通网页二维码。

## 会员识别

会员签名必须由业务后端根据已验证的登录态创建。会员标识以站点为范围。同一站点下网站、微信和支付宝使用相同的非空字符串 member，才能恢复同一会员的历史。在不同用户之间不要复用会员 ID。以下 Node.js 示例在业务服务器运行。

```js
import { createHmac, randomUUID } from 'node:crypto'
export function identity(user) {
  const payload = JSON.stringify({
    site: process.env.CHAT_SITE_ID,
    member: String(user.id),
    name: user.displayName,
    nonce: randomUUID(),
    exp: Math.floor(Date.now() / 1000) + 120
  })
  const signature = createHmac('sha256', process.env.CHAT_SECRET)
    .update(payload, 'utf8').digest('hex')
  return {payload, signature}
}
```

可选字符串字段 avatar、product、order 仅传业务需要的展示值。客户端原样传递 payload 字符串及签名，不重新序列化。每份凭据仅用一次，有效时间最多 300 秒。网站在登录后执行 `SignalChat.identify(await response.json())`，切换账号或退出时调用 `SignalChat.logout()`。匿名历史不自动合并给会员。签名密钥轮换后旧签名不可再兑换，已经兑换的会话仍有效直至退出、过期或停用站点。访客令牌有效期 30 天。

## 微信与支付宝小程序

- 站点管理中分别登记小程序 AppID。下载 `/sdk/wechat.zip` 或 `/sdk/alipay.zip`，解压后导入对应开发者工具。将站点页面提供的配置写入 signal/config.js 的 module.exports。微信示例工程的测试 ID 需换成实际 AppID。
- 配置客服 HTTPS 请求和 WSS 通信域名。将所有候选存储域名加入 request、downloadFile 白名单，外部头像域名也要允许下载。业务系统自己管理平台账号和平台密钥，客服服务不收集平台 AppSecret。AppID 用于接入配置匹配，不能证明会员身份。
- 在现有工程中复制 signal 目录，将 signal/chat 和 signal/h5 注册为页面。参照 pages/home.json 引用 signal/entry，在模板中放置 `<signal-chat/>`。在 App 的 onShow、onHide 分别调用 sdk.resume() 和 sdk.pause()。业务页面也可直接调用 sdk.open()。原生入口使用 `await sdk.init()`，会员登录后调用 `await sdk.identify(proof)`，退出时调用 `await sdk.logout()`。
- 原生页面支持消息、图片、未读、转人工及留言。web-view 页面使用独立 H5 匿名身份，需要平台允许网页接入并完成业务域名配置。微信个人类型小程序请使用原生接入。平台若要求验证文件，由域名所有者在反向代理配置指定的根路径静态文件，避免返回 SPA 首页。
- 真机验收使用真实 AppID、已配置域名和有效证书。关闭开发工具的域名校验豁免，分别检查 Android/iOS 上的首次进入、图片上传和预览、切换前后台、断网恢复、会员切换、注销、原生和 web-view 跳转。后台无系统推送。

## 企业微信应用接待

管理员从「接待工作台 → 接待对接」或「设置 → 客服接待对接」配置。配置对当前租户的所有 Web 客服站点生效，默认关闭。Signal APP 仅预留入口。线索告警使用的企业微信群机器人 Webhook 独立运行。

1. 在企业微信管理后台创建自建应用，设置客服可见范围，按后台要求将本服务的出口 IP 加入企业可信 IP。记录「我的企业」中的 CorpID、应用详情中的数字 AgentId 和 Secret。此处 AppID 对应 AgentId，AppSecret 对应应用 Secret。
2. 在应用的「接收消息」中生成 Token 和 EncodingAESKey。将上述参数手动录入接待设置。把租户内的客服账号与通讯录中的成员 UserID 逐一绑定。绑定成员可以查看待接待会话的访客消息，请先核对身份与权限。建议先保持停用并保存。保存后应用 ID、Secret、Token、EncodingAESKey 加密存储，编辑时留空沿用，切换企业或应用要重新填入对应凭据。
3. 复制接收消息服务器 URL，连同相同的 Token 和 EncodingAESKey 一起保存到企业微信后台。确保公网 HTTPS 能访问 `/api/public/wecom/{租户UUID}`，反向代理保留 GET 和 POST 请求、原始查询参数和 XML 正文。回调时钟偏差不超过 5 分钟。避免把回调参数、请求体、访问令牌和应用密钥写入日志。
4. 选择一名已保存的成员，点击「发送测试消息」，确认应用会话收到通知。勾选启用并保存，在应用会话发送「帮助」验证回调。最后用测试访客请求人工并双向收发。停用后可验证回调 URL，停止指令接待和访客通知。

| 指令示例 | 用途 |
| --- | --- |
| `列表` | 最近 10 条待接待会话及本人接待中的会话 |
| `进入 12ab34cd` | 自动认领并固定当前会话，可直接发送文字或图片 |
| `当前` | 查看固定会话、快捷回复对象或需要选择的原因 |
| `退出` | 解除固定，保留认领，旧消息不再触发快捷回复 |
| `查看 12ab34cd` | 查看最近 6 条消息摘要 |
| `认领 12ab34cd` | 认领待人工或离线留言 |
| `回复 12ab34cd 您好，请问需要什么帮助？` | 以当前客服的身份发送文本 |
| `转接 12ab34cd sam` | 转给已绑定的另一位客服，使用其 UserID |
| `结束 12ab34cd` | 关闭本人接待中的会话 |

将编号换成通知中的 8 位编号，可保留前导 `#`。指令优先处理。未固定会话时，以访客发出消息的时间计算，5 分钟内只收到一位访客的通知就能直接回复，待接待会话会自动认领。多人咨询时使用「进入 编号」明确选择。客服发送的回复不延长窗口。已固定时，普通文字和图片始终回复固定访客，切换请再次发送「进入 编号」。退出、转接或结束会解除固定。

AI 正常应答时不通知。转人工、离线留言会向全部绑定客服推送摘要，认领后的新消息仅通知负责人。绑定后不会仅因网页工作台暂离 60 秒就释放会话，请及时转接或结束。访客图片从 S3C 签名读取后以企业微信临时素材发送，客服图片通过企业微信素材接口取回，经 S3C 签名直传、提交并复核会话归属后送达。WebP 或超出 2 MiB 的图会转换或压缩，完整原图与历史请在网页工作台查看。图片收发依赖存储配置。通知失败会有限重试，可在接待设置检查最近的推送异常。

## 运行与数据边界

- 生产使用 PostgreSQL，沿用镜像内的幂等迁移。CHAT_FILE_DIR 保留给旧版附件读取和清理，备份现有 /data/chat-files 数据卷，不能挂到静态资源路径。
- 新图片采用 S3 Center 索引模式。租户管理员在「设置 → S3C 附件存储」选择控制地址，填写专用 Token、逻辑桶和对象前缀。点击「测试签名」会申请并取消一次上传，不上传文件，不测试上游 CORS、下载和删除。保存后立即生效，覆盖服务器默认值。Token 通过服务端 JWT_SECRET 加密，接口不回显。更新时留空保留现有租户 Token，切换控制地址时需重新输入。默认 S3_CENTER_BASE_URL 为 https://s3-api.aiid.qzz.io，S3_CENTER_BUCKET 为 assets，S3_CENTER_PREFIX 为 signal-inbox/。专用 Token 限定到该桶、前缀、私有存储池，授予 uploads:write、uploads:read、objects:read、objects:delete。没有租户配置时回退到服务端 .env 中的 S3_CENTER_TOKEN。均未配置时新上传返回 503，文字和旧版附件可用。不要把 Token 写入前端代码、SDK 或日志。
- 如有多个可信控制端，可设置 S3_CENTER_ALLOWED_BASE_URLS，以英文逗号分隔额外的 HTTPS 控制地址。仅允许部署方信任的控制端签发直传请求。恢复服务器默认配置将删除租户密钥。使用服务器默认凭据上传的历史文件仍优先走默认凭据。修改凭据前请确认能读写和清理历史路径。切换控制地址不会迁移文件，已记录其他签发地址的文件将暂停读取和清理，恢复原地址后再试。
- 每个上游桶允许客服页面和工作台的实际 HTTPS 来源执行跨域 PUT、GET、HEAD 及预检，允许 Content-Type 和所有签名请求头（含 `x-amz-*`），暴露 `ETag`。网站挂件的请求来源是客服 iframe 的域名。升级自建客户端和两端原生 SDK，旧版 multipart 上传接口已停用。在不支持二进制 PUT 的小程序运行环境使用允许的 web-view 入口。
- 单张 JPEG、PNG、WebP 最大 5 MiB。客户端检查文件头，服务端限制声明类型与大小，提交时由 S3C 验证上游元数据。文件内容不经过客服服务，无服务端图像解码或内容审核。网页按需申请短期 GET 凭据并验证图片头后显示。知识库文本在浏览器读取为文本，Base64 头像随配置保存，不创建独立文件。
- 上线验收需在真实站点用访客和客服各发送图片，检查跨域预检、签名头、历史图片重载、越权拒绝和测试租户数据删除。仅检查状态码及对象记录，避免采集预签名 URL。
- 将 `/ws/webchat` 与原有 `/socket.io/` 一起配置 WebSocket 反代。不要为 `/chat/` 配置全局拒绝 iframe 的响应头。站点必须使用可信 HTTPS。日志不得记录身份签名、令牌、上传正文和对话正文。

```nginx
location = /ws/webchat {
    proxy_pass http://127.0.0.1:18080;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_read_timeout 90s;
}
```

- 当前版本按现有单应用实例部署，在线状态、限流和实时通知在进程内维护。任务和会话可从数据库恢复。增加副本前须实现共享通知、分布式任务认领与限流。数据库角色需支持现有项目的后台跨租户任务及公开站点查找。
- AI 使用站点已发布的问答和文本片段，按中英文词项检索。最近访客问题与命中片段会发送到租户配置的模型服务。模型需返回 JSON 的 answer 和可在原文找到的 quote。无有效依据、额度耗尽、图片或要求人工时转接。模型调用与线索评分共享套餐每日额度，发起请求即占用，失败也计入。请避免导入敏感资料。
- 按最后活动时间和套餐保留天数每小时清理过期会话、消息、关联附件，以及超过一小时的未引用附件。管理员导出含会话和附件引用，新文件本体位于私有存储池。远程删除任务持久化，失败后在后续清理周期重试。删除租户业务数据将一并移除客服站点、成员访客凭证、知识和附件，保留账号及审计。
- 回滚使用原镜像和 compose，保留新增表与持久卷。开发验证通过 Webchat CI，构建产物包含编译后的前端、widget.js 和两个小程序压缩包。CI 不部署生产环境。
