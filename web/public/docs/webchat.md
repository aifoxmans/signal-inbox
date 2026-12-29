# Signal Inbox 在线客服接入指南

让访客从网站、手机网页、微信或支付宝小程序发起咨询，在同一个客服工作台接待。

## 网站悬浮窗

向站点管理员获取公开站点 ID 和客服根地址。确认示例中的 `SITE_ID` 和 `https://support.example.com` 已换成对应的值。管理员需在「站点管理 → 网站接入」登记宿主网页的完整来源并保存，例如 `https://shop.example.com`。协议、域名和非默认端口都要匹配，不含路径和末尾斜线。

接入前先选择访客身份。已有登录体系的业务系统建议选 [会员签名](#identity)，让同一会员跨端续聊。无需登录时选匿名接入。把下面的代码放到网页的 `</body>` 前，会员模式还要完成业务后端签发和前端识别。

```html
<script async src="https://support.example.com/widget.js"
        data-site-id="SITE_ID"></script>
```

打开页面，点击右下角的客服按钮，发送一条测试消息。客服在「接待工作台」认领并回复，访客应在原窗口看到回复。若网站启用了 CSP，请在 `script-src` 和 `frame-src` 放行客服服务来源。

每页仅加载一次。在 React、Vue 或其他单页应用中，将脚本放在应用外壳或全局布局中，避免切换路由时重复挂载。动态插入脚本时先设置 `src` 和 `dataset.siteId`，再追加到文档。

## 自定义按钮和未读数

需要使用自己的按钮时，用下方代码**替换**默认脚本。先监听就绪事件，再加载脚本。`signalchat:ready` 表示网页接口可调用，会话建立可能仍在进行。

```html
<button type="button" id="support" disabled>咨询客服</button>
<script>
  function attachChat() {
    const button = document.getElementById('support')
    button.disabled = false
    button.onclick = () => window.SignalChat.open()
    const off = window.SignalChat.on('unread', count => {
      button.textContent = count ? '咨询客服 (' + count + ')' : '咨询客服'
    })
    // 在组件卸载时调用 off() 取消订阅
  }
  if (window.SignalChat) attachChat()
  else window.addEventListener('signalchat:ready', attachChat, { once: true })
</script>
<script async src="https://support.example.com/widget.js"
        data-site-id="SITE_ID" data-button="hidden"></script>
```

| 网页接口 | 行为 |
| --- | --- |
| `SignalChat.open()` | 展开窗口 |
| `SignalChat.close()` | 折叠窗口，保留身份 |
| `SignalChat.on('unread', fn)` | 接收未读数，返回取消订阅函数 |
| `SignalChat.identify(proof)` | 发送会员凭据，切换到会员身份 |
| `SignalChat.logout()` | 清除当前访客身份并启动匿名会话 |

网页上的身份切换调用不返回登录成功的 Promise。请通过实际会话验收身份切换，避免在退出时立即卸载整个页面导致通知中断。

## H5 链接与二维码

将以下链接用于手机网页、帮助中心或普通二维码。站点管理员也可以在「站点管理 → H5 链接」下载二维码。链接可公开分享，任何持有者都能发起匿名咨询。

```text
https://support.example.com/chat/SITE_ID
```

匿名续聊依赖浏览器允许的本地存储。更换设备、浏览器、顶级站点或清除存储后可能创建新身份。独立 H5 不接受通过 URL 传入的会员数据或凭据。需要业务登录态时使用网站挂件或原生小程序。

## 会员签名

只有需要跨端识别登录用户时才配置。管理员在「站点管理 → 会员签名」复制密钥，通过安全渠道配置到**业务服务端**的 `CHAT_SECRET`，并设置 `CHAT_SITE_ID`。不得把密钥给 AI、写进前端环境变量、代码仓库、URL 或日志。

### 业务后端签发

下例使用 Node.js。由业务方在自己的域名实现 `POST /api/support/identity`，使用现有登录校验和防跨站请求保护。只从服务端可信会话取得用户，未登录返回 401。响应设置 `Cache-Control: no-store`。该路径由业务方提供，客服服务不提供此路由。

```js
import { createHmac, randomUUID } from 'node:crypto'

export function issueChatIdentity(user) {
  const { CHAT_SITE_ID: site, CHAT_SECRET: secret } = process.env
  if (!site || !secret) throw new Error('Missing chat configuration')
  if (user?.id == null || !String(user.id).trim()) throw new Error('Login required')
  const payload = JSON.stringify({
    site, member: String(user.id), name: user.displayName,
    nonce: randomUUID(), exp: Math.floor(Date.now() / 1000) + 120
  })
  const signature = createHmac('sha256', secret).update(payload, 'utf8').digest('hex')
  return { payload, signature }
}
```

- `site` 必须匹配公开站点 ID。`member` 使用业务系统内稳定、非空、不可复用的用户编号字符串。同站点跨端使用相同编号。
- `exp` 为 Unix 秒，服务端要求未来 1 至 300 秒内有效。每次生成新 `nonce`，相同凭据只能兑换一次。校准服务器时间。
- `name`、`avatar`、`order`、`product` 为可选字符串。仅传必要数据，整个 `payload` 的 UTF-8 长度不超过 4096 字节。
- 对 `payload` 原始 UTF-8 字节做 HMAC-SHA256，输出小写十六进制。返回的 `payload` 必须是字符串。客户端不得解析后重新序列化。

### 网站登录与退出

挂件和业务登录态就绪后调用下方函数。若请求失败，显示错误并允许重试。切换账号前先调用 `SignalChat.logout()`，取消旧账号尚在进行的签发请求，再为新账号获取凭据。退出业务账号时也要调用 `logout()`。

```js
async function identifyCurrentUser(signal) {
  const response = await fetch('/api/support/identity', {
    method: 'POST', credentials: 'same-origin', cache: 'no-store', signal
  })
  if (!response.ok) throw new Error('Chat identity unavailable')
  window.SignalChat.identify(await response.json())
}
```

匿名记录不会自动并入会员。轮换签名密钥会让旧签名无法兑换，已兑换的访客令牌仍需单独退出或等待过期。

## 微信与支付宝小程序

下载 [微信小程序 SDK](/sdk/wechat.zip) 或 [支付宝小程序 SDK](/sdk/alipay.zip)。两个压缩包均包含原生组件、示例工程和离线文档。可以将包内 `docs` 目录交给 AI 编程助手。请在站点管理中分别登记对应的真实 AppID，并在开发者工具里替换示例项目的测试 ID。

1. 将压缩包中的整个 `signal` 目录复制到小程序根目录。把下方配置写入 `signal/config.js`。`APP_ID` 是当前小程序的公开标识，无需提供 AppSecret。
2. 将 `signal/chat`、`signal/h5` 追加到 `app.json` 的 `pages`，保留原首页。参照 `pages/home.json` 在目标页面的 `usingComponents` 中加入 `"signal-chat": "/signal/entry"`。微信 WXML 和支付宝 AXML 均使用 `<signal-chat/>`。
3. 在已有 `app.js` 中合并示例的生命周期调用。`sdk.open()` 跳转原生页面。入口组件会自动初始化。自定义入口先执行 `await sdk.init()`。
4. 将客服 HTTPS 和 WSS 地址分别加入请求与通信白名单。上传图片还需由服务方提供全部候选存储域名，加入请求及下载白名单。真机测试时打开域名校验。

```js
module.exports = {
  siteId: 'SITE_ID',
  baseUrl: 'https://support.example.com',
  appId: 'APP_ID'
}
```

```js
const sdk = require('./signal/index')
App({
  onShow() { sdk.resume() },
  onHide() { sdk.pause() }
})
```

原生会员先 `await sdk.init()`，再 `await sdk.identify(proof)`，签名格式同网站。退出或切换账号时 `await sdk.logout()`。`sdk.subscribe(state => ...)` 可读取 `state.unread` 并返回取消订阅函数。后台无系统推送。网页模式需配置业务域名并获得 web-view 权限，使用单独的 H5 匿名会话。

## 访客 HTTP API

仅自建聊天界面时需要。使用服务根地址加 `/api/public/chat`，发送 JSON。先创建会话，后续请求使用 `Authorization: Bearer VISITOR_TOKEN`。访客令牌是私密凭据，按站点、平台和 AppID 隔离保存。不要将后台账号令牌交给访客。

### 创建与恢复会话

```http
POST /api/public/chat/session HTTP/1.1
Host: support.example.com
Content-Type: application/json

{"site":"SITE_ID","platform":"web","origin":"https://shop.example.com","lang":"zh-CN"}
```

首次匿名请求省略 `resume` 和 `identity`。成功响应含 `token`、`visitor`、`site`。恢复时传 `resume` 为上次的访客令牌，重新识别会员时改传 `identity` 为业务后端生成的 `{payload, signature}`。访客令牌有效期为 30 天，退出后立即失效。

| platform | 需要的来源字段 |
| --- | --- |
| `web` | `origin` 为已登记的网站来源 |
| `h5` | 独立 H5，无来源字段 |
| `wechat` 或 `alipay` | `app_id` 为对应平台已登记的 AppID |

来源和 AppID 用于匹配配置，不能用作会员身份证明。可选 `page` 记录咨询页面，请移除个人信息和敏感参数。

### 消息、已读与退出

| 方法与相对路径 | 请求与结果 |
| --- | --- |
| `GET /config/{site}` | 无需令牌，获取已启用站点的公开配置 |
| `GET /messages` | 最近 80 条，按时间升序。返回 messages、conversation、seq、status、online、unread、read。未发消息时会话 ID 可为空 |
| `GET /messages?before={id}` | 向前加载历史。向后补拉改用 `after`，游标用消息 UUID |
| `POST /messages` | 发送消息，返回消息对象，包含 id、conversation、role、seq、text、file、ts_ms 等 |
| `POST /read` | 发送最新的 `{conversation, seq}`，仅在用户已读到最新时提交 |
| `POST /logout` | 发送空对象，撤销当前访客令牌并清除本地缓存 |

```json
{"client_id":"new-unique-id-001","text":"我想咨询发货时间","human":true}
```

每条消息生成唯一的 `client_id`（1 至 120 字节），同一条重试复用原值。`text` 最多 8000 字节，文本和已提交的 `file` 至少提供一种。`human: true` 表示请求人工，留言可带 `contact`（最多保留 200 个字符）。首次发送后建立会话。常见状态有 `ai`、`waiting`、`offline`、`human`、`closed`。

### 实时通知

连接 `wss://support.example.com/ws/webchat` 后，5 秒内将访客令牌作为首个纯文本帧发送。收到 `sync` 时调用 `GET /messages` 补拉，用消息 ID 去重。此连接只负责通知，发消息仍用 HTTP。断线期间通过 HTTP 恢复，重连后再补拉。不要把令牌拼进连接地址。

## 图片与附件

挂件和原生 SDK 已实现图片收发。自建客户端支持 JPEG、PNG、WebP，单张 24 字节至 5 MiB。请让服务方确认已开通附件存储。

1. 带访客令牌 `POST /files`，提供 `client_id`（8 至 120 字节）、`size`（原始字节数）、`content_type`。响应含文件 `id` 与 `upload`。相同上传重试复用编号，若返回 `committed: true` 可跳到第 4 步。
2. 按 `upload.method`、`url` 和全部 `headers` 直接 PUT 原始字节，不使用表单。数组头值用逗号和空格连接。存储请求不附加业务凭据、访客令牌或 Cookie。
3. PUT 成功后 `POST /files/{id}/complete`，确认返回同一 `id` 且 `committed: true`。确认结果未知时重试确认。仅放弃未提交上传时调用 `POST /files/{id}/abort`。
4. `POST /messages`，提交唯一 `client_id` 和 `file`（文件 ID）。同一附件只能绑定一条消息。
5. `POST /files/{id}/access` 获取临时 `request` 和 `mime`，按签名完整执行 GET。过期时重新取签名。若 `legacy: true`，改用访客令牌访问 `GET /files/{id}`。

禁止记录、分享或持久化带签名的存储 URL。小程序需支持二进制 PUT，升级 SDK 时同步替换整个目录。

## 排错与验收

| 现象 | 检查项 |
| --- | --- |
| 网页入口空白或 403 | 检查站点启用状态、来源、浏览器 CSP 和 iframe 限制。小程序检查所选平台与 AppID |
| 401 | 会员重新签发凭据，检查秒级时间戳和原始字符串。匿名恢复失败时清理失效令牌并重新创建 |
| 404 | 检查站点 ID、资源归属和站点是否启用 |
| 409 或 410 | 刷新状态。确认上传过期后使用新编号重选文件 |
| 429 | 遵守 `error.retry_after_secs`，退避重试。每分钟每站点最多 240 次建连，每访客 40 条消息、12 次上传申请 |
| 图片失败或 503 | 检查存储配置、请求与下载白名单、跨域预检和签名头，不要共享带签名的地址 |

验收时使用测试站点。分别验证手机和桌面收发、刷新续聊、未读数、转人工和断网恢复。切换两个会员账号确认历史互相隔离。图片应能上传、刷新后预览，失败重试不重复发消息。小程序在对应平台真机复测。请将未实测项目单独列出。
