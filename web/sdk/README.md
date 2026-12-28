# Signal Chat 接入

下载的 SDK 已附带 [完整接入指南](docs/webchat.md) 和 [AI 接入说明](docs/webchat-ai.md)。可以把这两个文件、目标平台、客服根地址和公开站点 ID 交给编程助手。文档中的 `/sdk/` 和 `/docs/` 链接相对于客服根地址。请勿提供密钥。

将此目录导入对应平台开发者工具。修改 signal/config.js，填入站点 ID、实际 AppID 和 HTTPS 客服地址（不带尾部斜杠）。在站点配置中登记 AppID。配置客服 HTTPS 请求域名及 WSS 域名。将 S3C 所有候选上游域名加入 request 和 downloadFile 白名单，外部头像域名也需允许下载。原生发图依赖文件系统读取 ArrayBuffer 和 request 的二进制 PUT。请同步更新整个 signal 目录，包含 transfer.js。禁止向存储域名附加业务凭证或记录签名地址。不支持二进制 PUT 时可使用具备权限的网页入口。发布前在自有 AppID 下关闭调试并真机验证。

已有项目可复制 signal 目录，注册 signal/chat 和 signal/h5 两个页面。参照 pages/home.json 注册组件，在业务页面放置 <signal-chat/>。示例 app.js 展示如何在前后台切换时调用 resume / pause。也可以直接调用 sdk.open()，用 sdk.subscribe(state => ...) 订阅 unread，返回值是取消订阅函数。

默认匿名。会员请在业务后端为当前登录用户签发一次性凭据。先等待 sdk.init()，再调用 sdk.identify({payload, signature})，切换账号或退出时等待 sdk.logout()。不要把密钥写入小程序。会员 ID 必须是同站点跨端统一的业务用户编号。payload 为包含 site、member、name、exp、nonce 的 JSON 字符串，exp 为未来 300 秒内的 Unix 秒，nonce 每次随机生成。signature 是以站点密钥对 payload 原文执行 HMAC-SHA256 后的小写十六进制字符串。

网页入口要求平台开通 web-view 并配置业务域名。该页使用网页自己的匿名身份。会员接待请使用原生入口。前台接收实时提醒，后台不发送系统推送。
