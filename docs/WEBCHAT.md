# Signal Inbox 多端在线客服

## 开通与试用

1. 租户管理员打开「在线客服 → 站点管理」，新建站点，复制首次显示的会员签名密钥到业务后端的密钥管理服务。匿名接入不使用该密钥。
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
- 配置 HTTPS 请求、上传和下载域名及 WSS 通信域名。业务系统自己管理平台账号和平台密钥，客服服务不收集平台 AppSecret。AppID 用于接入配置匹配，不能证明会员身份。
- 在现有工程中复制 signal 目录，将 signal/chat 和 signal/h5 注册为页面。参照 pages/home.json 引用 signal/entry，在模板中放置 `<signal-chat/>`。在 App 的 onShow、onHide 分别调用 sdk.resume() 和 sdk.pause()。业务页面也可直接调用 sdk.open()。原生入口使用 `await sdk.init()`，会员登录后调用 `await sdk.identify(proof)`，退出时调用 `await sdk.logout()`。
- 原生页面支持消息、图片、未读、转人工及留言。web-view 页面使用独立 H5 匿名身份，需要平台允许网页接入并完成业务域名配置。微信个人类型小程序请使用原生接入。平台若要求验证文件，由域名所有者在反向代理配置指定的根路径静态文件，避免返回 SPA 首页。
- 真机验收使用真实 AppID、已配置域名和有效证书。关闭开发工具的域名校验豁免，分别检查 Android/iOS 上的首次进入、图片上传和预览、切换前后台、断网恢复、会员切换、注销、原生和 web-view 跳转。后台无系统推送。

## 运行与数据边界

- 生产使用 PostgreSQL，沿用镜像内的幂等迁移。客服文件存储在 CHAT_FILE_DIR，生产 compose 映射到现有数据卷下的 /data/chat-files，须与数据库一同备份，不能挂到静态资源路径。单张 JPEG、PNG、WebP 最大 5 MiB。
- 将 `/ws/webchat` 与原有 `/socket.io/` 一起配置 WebSocket 反代。允许 `/api/public/chat/files` 至少 6 MiB 请求体。不要为 `/chat/` 配置全局拒绝 iframe 的响应头。站点必须使用可信 HTTPS。日志不得记录身份签名、令牌、上传正文和对话正文。

```nginx
location = /ws/webchat {
    proxy_pass http://127.0.0.1:18080;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_read_timeout 90s;
}
location = /api/public/chat/files {
    client_max_body_size 6m;
    proxy_pass http://127.0.0.1:18080;
}
```

- 当前版本按现有单应用实例部署，在线状态、限流和实时通知在进程内维护。任务和会话可从数据库恢复。增加副本前须实现共享通知、分布式任务认领与限流。数据库角色需支持现有项目的后台跨租户任务及公开站点查找。
- AI 使用站点已发布的问答和文本片段，按中英文词项检索。最近访客问题与命中片段会发送到租户配置的模型服务。模型需返回 JSON 的 answer 和可在原文找到的 quote。无有效依据、额度耗尽、图片或要求人工时转接。模型调用与线索评分共享套餐每日额度，发起请求即占用，失败也计入。请避免导入敏感资料。
- 按最后活动时间和套餐保留天数每小时清理过期会话、消息、关联附件，以及超过一小时的未引用附件。管理员导出含会话和附件引用，文件本体由卷备份保存。删除租户业务数据将一并移除客服站点、成员访客凭证、知识和附件，保留账号及审计。
- 回滚使用原镜像和 compose，保留新增表与持久卷。开发验证通过 Webchat CI，构建产物包含编译后的前端、widget.js 和两个小程序压缩包。CI 不部署生产环境。
