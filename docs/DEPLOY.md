# Signal Inbox 生产部署（与 Kuaxixing ERP 同流程）

push `main` → GitHub Actions 构建镜像推 GHCR → 镜像到腾讯云 TCR
（tag `signal-inbox-<sha>` / `signal-inbox-latest`）→ SSH 以 `signaldeploy`
同步 `docker-compose.prod.yml` 到服务器部署目录 → 服务器 `docker login` TCR
后 `docker compose pull && up -d` → 轮询 `http://127.0.0.1:18080/healthz`。
服务器上只放 `docker-compose.yml` + `.env`，不放源码。
回滚：Actions 手动触发 workflow，`deploy_existing_sha` 填旧 commit 全 SHA。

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
`DOCKER_ENABLED`、`HEALTH_CHECK_SECS`、`PLATFORM_ADMIN_EMAIL`/`PLATFORM_ADMIN_PASSWORD`
（两者都填则启动时幂等种子平台管理员：不存在则创建、存在则更新密码并确保
`platform_admin` 角色；可用该账号登录并调用只读端点 `GET /api/platform/tenants`、
`GET /api/platform/health`，普通租户用户访问返回 403。改密码只需改 .env 后重启容器。）

## 首次部署与验证
1. 建仓并配置上述 Secrets；服务器写好 `.env`。
2. push `main` 触发 workflow，Actions 全绿即部署成功（健康检查在 workflow 内完成）。
3. 服务器验证：`sudo -u signaldeploy bash -c 'cd /data/docker/signal-inbox && docker compose ps && curl -s http://127.0.0.1:18080/healthz'`。
4. 应用仅绑定 127.0.0.1:18080，公网访问需另配反向代理+域名+HTTPS。
