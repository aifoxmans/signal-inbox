# Signal Inbox 生产部署（与 Kuaxixing ERP 同流程）

push `main` → GitHub Actions 构建镜像推 GHCR → 镜像到腾讯云 TCR
（tag `signal-inbox-<sha>` / `signal-inbox-latest`）→ SSH 以 `signaldeploy`
同步 `docker-compose.prod.yml` 到服务器部署目录 → 服务器 `docker login` TCR
后 `docker compose pull && up -d` → 轮询 `http://127.0.0.1:18080/healthz`。
服务器上只放 `docker-compose.yml` + `.env`，不放源码。
回滚：Actions 手动触发 workflow，`deploy_existing_sha` 填旧 commit 全 SHA。

## 客服附件

管理员可在「设置 → S3C 附件存储」配置租户专用 Token，也可以在服务器 .env 中配置默认 S3_CENTER_TOKEN。按 [客服运行说明](WEBCHAT.md#运行与数据边界) 配置专用桶前缀、上游 CORS 和小程序域名。两处都未配置时无法上传新图片。保留旧附件数据卷。发布时同步升级原生 SDK。

## GitHub Secrets（仓库 Settings → Secrets and variables → Actions）
与 ERP 仓库同名同义，TCR 五项可直接复制 ERP 的值：
- `TCR_REGISTRY` / `TCR_NAMESPACE` / `TCR_REPOSITORY` / `TCR_USERNAME` / `TCR_PASSWORD`
- `DEPLOY_HOST` 服务器地址；`DEPLOY_PORT` SSH 端口（默认 22）
- `DEPLOY_USER` = `signaldeploy`；`DEPLOY_PATH` = `/data/docker/signal-inbox`
- `DEPLOY_SSH_KEY` Actions 专用私钥（服务器上生成，见下）
- `DEPLOY_KNOWN_HOSTS` 服务器 SSH 主机公钥行（`ssh-keyscan -p <port> <host>` 输出）

服务器上生成 Actions 专用密钥对（root 执行）：
```bash
sudo -u signaldeploy ssh-keygen -t ed25519 -N '' -f /home/signaldeploy/.ssh/github_actions -C github-actions-signal-inbox
cat /home/signaldeploy/.ssh/github_actions.pub >> /home/signaldeploy/.ssh/authorized_keys
chown signaldeploy:signaldeploy /home/signaldeploy/.ssh/authorized_keys
chmod 600 /home/signaldeploy/.ssh/authorized_keys
cat /home/signaldeploy/.ssh/github_actions   # 私钥全文粘贴到 DEPLOY_SSH_KEY，随后可删除服务器上的私钥文件
```

## 服务器 .env（/data/docker/signal-inbox/.env，signaldeploy 拥有，chmod 600）
必填：`POSTGRES_PASSWORD`、`JWT_SECRET`（均用强随机串）。
可选：`POSTGRES_USER/DB`、`DEMO_MODE=false`、`LLM_BASE_URL/LLM_API_KEY/LLM_MODEL`、
`ERP_BASE_URL/ERP_SHARED_SECRET`、`ALERT_WEBHOOK_ALLOWLIST`、`NAPCAT_IMAGE`（钉版，勿用 latest）、
`DOCKER_ENABLED`、`HEALTH_CHECK_SECS`、`TG_API_ID`/`TG_API_HASH`（见下）、
`PLATFORM_ADMIN_EMAIL`/`PLATFORM_ADMIN_PASSWORD`
（两者都填则启动时幂等种子平台管理员：不存在则创建、存在则更新密码并确保
`platform_admin` 角色；可用该账号登录并调用只读端点 `GET /api/platform/tenants`、
`GET /api/platform/health`，普通租户用户访问返回 403。改密码只需改 .env 后重启容器。）

## Telegram 真实登录（MTProto 用户账号，非 Bot API）
镜像已带 `telegram-mtproto` feature。服务器 `.env` 填 `TG_API_ID`、`TG_API_HASH`
（my.telegram.org 申请的应用凭据）且 `DEMO_MODE=false` 后，TG 登录走真实流程：
填手机号 → Telegram 发验证码 → 填验证码（开启两步验证的账号再填 2FA 密码）→
同步已加入的群/频道为默认关闭的白名单候选 → 默认只读监听勾选的会话。另行开通 [渠道会话](CHANNELS.md) 才能回聊。
未配置凭据时生产环境直接拒绝 TG 登录（不走 mock）；mock 仅 `DEMO_MODE=true` 可用。
验证码与 2FA 密码仅用于本次登录，不落库、不打日志；`TG_API_HASH` 同样不打日志。
登录态 session 文件按租户/账号隔离存放在 `signal_data` 数据卷
（容器内 `/data/tg-sessions/<tenant_id>/<session_id>.session`，权限 600），
容器重建后保留、启动自动恢复监听；销毁会话会删除对应 session 文件。
半途中断的登录（已发验证码未验证）不跨重启，重启后需重新发起。
真测需账号持有人配合收验证码/2FA；账号被 Telegram 限制的风险由租户 risk_ack 承担。

## 首次部署与验证
1. 建仓并配置上述 Secrets；服务器写好 `.env`。
2. push `main` 触发 workflow，Actions 全绿即部署成功（健康检查在 workflow 内完成）。
3. 服务器验证：`sudo -u signaldeploy bash -c 'cd /data/docker/signal-inbox && docker compose ps && curl -s http://127.0.0.1:18080/healthz'`。
4. 应用仅绑定 127.0.0.1:18080，公网访问需另配反向代理+域名+HTTPS。

## 实时推送（socket.io）与 nginx 配置（必做）

前端与后端通过 socket.io 长连接实时同步（渠道状态/QR/新线索/通知），
路径 `/socket.io/`，JWT 握手鉴权、按租户房间隔离。**nginx 反代必须
支持 websocket Upgrade**，否则前端会降级为低频轮询并在顶栏提示
「实时连接未通（轮询兜底）」（功能可用但不实时）。在站点 server 块中
加入（与普通 `/` location 并存，`proxy_pass` 端口按实际 18080）：

```nginx
location /socket.io/ {
    proxy_pass http://127.0.0.1:18080;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_read_timeout 120s;
    proxy_send_timeout 120s;
}
```

改完 `nginx -t && nginx -s reload`。验证：浏览器打开站点登录后顶栏
不应出现「实时连接未通」徽标；或 `curl -s "https://<域名>/socket.io/?EIO=4&transport=polling"`
应返回以 `0{` 开头的 engine.io 握手包。

## QQ 真实例（模式 B，docker.sock 直挂——最简单方案）
Elon 2026-12-11 决定先采用最简单方案：`server` 容器挂载宿主机
`/var/run/docker.sock`，镜像内带 docker CLI，实例管理器为每个 QQ 账号
创建一个 NapCat 容器（`signal-qq-<id>`，镜像钉版
`mlikiowa/napcat-docker:v4.18.42`，勿用 latest——上游已停止维护）。
实例加入 compose 默认网络 `signal-inbox_default`（项目名取自部署目录名
`signal-inbox`；目录改名时须同步 `.env` 的 `QQ_DOCKER_NETWORK=<目录名>_default`。
切勿给 default 网络显式改名——改名会把 migrate/server 重建到新网络而
已运行的 postgres 留在旧网络，migrate 解析不到 postgres 主机名，
psql exit 2，见部署 run #4），以反向 WS 连接
`ws://server:8080/onebot/v11/ws?token=...`；WebUI 6099 与 OneBot 端口
均不对外发布，仅网络内可达。配置注入三路并行（种子配置卷
`webui.json`/`onebot11.json` + 镜像 env + 登录后写
`onebot11_<uin>.json` 并重启容器），只启用反向 WS 客户端、不开任何
HTTP/WS 服务端。通用网关拒绝发送类动作，默认丢弃私聊。回聊只通过单独授权的渠道会话接口执行。二维码由后台轮询 NapCat WebUI（每实例随机
WEBUI_TOKEN）取回展示，5 分钟未扫码实例过期归档、容器销毁（数据卷
保留）。生产环境 docker 失败会明确报错，不回退 mock；mock 仅
`DEMO_MODE=true`。

o3Hook 与反检测默认开启：种子/重启/重建/恢复启动时把
`o3HookMode=1`、bypass 六项（hook/window/module/process/container/js）
全开、`packetBackend=auto` 合并写入配置卷的 `napcat.json` 与
`napcat_<uin>.json` 两份（启动期只读全局文件，WebUI 系统配置读
per-uin 文件，只写一份会不一致；合并保留其它字段）。配置在容器
启动时读取，存量在线实例点「重启」后生效，不会为此无故重启在线
实例；核对方式是 NapCat WebUI 系统配置里反检测为开。

NapCat 镜像分发（服务器在国内拉不动 Docker Hub，且上游已删除
Docker Hub 仓库 `mlikiowa/napcat-docker` 与 GitHub 仓库，pull 直接
access denied，见部署 run #6）：镜像来源改为社区归档仓库
`XingYunStar/NapCatQQ` 的 release 资产
`napcat-docker-<版本>-amd64.tar`（上游停更后保留的 v4.15.0–v4.18.42
历史版本与镜像，`docker load` 导入）。workflow 的
`mirror-napcat` job 在 runner 上下载该 tar、以 workflow
env 中钉死的 sha256 校验、`docker load` 后 tag 为
`signal-inbox-napcat-<版本>` 推到同一 TCR 仓库（TCR 已有该 tag 时
跳过）；本地镜像名仍回 tag 为 `mlikiowa/napcat-docker:<版本>`，
driver/compose 默认值不变。信任说明：归档为第三方社区保存，非上游
官方分发；靠版本+sha256 钉死保证可复现，升级时须重新查证资产与
校验和。镜像推送 job（`mirror-napcat`）**仅手动触发**
（2026-12-11 起）：612MB 推 TCR 很慢且层会中途 Unavailable
（run #8 曾 40 分钟超时，run #9 同一层卡数小时），镜像 tar 已由
人工下载并 `docker load` 到生产服务器，push 部署不再自动跑该 job。
需要补推时（如换新服务器）：Actions → Production Docker Build and
Deploy → Run workflow，勾选 `mirror_napcat_only`（只补推镜像、
不构建不部署，且不取消进行中的部署）；job 内自动重试 3 次
（每次 55 分钟上限），`docker push` 复用已上传层、断点续推；
TCR 已有该 tag 时用 `docker manifest inspect` 检出并跳过。
`deploy_existing_sha` 回滚语义不变（该模式不跑镜像 job）。部署脚本在
`compose up` 前以 `signaldeploy` 从 TCR 预拉并回 tag 为
`mlikiowa/napcat-docker:<版本>`，这样 server 容器内的 docker CLI
（无 TCR 凭据）建实例时直接命中本地镜像、不再触发 Docker Hub 拉取。
预拉失败只打印 WARNING 不阻断主服务部署，但 QQ 建实例会报错
（`QQ_PROVISION_FAILED`），直至镜像就位；镜像补推成功后，下次部署
会自动预拉，或在服务器手动预拉立即生效：
`sudo -u signaldeploy docker pull ccr.ccs.tencentyun.com/btcfoxman/chuhaidaren-erp:signal-inbox-napcat-<版本>`
后回 tag 为 `mlikiowa/napcat-docker:<版本>`（registry/namespace/
repository 以仓库 Secrets 实际值为准）。版本号集中在 workflow 的
`NAPCAT_VERSION` env；升级 NapCat 时同步改 workflow 的
`NAPCAT_VERSION`、`NAPCAT_TAR_SHA256` 与 `docker-compose.prod.yml` 的 `NAPCAT_IMAGE`
默认值（及 `.env.example`），然后手动触发 `mirror_napcat_only`
补推新版镜像（或人工下载 tar 到服务器 `docker load`）；
服务器 `.env` 若显式设了 `NAPCAT_IMAGE` 也要同步。验证：
`sudo -u signaldeploy docker images | grep napcat` 应有钉版镜像。

代理容器在外部共享网络（如 xray 在 external 网络 `my-shared-net`）：
prod compose 让 `server` 同时加入默认网络与 external 网络
`proxy-shared`（实际名由 `.env` 的 `PROXY_SHARED_NETWORK` 决定，
默认 `my-shared-net`），这样代理测试与 TG 在 server 容器内能按
服务名（如 `xray`）解析代理；QQ driver 在实例配了代理且 host 为
非 IP 主机名时，建容器后额外 `docker network connect` 到该网络
（`QQ_PROXY_NETWORK` 可单独覆盖，默认同 `PROXY_SHARED_NETWORK`；
填 `none` 关闭额外加入），连接失败只记 `last_error`+审计、不阻断
实例创建。部署脚本在 `compose up` 前检查该网络、不存在则创建，
所以新机器不会因缺网络部署失败；已有 xray 在该网络时直接复用，
Elon 无需手工建网（xray 的 compose 保持
`networks: [my-shared-net]` external 声明即可）。取舍：默认启用
意味着 server 多挂一个外部网络（与代理容器互通）；完全不用共享
代理时把 `PROXY_SHARED_NETWORK=none` 并从 prod compose 移除
`proxy-shared` 网络声明。存量 QQ 容器不会自动补连，改代理后
重启实例（重建容器）即生效。

⚠️ 安全边界：docker.sock 等价宿主机 root——`server` 容器被攻破即宿主机
被攻破。TODO（租户量上来前）：拆独立 instance-agent 服务或独立节点，
仅由它持有 sock，主服务改走内部 API；届时 QQ 实例也可与主站 IP 分离。

真测步骤：部署后登录后台 → QQ 实例 → 创建并扫码登录 → 等二维码出现
（镜像已由部署预拉，二维码应较快出现）→ 手机 QQ 小号扫码确认 → 状态变
online 后同步群列表、勾选白名单 → 群里发一条带关键词消息验证线索
入箱。服务器排查：`docker ps | grep signal-qq`、
`docker logs signal-qq-<id>`。

## 在线客服

发布前配置 [WebChat 反代与附件存储](WEBCHAT.md#运行与数据边界)，同时保留现有 Socket.IO 配置。
