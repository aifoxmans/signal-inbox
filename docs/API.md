# Signal Inbox API 契约（前后端共用，v1）

Base: 同源 `/api`。JSON。错误格式：`{"error":{"code":"...","message":"..."}}`，HTTP 状态码对应。
鉴权：`Authorization: Bearer <JWT>`（HS256，claims: sub=user_id, tid=tenant_id, role, exp）。
所有租户数据接口从 JWT 取 tenant_id，禁止客户端传 tenant_id 决定数据范围（跨租户隔离）。

## Auth
- POST /api/auth/register {tenant_name,email,password} -> {token,user:{id,email,role},tenant:{id,name,plan}}
- POST /api/auth/login {email,password} -> 同上
- GET /api/me -> {user,tenant,entitlements}

## Entitlements / 计费
- GET /api/entitlements -> {plan,max_qq_accounts,max_tg_accounts,max_communities,max_seats,llm_daily_limit,retention_days,llm_used_today,status,current_period_end}
- GET /api/billing/plans -> [{code,name,price_cny_month,features:[..]}]  (trial/basic/pro/erp_addon)
- POST /api/billing/checkout {plan} -> {order_id,plan,amount_cny,status:"pending",pay_url:null,stub:true}
- POST /api/billing/orders/{id}/confirm-stub -> {order_id,status:"paid",plan} （仅 DEMO_MODE，模拟支付成功并升级权益）
- GET /api/billing/orders -> [order]

## Sources / Communities
- GET /api/channels -> [channel] 统一渠道实例（QQ/TG 以实例为状态真相源，source 不重复；status 归一 online|degraded|offline|awaiting_verify|pending|archived|error，含 communities_enabled/total、leads_today、proxy 掩码）
- GET/PUT /api/llm-settings {base_url,model,api_key?(空=保留),clear_api_key?,enabled} -> {base_url,model,enabled,configured,api_key_masked}（key AES-GCM 加密存储永不回显；租户配置优先于 env，停用=规则评分）
- POST /api/llm-settings/test -> {ok,model,latency_ms,error?}
- GET /api/sources -> [source]  source={id,kind:qq|telegram|discord|reddit|manual,tier:1|2,name,status,authorized_by,authorized_at,risk_ack_version,last_heartbeat_at,created_at}
- POST /api/sources {kind,name,risk_ack:boolean,proxy?} -> source （Tier2 必须 risk_ack=true 否则 400 RISK_ACK_REQUIRED；自动登记授权与审计）
- DELETE /api/sources/{id} -> {ok:true}
- GET /api/sources/{id}/communities -> [{id,external_id,name,enabled,platform}]
- POST /api/sources/{id}/communities {external_id,name} -> community（默认 enabled=false，白名单需显式启用）
- PUT /api/communities/{id} {enabled} -> community

## QQ 实例（模式B，mock 驱动可联调）
- POST /api/qq/instances {name?,proxy?} -> {id,source_id,state,onebot_token（仅创建时返回一次）,qr_payload,created_at}（受 entitlements.max_qq_accounts 限制）
- GET /api/qq/instances -> [instance 不含 token]
- GET /api/qq/instances/{id} -> instance {state: provisioning|awaiting_qr|qr_scanned|needs_verify|online|degraded|offline|archived, qq_uin?, last_heartbeat_at, qr_expires_at}
- GET /api/qq/instances/{id}/login-qrcode -> {qr_payload,expires_at,state}
- GET /api/qq/instances/{id}/groups -> {groups:[{external_id,name,enabled,kind:group|guild_channel}],synced,sync_timeout,guild_synced,guild_note}（实例 online 时并发下发 get_group_list 与 get_guild_list→get_guild_channel_list 并等待 echo 落库最多 5 秒，新群/新子频道同一次响应可见；频道子频道 external_id 为 `guild:{guild_id}:{channel_id}`，名称「频道名 / 子频道名」，默认未启用。**NapCat v4.18.42 的 get_guild_list 是空实现（返回 null）、无 get_guild_channel_list、且不把频道消息转成 OneBot 事件**（已查镜像内 napcat.mjs），此时 guild_synced=false 且 guild_note 说明原因，群聊同步不受影响；网关侧已按 go-cqhttp 频道扩展格式兼容解析，待能返回频道数据的实现验证）
- PUT /api/qq/instances/{id}/groups {groups:[{external_id,name,enabled}]} -> 同上对象（保存后不等待同步，synced=false,sync_timeout=false）
- POST /api/qq/instances/{id}/restart -> instance
- DELETE /api/qq/instances/{id} -> {ok:true}（归档+销毁会话）
- OneBot 反向 WS：GET /onebot/v11/ws?token=<onebot_token> （或 Authorization: Bearer token / X-Self-ID 头）
  事件：OneBot11 group message {post_type:"message",message_type:"group",group_id,user_id,message_id,raw_message,sender:{nickname,card},time}
  未单独授权的私聊事件丢弃；通用网关仅下发 get_login_info/get_group_list/get_guild_list/get_guild_channel_list（只读）；频道消息（message_type=guild/channel 或带 guild_id+channel_id）仅白名单启用的子频道进管线，线索 platform=qq_guild；任何发送类 action 请求（经 HTTP 网关测试端点 POST /api/qq/instances/{id}/action {action,params}）硬拒绝 403 ACTION_FORBIDDEN 并审计。

## Telegram 会话（含 mock 驱动）
- POST /api/telegram/sessions {phone,risk_ack,proxy?}（proxy 仅 socks5） -> {id,state:"awaiting_code",source_id}
- POST /api/telegram/sessions/{id}/verify {code,password?} -> {id,state:"online"}（验证码/2FA 不落库；mock: code=12345 通过，password 任意非空或省略）
- GET /api/telegram/sessions -> [session]
- GET /api/telegram/sessions/{id}/chats -> [{external_id,name,enabled}]
- PUT /api/telegram/sessions/{id}/chats {chats:[...]} -> 更新白名单
- DELETE /api/telegram/sessions/{id} -> {ok:true} 销毁会话

## 渠道会话

接入和权限见 [CHANNELS.md](CHANNELS.md)。使用租户 Bearer JWT。路径中的 room 为本地会话 UUID。平台账号、收件人和引用目标从服务器记录解析。

| 接口 | 说明 |
|---|---|
| GET /api/dialogs | rooms、sources、groups、agents、sites、me、admin |
| POST /api/dialogs | 管理员提交 source（渠道 source_id）、kind（group/private）、peer（数字字符串）、name（私聊备注）、mode（monitor/manual/assist/auto）、ack=true。更新必须带当前 version |
| GET /api/dialogs/{room} | 返回 room、messages，最近 80 条按时间正序。before 传本地消息 UUID 获取更早一页 |
| POST /api/dialogs/{room} | 提交 action。claim 认领，transfer 携带 agent，release 解除认领，read 标为已读，off 停用 |
| 同上 | send 携带 text、client_id（8–120 字节）及可选 reply（本会话来信 UUID）。返回本地消息和 state。网络中断后用原 client_id 查询重试，勿自动换号重发 |
| 同上 | suggest 生成回复草稿，topic 建议讨论话题，lead 按 message 补录线索，remind 按 minutes 设置一次提醒（0 清除，最长 30 天） |

配置字段 vision 开启识图，site 绑定本站知识库，自动接待要求 site、auto_ack=true，cooldown 为 5–3600 秒。Telegram 的识图和 AI 模式均需在每次配置时单独确认 tg_consent=true。服务端审计负责人和配置版本。租户订阅 Socket.IO 的 dialog.updated 获取变更提醒后重新读取会话。

## Discord / Reddit
- POST /api/discord/connect {bot_token?,guild_id?,proxy?} -> source（配置登记，mock 验证）
- POST /webhooks/discord {type?,...} -> {ok:true}（回调骨架，验签占位配置）
- POST /api/reddit/connect {subreddit,proxy?} -> source
- POST /api/reddit/poll-now -> {fetched:n,leads_created:n}（无凭据时 mock 数据）

## 账号代理 IP（所有账号类型，手动提交除外）
- proxy 对象：`{scheme:"socks5|http|https",host,port,username?,password?}`，留空/不传 = 直连。
  创建入口：QQ 实例、TG 会话、Discord/Reddit 连接、通用 Source 均可带 `proxy`。
  手动（manual）无网络连接，带 proxy 返回 400 `PROXY_NOT_APPLICABLE`。
  Telegram 仅 socks5，非 socks5 返回 400 `PROXY_SCHEME_UNSUPPORTED`；其余校验失败 400 `INVALID_PROXY`；
  元数据/链路本地 host（169.254.0.0/16、metadata.google.internal 等）400 `PROXY_HOST_BLOCKED`。
- 存储：`Source.config.proxy`，密码 AES-256-GCM 加密（密钥由 JWT_SECRET 派生；轮换 JWT_SECRET 后
  旧密码不可解密，需重新填写）。API 视图（source/QQ instance/TG session/health）只回掩码
  `proxy:{scheme,host,port,username,has_password}|null`，密码永不回显、不进日志/审计/导出。
- PUT /api/sources/{id}/proxy {proxy:{...}|null} -> {source_id,kind,proxy(掩码),needs_reconnect:true}
  编辑/清除（null=直连）；编辑时 `keep_password:true` 且不填 password = 保留原密码。保存后需重连/重启生效。
- POST /api/sources/{id}/reconnect -> 一键生效：QQ 重建 NapCat 容器（保留 volume，带新代理 env）；
  Telegram 触发 update loop 重启按新 proxy_url 重连（30 秒内）；Discord/Reddit 为骨架，仅保存配置。
  另有 POST /api/telegram/sessions/{id}/reconnect、QQ 原 restart 端点同样重建容器。
- POST /api/proxy/test {proxy:{...},kind?} 或 {source_id}（测已保存配置，密码不出服务端）
  -> {ok,category:"ok|connection_refused|timeout|auth_failed|protocol_error|dns_error|blocked|unreachable",message,latency_ms,proxy(掩码)}
  服务端 8 秒超时轻量验证：socks5 握手+认证+CONNECT example.com:80；http/https 经代理请求 example.com。
  代理 host 是用户自填的出站目标（功能本身），但元数据/链路本地地址禁止探测（含域名解析到该类地址）。
- 生效方式：TG = grammers InitParams.proxy_url（登录/update loop/session 恢复同一代理）；
  QQ = 容器注入 ALL_PROXY/HTTP_PROXY/HTTPS_PROXY/all_proxy/http_proxy/https_proxy（含凭据）
  + NAPCAT_PROXY_ADDRESS/PORT + NO_PROXY（回连本服务直连）。NapCat v4.5.22+ 发布说明提到
  NAPCAT_PROXY_* 控制其 socket 代理，但协议/认证语义无文档，NTQQ 是否实际经代理出网**未经证实**，
  需自行验证出口 IP；Discord/Reddit 真实 HTTP 客户端接入时经 reqwest Proxy 出网（当前骨架/mock）。

## 手动提交
- POST /api/manual/submit {text,source_label?,author_label?} -> {lead_id?,score,is_lead,reason,degraded}

## 关键词包 / Offer Profile
- GET /api/keywords -> {packs:[{id,name}],keywords:[{id,pack_id,term,kind:include|intent|exclude,weight,enabled}]}
- POST /api/keywords {term,kind,weight?} -> keyword（热更新预筛器）
- DELETE /api/keywords/{id} -> {ok:true}
- GET /api/offer-profile -> {content,hook,forbidden_words} | null
- PUT /api/offer-profile {content,hook,forbidden_words} -> profile

## 线索收件箱 / 闭环
- GET /api/leads?status=&min_score=&platform=&q=&limit=&offset= -> {items:[lead],total}
  lead={id,platform,community_external_id,community_name,author_external_id,author_name,text,context_before,score,intent_type,category,urgency,budget_signal,reason,reply_angle,status,assignee_id,feedback,created_at,first_replied_at,deal_amount_cny,erp_pushed,scoring_degraded,locate_card:{group_name,group_id,author_name,occurred_at,text,context_before}|null}
- GET /api/leads/{id} -> {lead,events:[{id,event_type,from_status,to_status,actor_id,note,created_at}],author_history:[lead摘要]}
- POST /api/leads/{id}/status {status,note?,deal_amount_cny?} -> lead（状态机校验，非法流转 409）
  状态: new->viewed->replied->connected->negotiating->won|lost|invalid（允许跳级向前、任意->invalid；终态 won/lost/invalid 不可再流转，invalid 可恢复到 new）
- POST /api/leads/{id}/feedback {feedback:"is_customer"|"not_customer"|"vendor_pitch"} -> lead
- POST /api/leads/{id}/draft -> {group_reply,private_reply,degraded}（注入 Offer Profile；无 LLM key 时模板生成并 degraded=true）
- POST /api/leads/{id}/assign {assignee_id} -> lead
- POST /api/leads/{id}/push-erp -> {ok,erp_ref,stub}（未配置 ERP 时 stub 成功并标记）
- POST /api/leads/{id}/suppress-author -> {ok:true}

## 提醒 / 抑制 / 审计 / 健康 / ROI
- GET /api/alerts -> [alert]  PUT /api/alert-settings {wecom_webhook_url?,email?,web_push_enabled,high_score_threshold=70,cooldown_minutes=30,alert_on_health=true}（高分/掉线/需重新验证推企业微信，同类冷却合并防刷屏）（企微 URL 做 SSRF 校验：仅 https 且域名在白名单 qyapi.weixin.qq.com，demo 允许配置 ALERT_WEBHOOK_ALLOWLIST 追加本地 mock 域名）
- GET /api/alert-settings
- POST /api/alerts/test -> {ok,delivered:[..]}
- GET/POST/DELETE /api/suppressions （{platform,external_id,kind:author|community,note}）
- GET /api/audit-logs?limit=&action=&from=YYYY-MM-DD&to=YYYY-MM-DD 延续数组格式。按 UTC 日期过滤，含起止日。动作按包含匹配。
- GET /api/audit-logs?page=1&limit=25&cursor= 按时间、ID 倒序读取摘要，沿用上述筛选，返回 items 和 next_cursor。游标为空即末页。GET /api/audit-logs/{id} 仅返回本租户的指定详情。
- GET、PUT /api/audit-settings 读取、保存本租户的 enabled 和 days。定期清理默认关闭，建议值 90 天，可选 1 至 3650 天。启用后服务启动时和此后每小时清理到期记录。POST /api/audit-cleanup 提交 days 和 confirm=true，单次清理不修改策略。仅管理员可保存或清理，每次最多删除 10000 条，按每批 1000 条执行。策略变更和有效清理记入审计日志。
- GET、PUT、DELETE /api/s3c-settings 查看、保存、恢复默认存储配置。管理员提交 base_url、bucket、prefix、token，控制地址从 base_urls 选择。首次保存和换地址需填写 Token。POST /api/s3c-settings/test 接受相同的字段，申请并取消签名，不保存设置。详见 [S3C 配置](WEBCHAT.md#运行与数据边界)。
- GET /api/health/connections -> [{source_id,kind,name,status,last_heartbeat_at,last_message_at,error_code}]
- GET /api/stats/roi?days=30 -> {funnel:{leads,replied,connected,negotiating,won,lost,invalid},deal_amount_cny,by_platform:[],by_category:[],median_first_response_minutes,feedback_marked_ratio}
- GET /api/stats/weekly-report -> {text,metrics:{...}}
- GET /api/export -> 租户数据 JSON 导出（leads/sources/keywords/feedback）
- DELETE /api/tenant/data -> {ok:true} 删除租户业务数据（保留账号，审计留痕）

## 开放 Webhook
- GET/POST/DELETE /api/webhooks {url,secret?,events:["lead.created","lead.status_changed"]}（SSRF 校验同上但允许配置白名单；签名头 X-Signal-Signature: sha256=<hmac>，X-Signal-Event, X-Signal-Delivery 幂等键）
- GET /api/webhooks/deliveries -> [{id,event,status,attempts,last_error,created_at}]

## ERP 集成（服务端签名：X-ERP-Signature: sha256=<hmac_sha256(body, ERP_SHARED_SECRET)>）
- POST /api/integration/erp/tenants {erp_tenant_id,name,admin_email,plan} -> {tenant_id,linked:true}
- POST /api/integration/erp/ticket {erp_tenant_id,email} -> {ticket,expires_in:60}
- POST /api/integration/erp/ticket/exchange {ticket} -> {token,user,tenant}（单次使用，二次 401）
- POST /api/integration/erp/entitlements {erp_tenant_id,plan,status} -> entitlements（权益 webhook）

## 系统
- GET /api/system/status -> {version,store:"memory|postgres",demo_mode,llm_configured,llm_degraded,uptime_seconds,counts:{tenants,leads,jobs_pending,jobs_dead}}
- GET /healthz -> {ok:true}
前端静态托管：后端若存在 web/dist 则托管 / 并 SPA fallback。

## 实时推送（socket.io）

- 连接：同源 `/socket.io/`，握手 `auth: {token: <JWT>}`；token 无效返回
  `connect_error UNAUTHORIZED`。服务端按 JWT 的 tenant 加入房间
  `tenant:{tid}`，事件只推本租户。
- Web 客服渠道的头像由 GET /api/channels 返回的 logo 提供。channel.updated 省略未变化的 logo，客户端保留原值。显式空值表示清除头像。
- 前端增量合并以下事件。
  `ready {tenant_id}`、`channel.updated {channel}`、
  `channel.removed {channel_id}`、`qq.instance {instance}`（含 QR）、
  `lead.created {lead}`、`lead.updated {lead}`、
  `notify {msg, kind}`、`system.status {llm_configured, llm_degraded}`。
- REST 仍负责初始加载与所有操作；socket 只推增量。客户端断线自动
  重连，重连后做一次 REST 全量对账；socket 不通时前端低频轮询兜底。
- nginx 需 websocket Upgrade 配置，见 docs/DEPLOY.md「实时推送」。

## Web 在线客服

接入示例和配置见 [WEBCHAT.md](WEBCHAT.md)。客服入口不需要线索渠道。后台调用使用现有租户 Bearer JWT，访客使用独立的不透明令牌。

| 方法和路径 | 行为 |
|---|---|
| GET / POST /api/webchat/sites | 列表、创建或依 id 更新。bound 控制绑定，enabled 控制对外开放，rotate 轮换密钥。保存接口仅在创建与轮换时返回 signing_key。logo 允许 HTTPS 或 WebP、PNG、JPEG、GIF 的 Base64（可省略数据 URL 前缀），最大 256 KiB（解码后） |
| POST /api/webchat/sites/{id}/signing-key | 当前租户管理员读取 signing_key。响应禁止缓存并记录读取审计 |
| GET /api/webchat/sites/{id}/apps | origins、wechat 和 alipay 接入配置 |
| GET /api/webchat/conversations | 返回 items、agents 和 me |
| POST /api/webchat/conversations | conversation 与 action，支持 claim、transfer（agent）、close、read（seq）、lead（text） |
| POST /api/webchat/presence | online 布尔值，值班时每 18 秒续约 |
| GET / POST /api/webchat/messages | conversation 查询历史或发送 text、file、client_id |
| GET / POST /api/webchat/knowledge | site 查询或管理条目。quick 表示快捷回复，published 控制发布，delete 删除 |
| POST /api/webchat/knowledge/test | site、question，返回 answer 或 null |
| GET /api/webchat/stats | 按 site、platform、assignee、from 和 to（毫秒，左闭右开）筛选统计明细 |
| POST /api/public/chat/session | site、platform（web、h5、wechat、alipay）、origin 或 app_id，可附 identity 或 resume |
| GET / POST /api/public/chat/messages | 历史和新消息，客户端生成稳定的 client_id，重试复用该值，支持 text、file、human、contact |
| POST /api/public/chat/read | conversation 和 seq 标记最新已读 |
| POST /api/public/chat/logout | 撤销访客凭证 |
| POST /api/public/chat/files | 凭客服 JWT 或访客凭证提交 JSON，含稳定的 client_id（8–120 字节）、size（24–5242880 字节）、content_type（image/png、image/jpeg、image/webp）。返回 id 及 upload，已完成的幂等请求返回 id 和 committed |
| POST /api/public/chat/files/{id}/complete | 上传者在 PUT 成功后确认。仅 committed 为 true 后方可把 id 作为消息 file |
| POST /api/public/chat/files/{id}/abort | 上传者放弃未提交的上传。提交结果未知时重试 complete |
| POST /api/public/chat/files/{id}/access | 同租户客服或关联访客获取临时 GET request 及 mime。旧文件返回 legacy 为 true |
| GET /api/public/chat/files/{id} | 仅凭客服 JWT 或该访客凭证读取旧版私有附件 |

upload 和 request 中的 method、url、headers 必须原样使用，headers 的值可能是数组。上传直接 PUT 文件原始字节。向存储域名发请求时不要附加业务凭证、Cookie 或表单包装。签名过期后重新申请，禁止持久化或记录签名 URL。

消息查询按时间升序返回，默认最近 80 条。before 和 after 使用消息 UUID 游标。访客连接 /ws/webchat 后五秒内发送访客令牌作为首个文本帧，收到 sync 时通过 HTTP 增量补拉。后台继续通过 Socket.IO 接收 chat.updated。
