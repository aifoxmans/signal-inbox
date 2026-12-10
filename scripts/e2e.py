#!/usr/bin/env python3
"""Signal Inbox E2E 自动验证（demo 模式，mock 连接器）。

启动后端二进制 -> 注册租户 -> QQ 模拟器推群消息 -> 线索/提醒/反馈/状态/ROI 全链路断言。
用法: python3 scripts/e2e.py [--bin server/target/debug/signal-inbox-server] [--port 18080]
退出码 0 = 全部通过。报告同时写入 scripts/e2e-report.txt
"""
import argparse, hashlib, hmac, json, os, subprocess, sys, threading, time, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, HTTPServer

RESULTS = []
def check(name, cond, detail=""):
    RESULTS.append((name, bool(cond), detail))
    print(f"[{'PASS' if cond else 'FAIL'}] {name} {detail if not cond else ''}")
    return cond

class Client:
    def __init__(self, base): self.base = base; self.token = None
    def call(self, method, path, body=None, token="USE", headers=None, raw=False):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.base + path, data=data, method=method)
        req.add_header("Content-Type", "application/json")
        tok = self.token if token == "USE" else token
        if tok: req.add_header("Authorization", f"Bearer {tok}")
        for k, v in (headers or {}).items(): req.add_header(k, v)
        try:
            with urllib.request.urlopen(req, timeout=10) as r:
                payload = r.read().decode()
                return r.status, (payload if raw else json.loads(payload or "{}"))
        except urllib.error.HTTPError as e:
            payload = e.read().decode()
            try: return e.code, json.loads(payload or "{}")
            except Exception: return e.code, {"raw": payload}

# 本地 webhook 接收器（验证开放 Webhook 签名 + 企微提醒投递）
RECEIVED = []
class HookHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(n)
        RECEIVED.append({"path": self.path, "headers": dict(self.headers), "body": body})
        self.send_response(200); self.end_headers(); self.wfile.write(b'{"ok":true}')
    def log_message(self, *a): pass

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="server/target/debug/signal-inbox-server")
    ap.add_argument("--port", type=int, default=18080)
    ap.add_argument("--hook-port", type=int, default=18081)
    args = ap.parse_args()
    base = f"http://127.0.0.1:{args.port}"
    env = dict(os.environ, PORT=str(args.port), DEMO_MODE="true", STORE="memory",
               JWT_SECRET="e2e-jwt-secret", ERP_SHARED_SECRET="e2e-erp-secret",
               ALERT_WEBHOOK_ALLOWLIST="127.0.0.1", HEALTH_CHECK_SECS="2")
    proc = subprocess.Popen([args.bin], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    hook = HTTPServer(("127.0.0.1", args.hook_port), HookHandler)
    threading.Thread(target=hook.serve_forever, daemon=True).start()
    c = Client(base)
    try:
        # 等待启动
        ok = False
        for _ in range(60):
            try:
                s, _ = c.call("GET", "/healthz", token=None)
                if s == 200: ok = True; break
            except Exception: pass
            time.sleep(0.5)
        if not check("后端启动 /healthz", ok):
            print(proc.stdout.read() if proc.stdout else ""); return 1

        s, st = c.call("GET", "/api/system/status", token=None)
        check("system/status demo+memory", s == 200 and st.get("demo_mode") in (True, "true") and st.get("store") == "memory", str(st))

        # 注册租户 A
        s, r = c.call("POST", "/api/auth/register",
                      {"tenant_name": "E2E跨境服务商", "email": "a@e2e.test", "password": "password123"}, token=None)
        check("注册租户A", s in (200, 201) and r.get("token"), str(r)[:300])
        c.token = r["token"]

        # 开放 Webhook + 企微提醒指向本地接收器
        s, r = c.call("POST", "/api/webhooks",
                      {"url": f"http://127.0.0.1:{args.hook_port}/lead-hook", "secret": "wh-secret",
                       "events": ["lead.created", "lead.status_changed"]})
        check("创建开放Webhook", s in (200, 201), str(r)[:200])
        s, r = c.call("PUT", "/api/alert-settings",
                      {"wecom_webhook_url": f"http://127.0.0.1:{args.hook_port}/wecom", "web_push_enabled": True})
        check("设置企微提醒(本地mock域名白名单)", s == 200, str(r)[:200])
        s, r = c.call("PUT", "/api/alert-settings", {"wecom_webhook_url": "http://169.254.169.254/latest/meta-data"})
        check("SSRF拒绝云元数据地址", s >= 400, str(r)[:200])

        # Offer Profile
        s, r = c.call("PUT", "/api/offer-profile",
                      {"content": "专注TikTok Shop多店铺ERP，库存同步与批量打单", "hook": "免费功能对比表", "forbidden_words": "保证爆单"})
        check("保存Offer Profile", s == 200, str(r)[:200])

        # QQ 实例 + 模拟扫码登录 + 白名单
        s, inst = c.call("POST", "/api/qq/instances", {"name": "E2E QQ"})
        check("创建QQ实例", s in (200, 201) and inst.get("id"), str(inst)[:300])
        iid = inst["id"]
        s, r = c.call("POST", f"/api/qq/instances/{iid}/mock-login", {})
        check("模拟扫码登录->online", s == 200 and r.get("state") == "online", str(r)[:200])
        s, groups = c.call("GET", f"/api/qq/instances/{iid}/groups")
        glist = groups if isinstance(groups, list) else groups.get("groups", [])
        check("拉取群列表", s == 200 and len(glist) >= 1, str(groups)[:300])
        gid = glist[0]["external_id"]
        for g in glist: g["enabled"] = (g["external_id"] == gid)
        s, r = c.call("PUT", f"/api/qq/instances/{iid}/groups", {"groups": glist})
        check("启用群白名单", s == 200, str(r)[:200])

        # 发送类动作硬拒绝
        s, r = c.call("POST", f"/api/qq/instances/{iid}/action",
                      {"action": "send_group_msg", "params": {"group_id": gid, "message": "hi"}})
        check("网关拦截发送动作403", s == 403, f"{s} {r}")
        s, r = c.call("POST", f"/api/qq/instances/{iid}/action", {"action": "get_group_list", "params": {}})
        check("放行get_group_list", s == 200, f"{s} {r}")

        def qq_event(mid, text, mtype="group", uid=88001):
            return {"post_type": "message", "message_type": mtype, "group_id": int(gid) if str(gid).isdigit() else gid,
                    "user_id": uid, "message_id": mid, "raw_message": text,
                    "sender": {"nickname": "卖家小王", "card": "小王-TK美区"}, "time": int(time.time())}

        # 未命中消息不落库
        s, before = c.call("GET", "/api/leads?limit=100")
        n0 = before.get("total", 0)
        c.call("POST", f"/api/qq/instances/{iid}/mock-event", {"event": qq_event(1, "今天天气不错，大家中午吃什么")})
        # 私聊丢弃（即使含求购词）
        c.call("POST", f"/api/qq/instances/{iid}/mock-event",
               {"event": qq_event(2, "求推荐ERP多少钱", mtype="private")})
        time.sleep(1.0)
        s, after = c.call("GET", "/api/leads?limit=100")
        check("未命中不落库+私聊丢弃", after.get("total", 0) == n0, f"{n0}->{after.get('total')}")

        # 命中求购消息
        c.call("POST", f"/api/qq/instances/{iid}/mock-event",
               {"event": qq_event(3, "求推荐支持TikTok Shop多店铺的ERP，能批量打单的，多少钱一个月？急用")})
        lead = None
        for _ in range(20):
            s, r = c.call("GET", "/api/leads?limit=10")
            items = r.get("items", [])
            if items: lead = items[0]; break
            time.sleep(0.5)
        check("QQ群求购消息生成线索", lead is not None, "")
        if lead:
            check("线索评分>=50且含定位卡", lead.get("score", 0) >= 50 and bool(lead.get("locate_card")), str(lead)[:400])
            lid = lead["id"]
            # 重放去重
            c.call("POST", f"/api/qq/instances/{iid}/mock-event",
                   {"event": qq_event(3, "求推荐支持TikTok Shop多店铺的ERP，能批量打单的，多少钱一个月？急用")})
            time.sleep(1.0)
            s, r = c.call("GET", "/api/leads?limit=100")
            check("重放消息去重", r.get("total", 0) == n0 + 1, f"total={r.get('total')}")
            # 提醒与 webhook
            time.sleep(1.0)
            s, alerts = c.call("GET", "/api/alerts")
            alist = alerts if isinstance(alerts, list) else alerts.get("items", [])
            check("高分线索产生提醒记录", len(alist) >= 1, str(alerts)[:200])
            hooks = [h for h in RECEIVED if h["path"] == "/lead-hook"]
            check("开放Webhook投递lead.created", len(hooks) >= 1, f"received={len(RECEIVED)}")
            if hooks:
                h = hooks[0]
                sig = next((v for k, v in h["headers"].items() if k.lower() == "x-signal-signature"), "")
                expect = "sha256=" + hmac.new(b"wh-secret", h["body"], hashlib.sha256).hexdigest()
                check("Webhook HMAC签名正确", hmac.compare_digest(sig, expect), sig)
            wecom = [h for h in RECEIVED if h["path"] == "/wecom"]
            check("企微提醒投递(mock接收器)", len(wecom) >= 1, f"received={len(RECEIVED)}")
            # 草稿
            s, d = c.call("POST", f"/api/leads/{lid}/draft", {})
            check("生成双版草稿", s == 200 and d.get("group_reply") and d.get("private_reply"), str(d)[:200])
            # 反馈 + 状态机
            s, r = c.call("POST", f"/api/leads/{lid}/feedback", {"feedback": "is_customer"})
            check("标记是客户", s == 200, str(r)[:200])
            for stt in ["viewed", "replied", "connected", "negotiating", "won"]:
                body = {"status": stt}
                if stt == "won": body["deal_amount_cny"] = 5990
                s, r = c.call("POST", f"/api/leads/{lid}/status", body)
                if not check(f"状态流转->{stt}", s == 200 and r.get("status") == stt, f"{s} {r}"): break
            s, r = c.call("POST", f"/api/leads/{lid}/status", {"status": "new"})
            check("终态非法流转409", s == 409, f"{s} {r}")
            s, det = c.call("GET", f"/api/leads/{lid}")
            check("lead_events时间线完整", len(det.get("events", [])) >= 5, str(det)[:300])

        # 手动提交
        s, r = c.call("POST", "/api/manual/submit",
                      {"text": "有没有靠谱的海外仓推荐？美西仓，价格多少", "source_label": "Facebook群", "author_label": "卖家A"})
        check("手动提交打分", s == 200 and "score" in r, str(r)[:200])

        # TG mock 登录
        s, sess = c.call("POST", "/api/telegram/sessions", {"phone": "+8613800000000", "risk_ack": True})
        check("创建TG会话", s in (200, 201) and sess.get("id"), str(sess)[:200])
        if sess.get("id"):
            s, r = c.call("POST", f"/api/telegram/sessions/{sess['id']}/verify", {"code": "12345"})
            check("TG验证码登录(mock)", s == 200 and r.get("state") == "online", str(r)[:200])
            s, chats = c.call("GET", f"/api/telegram/sessions/{sess['id']}/chats")
            check("TG群白名单列表", s == 200, str(chats)[:200])

        # 跨租户隔离
        s, rb = c.call("POST", "/api/auth/register",
                       {"tenant_name": "租户B", "email": "b@e2e.test", "password": "password123"}, token=None)
        cb = Client(base); cb.token = rb.get("token")
        s, r = cb.call("GET", "/api/leads?limit=100")
        check("跨租户隔离(B看不到A线索)", s == 200 and r.get("total", 0) == 0, str(r)[:200])

        # ERP 集成：签名映射 + 一次性票据
        def erp_call(path, body):
            raw = json.dumps(body).encode()
            sig = "sha256=" + hmac.new(b"e2e-erp-secret", raw, hashlib.sha256).hexdigest()
            req = urllib.request.Request(base + path, data=raw, method="POST")
            req.add_header("Content-Type", "application/json"); req.add_header("X-ERP-Signature", sig)
            try:
                with urllib.request.urlopen(req, timeout=10) as resp:
                    return resp.status, json.loads(resp.read().decode() or "{}")
            except urllib.error.HTTPError as e:
                return e.code, json.loads(e.read().decode() or "{}")
        s, r = erp_call("/api/integration/erp/tenants",
                        {"erp_tenant_id": "erp-1001", "name": "ERP租户", "admin_email": "erp@e2e.test", "plan": "erp_addon"})
        check("ERP租户映射(签名)", s in (200, 201), f"{s} {r}")
        s, r = erp_call("/api/integration/erp/ticket", {"erp_tenant_id": "erp-1001", "email": "erp@e2e.test"})
        ticket = r.get("ticket")
        check("ERP一次性票据签发", s in (200, 201) and ticket, f"{s} {r}")
        if ticket:
            s, r = c.call("POST", "/api/integration/erp/ticket/exchange", {"ticket": ticket}, token=None)
            check("票据兑换登录", s == 200 and r.get("token"), f"{s} {r}")
            s, r = c.call("POST", "/api/integration/erp/ticket/exchange", {"ticket": ticket}, token=None)
            check("票据二次使用拒绝", s in (401, 403, 409), f"{s} {r}")

        # ROI + 健康 + 计费
        s, roi = c.call("GET", "/api/stats/roi?days=30")
        check("ROI漏斗统计", s == 200 and roi.get("funnel", {}).get("won", 0) >= 1, str(roi)[:300])
        s, health = c.call("GET", "/api/health/connections")
        check("连接健康列表", s == 200 and len(health if isinstance(health, list) else health.get("items", [])) >= 1, str(health)[:200])
        s, order = c.call("POST", "/api/billing/checkout", {"plan": "pro"})
        check("计费checkout stub", s in (200, 201) and order.get("order_id"), str(order)[:200])
        if order.get("order_id"):
            s, r = c.call("POST", f"/api/billing/orders/{order['order_id']}/confirm-stub", {})
            check("模拟支付升级套餐", s == 200, f"{s} {r}")
            s, ent = c.call("GET", "/api/entitlements")
            check("权益升级生效(pro=3QQ)", ent.get("max_qq_accounts") == 3, str(ent)[:200])

        # 导出
        s, exp = c.call("GET", "/api/export")
        check("租户数据导出", s == 200 and "leads" in exp, str(exp)[:200])
    finally:
        proc.terminate()
        try: proc.wait(timeout=5)
        except Exception: proc.kill()
        hook.shutdown()
    passed = sum(1 for _, ok, _ in RESULTS if ok)
    report = f"E2E: {passed}/{len(RESULTS)} passed\n" + "\n".join(
        f"[{'PASS' if ok else 'FAIL'}] {n} {d}" for n, ok, d in RESULTS)
    print("\n" + report)
    with open(os.path.join(os.path.dirname(__file__), "e2e-report.txt"), "w") as f: f.write(report + "\n")
    return 0 if passed == len(RESULTS) else 1

if __name__ == "__main__":
    sys.exit(main())
