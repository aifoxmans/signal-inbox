# Signal Inbox 交付报告（v2.1 方案落地）

日期：2026-12-11。项目路径：`~/workspace/signal-inbox/`（本地 git 仓库，未 push、未部署、未登录任何 QQ/TG 账号、未联系外部服务）。

## 启动方法（Demo，无需 Docker/Postgres/账号）

```bash
export PATH=$HOME/.cargo/bin:$PATH
cd ~/workspace/signal-inbox/web && npm install --no-audit --no-fund && npm run build && cd ..
cd server && cargo run -j2     # DEMO_MODE=true, STORE=memory, http://localhost:8080
```

打开 http://localhost:8080 注册租户即可：QQ 页创建实例→「模拟扫码登录」→勾选群白名单→用模拟器推消息；TG mock 验证码 12345；手动提交可直接打分。

验证命令：`cd server && cargo test -j2`；`python3 scripts/e2e.py`；`python3 scripts/onebot-simulator.py http://127.0.0.1:8080`（需后端在跑）。

## 功能完成清单

后端 Rust（axum+tokio，~4500 行）：多租户注册/登录 JWT、租户隔离、entitlements 权益、sources Tier1/2 授权登记+风险确认审计、communities 白名单、关键词包热更新（注册种子跨境卖家词包）、内存预处理（Ring Buffer 10条/120s、连发合并、刷屏熔断不丢命中、aho-corasick 预筛、LRU+messages_seen 去重、未命中不落库）、jobs 队列（重试/死信/超时回收）+ LLM 精排 Worker（OpenAI 兼容、强制 JSON、脱敏+注入清洗的动态反例 ≤15、日额度；无 key 规则评分降级并明示 scoring_degraded）、leads 收件箱 API、生命周期状态机+lead_events、feedback、Offer Profile+双版草稿、alerts（企微 webhook SSRF 防护/Web 推送占位/每日汇总/5 分钟合并）、suppressions、audit_logs、数据导出/删除、连接健康+掉线告警、开放 Webhook（HMAC 签名/重试/幂等/投递记录）、ERP 集成（HMAC 租户映射/60s 一次性票据/权益 webhook/线索推送 stub）、计费套餐状态机（支付 stub）、ROI 漏斗+周报、SPA 静态托管。

数据层：MemoryStore（默认完整可用）+ PostgresStore（sqlx 运行时查询，feature `postgres`）共用业务逻辑；`migrations/001_init.sql` 26 表+索引+RLS 策略。

QQ：OneBot11 反向 WS 网关（令牌鉴权、私聊丢弃、白名单外丢弃、heartbeat、echo）、发送类动作硬拒绝 403+审计、仅放行 get_login_info/get_group_list、实例 8 态状态机+5 分钟扫码回收、Docker 驱动接口（硬化参数）+Mock 驱动（无 docker 自动降级并标 driver=mock）、OneBot 模拟器脚本。

TG：登录流程 API（验证码/2FA 不落库）、租约锁、FLOOD_WAIT 退避、白名单、无写操作路径、mock 驱动；grammers 适配层在 feature `telegram-mtproto` 后且编译通过；update 入流水线已接线（2026-12-11 补：`run_update_loop` 只读消费 NewMessage→白名单/私聊/自发消息门控→pipeline::ingest，`sync_dialogs` 把已加入群登记为默认禁用待勾选白名单，租约心跳+销毁即停；门控逻辑 3 个单测覆盖，真实账号联调仍待 api_id/api_hash+验证码）。

Discord/Reddit：连接器接口+配置登记+回调/轮询骨架+mock 验证；手动提交完整可用。

前端 React/Vite/TS（~1530 行）：登录/注册、收件箱（筛选/详情/QQ 3 秒定位卡/状态流转/一键标记/双版草稿/推送 ERP/抑制）、数据源与白名单、QQ 扫码页（模拟联调）、TG 登录页、手动提交、关键词包、Offer Profile、连接健康、ROI 看板、套餐计费（stub）、设置（企微/开放 webhook/导出/删除/审计）、ERP iframe 模式（?embed=erp、?ticket= 自动兑换）。

部署文件：docker-compose.yml（server+Postgres+NapCat 模板）、Dockerfile、.env.example（无真实密钥）。

## 验证证据（协调者亲自复跑，2026-12-11）

- `cargo test -j2`：17/17 通过（8 单元 + 9 集成，含跨租户隔离、网关拦截、私聊丢弃、未命中不落库、去重、状态机 409、票据单次、webhook 签名、SSRF、真实 WS socket）。
- `cargo check --features postgres` 与 `--features telegram-mtproto`：均编译通过（后端代理验证）。
- `python3 scripts/e2e.py`：**45/45 通过**（注册→QQ 模拟登录→白名单→求购消息→95 分线索+定位卡→企微提醒与开放 Webhook 签名投递→草稿→反馈→状态流转到 won→ROI→ERP 票据→计费升级→导出；报告 scripts/e2e-report.txt）。
- `scripts/onebot-simulator.py`：ALL PASS（线索 95 分）。
- 前端 `npm run build`：通过，JS 294.25 kB（gzip 89.41 kB）；后端托管 dist 首页 200。

## mock 与真实的边界（不夸大）

已真实实现并验证：全部业务逻辑、流水线、网关协议处理、状态机、隔离、安全校验、前端全页面。
仅 mock/stub（需外部条件才能真实验证）：QQ 扫码登录与 NapCat 容器（无 docker/账号）、TG 真实 MTProto 登录与真实 update 流（无账号/api_id；接线代码已就绪并单测，差真实登录验证）、LLM 精排（无 key，走规则降级）、Discord/Reddit 真实数据（无凭据）、企微真实投递（本地接收器验证）、ERP 真实对接（签名协议+stub）、支付（stub 状态机）、Web Push/邮件（占位记录）。

已知限制：密码哈希为 salt+迭代 SHA-256（生产换 argon2）；SSRF 不防 DNS rebinding；CORS demo 全放行；连发合并会把同作者 20 秒内前文拼入线索文本（上下文与原文未完全分离）；预筛每消息重建 AC、jobs 串行（demo 规模）；二维码为占位图+payload 文本；负责人分配手填 ID（无成员列表接口）。

## 需 Elon 配合项（醒后处理，不阻塞 demo）

1. NapCat 商业授权申请：主体/实例规模/联系方式/授权费上限（方案附录 A 申请稿已备）——对外付费托管上线门槛。
2. 真实验证账号：1 个 QQ 小号（模式 B 扫码+真实群）、TG 账号与平台 api_id/api_hash（my.telegram.org 注册）、LLM API key（OpenAI 兼容即可）。
3. Phase 0 种子群清单与聚焦品类（决定词包与验证口径）。
4. 部署目标：服务器与域名、是否接 Kuaxixing ERP 生产（ERP_SHARED_SECRET 与商机接口字段对齐）。
5. 支付渠道选择（微信/支付宝商户）与发票方案；Discord/Reddit 是否首版真实接入及凭据。
6. 法务：用户协议/隐私政策/Tier2 风险确认文案审核。
