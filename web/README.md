# Signal Inbox Web 前端

React 19 + Vite 6 + TypeScript，手动脚手架，无 UI 库/路由库（自写 hash 路由 + CSS）。
严格按 `../docs/API.md` 契约调同源 `/api` 接口；token 存 localStorage（`si_token`），401 自动跳登录。

## 开发 / 构建

```bash
npm install --no-audit --no-fund
npm run dev     # http://localhost:5173，/api 与 /onebot 代理到 localhost:8080
npm run build   # tsc 类型检查 + vite build，产物 dist/（后端托管 web/dist + SPA fallback）
npm run preview # 预览构建产物
```

## 页面（hash 路由）

| 路由 | 页面 |
|---|---|
| `#/inbox` | 线索收件箱：筛选/分页/详情抽屉（QQ 3 秒定位卡、状态流转、标注、双版草稿、推 ERP、抑制作者、作者历史、事件线） |
| `#/manual` | 手动提交评分 |
| `#/roi` | ROI 看板：漏斗、按平台/品类、成交、中位响应、周报 |
| `#/sources` | 数据源（Tier 徽章、Tier2 风险确认、群白名单开关） |
| `#/qq` | QQ 实例：创建、扫码区（qr_payload + 占位二维码 + 3s 轮询 + mock 登录）、群白名单、重启/删除 |
| `#/telegram` | Telegram：手机号+风险确认、验证码（mock 12345）/2FA、白名单、销毁 |
| `#/keywords` | 关键词包（include/intent/exclude 分组增删） |
| `#/offer` | Offer Profile 编辑 |
| `#/health` | 连接健康（掉线标红） |
| `#/billing` | 套餐/权益/checkout stub→confirm-stub 模拟升级/订单 |
| `#/settings` | 企微提醒+测试、开放 Webhook+投递记录、抑制名单、数据导出、删租户数据、审计日志 |

顶部栏：租户名、套餐、LLM 降级提示（轮询 `/api/system/status`）、退出。

## ERP iframe 模式

- `?embed=erp`：隐藏侧边栏品牌区、紧凑布局、顶栏显示「ERP 内嵌」。
- `?ticket=xxx`：自动调 `POST /api/integration/erp/ticket/exchange` 换 token 登录，并从 URL 移除 ticket（单次使用，防刷新重兑）。
- 两者可组合：`/?embed=erp&ticket=xxx#/inbox`

## 已知限制 / 契约缺口

- `POST /api/qq/instances/{id}/mock-login` 不在 API.md 契约中（任务要求实现「模拟扫码登录」按钮），后端需补此端点，否则点击报错提示。
- 二维码为占位格子图 + qr_payload 文本展示；真实二维码需后端/网关提供图片或前端引入 qrcode 库渲染 payload。
- 负责人分配为手填 assignee_id（契约无成员列表接口 `GET /api/members`）。
- Discord/Reddit 仅在数据源页登记 kind，未做专用 connect 表单（契约有 `/api/discord/connect`、`/api/reddit/connect`，可后续补）。
- Webhook/抑制删除按 `DELETE /api/webhooks/{id}`、`DELETE /api/suppressions/{id}` 调用，契约只写了 `GET/POST/DELETE /api/webhooks` 未明确路径参数形式。
- 审计日志字段（action/actor_id/detail）契约未定义，前端做了多字段兜底。
- ROI by_platform/by_category 元素结构契约未定义，前端按 `{platform|category, leads|count, won?, deal_amount_cny?}` 兜底解析。
