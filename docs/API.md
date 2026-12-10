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
- GET /api/sources -> [source]  source={id,kind:qq|telegram|discord|reddit|manual,tier:1|2,name,status,authorized_by,authorized_at,risk_ack_version,last_heartbeat_at,created_at}
- POST /api/sources {kind,name,risk_ack:boolean} -> source （Tier2 必须 risk_ack=true 否则 400 RISK_ACK_REQUIRED；自动登记授权与审计）
- DELETE /api/sources/{id} -> {ok:true}
- GET /api/sources/{id}/communities -> [{id,external_id,name,enabled,platform}]
- POST /api/sources/{id}/communities {external_id,name} -> community（默认 enabled=false，白名单需显式启用）
- PUT /api/communities/{id} {enabled} -> community

## QQ 实例（模式B，mock 驱动可联调）
- POST /api/qq/instances {name?} -> {id,source_id,state,onebot_token（仅创建时返回一次）,qr_payload,created_at}（受 entitlements.max_qq_accounts 限制）
- GET /api/qq/instances -> [instance 不含 token]
- GET /api/qq/instances/{id} -> instance {state: provisioning|awaiting_qr|qr_scanned|needs_verify|online|degraded|offline|archived, qq_uin?, last_heartbeat_at, qr_expires_at}
- GET /api/qq/instances/{id}/login-qrcode -> {qr_payload,expires_at,state}
- GET /api/qq/instances/{id}/groups -> [{external_id,name,enabled}]（网关向实例下发 get_group_list，mock 返回模拟群）
- PUT /api/qq/instances/{id}/groups {groups:[{external_id,name,enabled}]} -> 更新白名单
- POST /api/qq/instances/{id}/restart -> instance
- DELETE /api/qq/instances/{id} -> {ok:true}（归档+销毁会话）
- OneBot 反向 WS：GET /onebot/v11/ws?token=<onebot_token> （或 Authorization: Bearer token / X-Self-ID 头）
  事件：OneBot11 group message {post_type:"message",message_type:"group",group_id,user_id,message_id,raw_message,sender:{nickname,card},time}
  私聊事件丢弃；服务端仅下发 get_login_info/get_group_list；任何发送类 action 请求（经 HTTP 网关测试端点 POST /api/qq/instances/{id}/action {action,params}）硬拒绝 403 ACTION_FORBIDDEN 并审计。

## Telegram 会话（mock 驱动）
- POST /api/telegram/sessions {phone,risk_ack} -> {id,state:"awaiting_code",source_id}
- POST /api/telegram/sessions/{id}/verify {code,password?} -> {id,state:"online"}（验证码/2FA 不落库；mock: code=12345 通过，password 任意非空或省略）
- GET /api/telegram/sessions -> [session]
- GET /api/telegram/sessions/{id}/chats -> [{external_id,name,enabled}]
- PUT /api/telegram/sessions/{id}/chats {chats:[...]} -> 更新白名单
- DELETE /api/telegram/sessions/{id} -> {ok:true} 销毁会话

## Discord / Reddit
- POST /api/discord/connect {bot_token?,guild_id?} -> source（配置登记，mock 验证）
- POST /webhooks/discord {type?,...} -> {ok:true}（回调骨架，验签占位配置）
- POST /api/reddit/connect {subreddit} -> source
- POST /api/reddit/poll-now -> {fetched:n,leads_created:n}（无凭据时 mock 数据）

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
- GET /api/alerts -> [alert]  PUT /api/alert-settings {wecom_webhook_url?,email?,web_push_enabled}（企微 URL 做 SSRF 校验：仅 https 且域名在白名单 qyapi.weixin.qq.com，demo 允许配置 ALERT_WEBHOOK_ALLOWLIST 追加本地 mock 域名）
- GET /api/alert-settings
- POST /api/alerts/test -> {ok,delivered:[..]}
- GET/POST/DELETE /api/suppressions （{platform,external_id,kind:author|community,note}）
- GET /api/audit-logs?limit= -> [log]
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
