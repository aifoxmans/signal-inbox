# Signal Inbox 后端（Rust）

单 crate `server/`（axum 0.7 + tokio）。API 契约见 `docs/API.md`，严格按契约实现。

## 运行

```bash
export PATH=$HOME/.cargo/bin:$PATH
cd server
cargo build -j2
PORT=8080 DEMO_MODE=true ./target/debug/signal-inbox-server
# 模拟器联调（另一终端）
python3 ../scripts/onebot-simulator.py http://127.0.0.1:8080
cargo test -j2
```

配置见根目录 `.env.example`（PORT / JWT_SECRET / DEMO_MODE / STORE /
DATABASE_URL / LLM_* / ERP_* / ALERT_WEBHOOK_ALLOWLIST / WEB_DIST /
NAPCAT_IMAGE / DOCKER_ENABLED / HEALTH_CHECK_SECS）。
若存在 `web/dist`（或 WEB_DIST 指向），后端托管 SPA 并 fallback 到 index.html。

## 模块

| 文件 | 职责 |
|---|---|
| `src/lib.rs` | AppState、路由表、后台任务（worker/QR回收/健康检查/每日汇总骨架）、启动 |
| `src/config.rs` | 环境变量配置、web/dist 探测 |
| `src/models.rs` | 全部实体（serde）、套餐权益映射 |
| `src/store.rs` | `Store` trait + MemoryStore（默认）+ PostgresStore（feature） |
| `src/pipeline.rs` | 核心流水线、预筛、规则/LLM 评分、jobs worker、提醒、开放 webhook、审计、健康检查 |
| `src/qq.rs` | OneBot 反向 WS 网关、实例 8 态状态机、Mock/Docker 驱动、mock 登录/群种子 |
| `src/telegram.rs` | TG 会话（mock）、租约锁、FLOOD_WAIT、grammers 适配层（feature） |
| `src/routes.rs` | 业务 HTTP 接口（auth/计费/sources/QQ/TG/关键词/线索/提醒/ROI/导出/webhooks） |
| `src/integration.rs` | Discord/Reddit/手动提交/ERP 集成/系统状态/静态托管 |
| `src/auth.rs` | HS256 JWT（手写）、Auth 提取器（租户范围只来自 JWT） |
| `src/util.rs` | HMAC、密码哈希（salt+迭代 SHA-256）、SSRF 校验、LLM 文本清洗 |

## 流水线

入站统一消息 → 抑制名单 → RingBuffer（每租户+群最近 10 条/120s，作 context_before）
→ 连发合并（同作者 20s 内前文拼入）→ 刷屏熔断（单群 60s >120 条降级 10min，
命中永不丢）→ aho-corasick 预筛（include+intent 命中且无 exclude；关键词 CRUD 热生效）
→ 去重（内存 LRU + messages_seen）→ **未命中绝不落库** → jobs 队列
（pending/running/done/dead、attempts、120s 超时回收）→ Worker 评分：
LLM（OpenAI 兼容 /chat/completions，强制 JSON，注入脱敏动态反例 ≤15 条，
日额度校验）或规则评分降级（`scoring_degraded=true`，vendor_pitch 压制 ≤25）
→ ≥50 建 lead，≥70 发提醒（企微 webhook SSRF 校验 + web_push/email 占位记录，
5min 同群同作者合并）→ 开放 webhook（HMAC 签名、3 次退避重试、幂等键、deliveries 记录）。

注册租户时种子跨境卖家关键词包（品类/intent/exclude 中英词表，见 pipeline.rs）。

## QQ（模式 B）

- 反向 WS `GET /onebot/v11/ws?token=...`（或 Bearer），token 哈希映射 instance→tenant。
- 只读网关：仅下发 `get_login_info`/`get_group_list`；`POST /api/qq/instances/{id}/action`
  对发送类 action 硬拒绝 403 `ACTION_FORBIDDEN` 并审计。未授权私聊丢弃计数，未启用白名单的群丢弃。单独授权的会话走 [渠道会话](CHANNELS.md)。
- 实例 8 态状态机（非法流转拒绝）；创建 provisioning→awaiting_qr，QR 5 分钟未登录自动回收 archived。
- 驱动 trait：MockDriver（qr_payload 为 `napcat://login/<id>?mock=1`，注明 mock）/
  DockerDriver（docker CLI，cap_drop ALL、no-new-privileges、只读根、资源限额、独立 volume、
  反向 WS env）。`DOCKER_ENABLED=auto` 时无 docker 自动 mock 并在 `driver` 字段标明。
- DEMO_MODE 额外端点：`POST .../mock-login`、`POST .../mock-event`（与真实 WS 同一网关处理函数）。
  mock 登录种子 3 个模拟群（10001/10002/10003，默认 enabled=false）。
- 模拟器：`scripts/onebot-simulator.py`（stdlib，调 mock 端点并断言）；
  真实 WS 路径由 Rust 集成测试 `onebot_reverse_ws_real_socket` 验证。

## Telegram

会话 API + mock 驱动（code=12345；code=99999 或 3 次错码触发 FLOOD_WAIT 60s，记录 flood_wait_until）；
租约锁（内存租约表 TTL 90s + 同手机号重复拉起 409 LEASE_HELD）；白名单 chats（mock 种子 2 群）；
DELETE 销毁并释放租约。默认只读，授权会话通过在线会话持有的 MTProto 客户端发送。
`--features telegram-mtproto` 启用 grammers 适配层（Client 配置/登录码/登录签名封装）；
真实 update 入流水线需部署侧接 api_id/api_hash + 加密 session 存储。

## 账号代理 IP（server/src/proxy.rs）

- 全账号类型统一存 `Source.config.proxy`（scheme/host/port/username/password_enc）；
  密码 AES-256-GCM 加密，密钥由 JWT_SECRET 域分离派生（此前无加密机制）；轮换 JWT_SECRET 后
  旧代理密码不可解密（连接时报 PROXY_INVALID/解密失败，不静默直连），需用户重新填写。
  API/日志/审计只出现掩码（scheme/host/port/username/has_password）。
- TG：grammers-client 启用 `proxy` feature，`InitParams.proxy_url`（仅 socks5，创建/编辑时
  http/https 以 PROXY_SCHEME_UNSUPPORTED 拦截）；登录、update loop 重连、session 恢复均从
  source 配置重读代理。改代理后 POST reconnect 在 30s idle tick 内断开重连。
- QQ：NapCat 容器注入 ALL_PROXY/HTTP_PROXY/HTTPS_PROXY（大小写，含凭据 URL 编码）、
  NAPCAT_PROXY_ADDRESS/PORT（NapCat v4.5.22+ 发布说明称控制 socket 代理，语义未文档化）、
  NO_PROXY=localhost,127.0.0.1,<qq_server_host>（反向 WS 回连不走代理）。
  **NTQQ/NapCat 是否认这些 env、QQ 流量是否真经代理，未经证实**（无可靠文档/实测证据），
  UI 与 API 文档均如此标注。restart 改为重建容器（保留 volume）以应用新 env；
  容器 env 含明文代理密码，`docker inspect` 可见（与既有 WEBUI_TOKEN 同信任级别），禁止打印 docker args。
- Discord/Reddit：骨架/mock，配置已存；真实客户端必须经 `integration::http_client_for_source`
  （reqwest Proxy，含 socks feature）建 client，尚未对真实 API 验证。manual 不适用代理。
- POST /api/proxy/test：8s 超时，socks5 握手+CONNECT example.com:80 / http(s) 经代理请求；
  分类 connection_refused/timeout/auth_failed/protocol_error 等；元数据/链路本地 host 禁止
  （含解析结果），DNS rebinding 为残余风险（与既有 SSRF 说明一致）。

## Store / Postgres

业务逻辑只写一份，经 `Store` trait 访问。默认 MemoryStore（RwLock<HashMap>，demo 完整可用）。
`--features postgres` + `STORE=postgres` + `DATABASE_URL` 启用 PostgresStore：
sqlx 运行时查询（无宏，编译不需 DATABASE_URL），全部 26 张核心表 CRUD
（id/tenant_id/payload jsonb + 域列索引，见 `migrations/001_init.sql`）。
迁移含 RLS 启用与策略（`tenant_id=current_setting('app.current_tenant_id')::uuid`）
及连接池 `SET LOCAL`/非超级用户说明。PostgresStore 每查询也显式过滤 tenant_id（纵深防御）；
跨租户内部查找（登录邮箱/onebot token/ERP link）在生产需受限角色或 SECURITY DEFINER（迁移注释已说明）。

## ERP / 计费 / 健康 / 审计

- ERP：HMAC 签名校验（`X-ERP-Signature: sha256=<hmac>`；未配 secret 时仅 DEMO_MODE 放行）、
  租户映射、60s 一次性票据（哈希存储、exchange 后失效）、权益 webhook、push-erp（未配 ERP_BASE_URL 时 stub）。
- 计费：plans（trial/basic ¥299/pro ¥599/erp_addon ¥199 及权益映射）、checkout stub、
  confirm-stub（仅 DEMO）升级权益、订单列表。
- 健康：`GET /api/health/connections`；后台按 HEALTH_CHECK_SECS 检查心跳
  （>15min degraded、>60min offline 并生成 health alert）。
- 每日汇总：`POST /api/alerts/daily-digest` 生成 50–69 分汇总；后台每小时检查、09:00 UTC 自动跑（骨架）。
- 审计：授权登记、风险确认、action 拦截、导出、删除、票据、权益变更等写 audit_logs。

## 已知限制

- 密码哈希为 salt+迭代 SHA-256（避免重依赖），生产应换 argon2/bcrypt。
- SSRF 校验不防 DNS rebinding（公网域名解析到内网 IP），生产需解析固定/出口过滤。
- Discord webhook 验签为占位（生产需 Ed25519 验签）；Reddit 无凭据时 mock 帖子（标注 mock）。
- Discord bot_token 不落明文（仅记录 has_bot_token）；生产需加密 vault。
- web_push/email 提醒为占位记录（`web_push:stub`）。
- 预筛器每条消息重建 aho-corasick（demo 规模；生产按租户缓存+版本失效）。
- jobs 处理串行（process_lock）；生产可换多 worker + 行锁 claim。
- Docker 驱动真实 QR payload 需 NapCat 侧回传，当前为 pending 占位。
- CORS 全放行（demo），生产收紧 origins。
