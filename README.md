# Signal Inbox / 群线索雷达

在用户合法有权查看的群聊与公开社区中，实时发现求购信号，AI 打分去噪后提醒销售真人回复，并沉淀线索全生命周期与 ROI 归因。多租户 SaaS：独立版 + Kuaxixing ERP 集成版共用一套线索引擎。

方案依据：`群线索MVP方案v2.1-闭环与对外支持增强版`（Tier1 官方通道 / Tier2 租户自有账号只读代理分层；QQ NapCat 模式 B 平台托管、Telegram App ID/MTProto）。

## 快速开始（Demo 模式，无需 Docker/Postgres/任何账号）

```bash
export PATH=$HOME/.cargo/bin:$PATH
cd web && npm install --no-audit --no-fund && npm run build && cd ..
cd server && cargo run -j2        # 默认 DEMO_MODE=true, STORE=memory, PORT=8080
# 打开 http://localhost:8080 注册租户即可使用；QQ/TG 为 mock 驱动（模拟扫码/验证码12345）
```

## 自动验证

```bash
cd server && cargo test -j2
cd .. && python3 scripts/e2e.py   # 启动 demo 后端跑全链路断言，报告 scripts/e2e-report.txt
python3 scripts/onebot-simulator.py --help
```

## 生产形态

```bash
cp .env.example .env   # 修改全部密钥，DEMO_MODE=false, STORE=postgres
docker compose up -d --build
```

Postgres 模式：`STORE=postgres DATABASE_URL=postgres://...`，后端以 `--features postgres` 构建（sqlx 运行时查询 + migrations/001_init.sql 含 RLS 策略）。内存 Store 与 Postgres Store 共用同一业务逻辑。

Telegram 真实 MTProto：`cargo build --features telegram-mtproto`（grammers 适配层），需配置 TG_API_ID/TG_API_HASH。
LLM 精排：配置 LLM_BASE_URL/LLM_API_KEY/LLM_MODEL（OpenAI 兼容）；未配置时规则评分降级并在界面明示。

## 目录

- `server/` Rust 后端（axum+tokio）：多租户/流水线/连接器网关/实例管理/ERP/计费
- `web/` React+Vite+TS 前端
- `migrations/` Postgres 迁移（含 RLS）
- `scripts/` OneBot 模拟器与 E2E 验证
- `docs/API.md` 前后端 API 契约；`docs/backend.md` 后端说明
- `DELIVERY.md` 交付报告（完成清单/验证证据/未完成与需配合项）

## 合规红线（代码强制）

只读：QQ 网关硬拦截发送类动作、TG 无写操作路径；私聊事件丢弃；群白名单逐个启用；不拉成员名单；未命中消息不落库；Tier2 风险确认留痕。NapCat 为非官方协议端，对外付费托管以取得商业授权为门槛（见方案附录 A）。
