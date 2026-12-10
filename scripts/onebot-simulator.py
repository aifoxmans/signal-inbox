#!/usr/bin/env python3
"""OneBot simulator (stdlib only).

Python stdlib has no WebSocket client, so this drives the DEMO_MODE-only
HTTP mock endpoints, which funnel into the exact same gateway handler as
the real reverse-WS path (handle_onebot_event). The real WS path is covered
by the Rust integration test `onebot_reverse_ws_real_socket`.

Usage:
  python3 scripts/onebot-simulator.py [base_url]   # default http://127.0.0.1:8080

Flow: register -> create QQ instance -> mock-login -> enable group 10001 ->
push group purchase message (expect lead) -> push private message (dropped)
-> attempt send_group_msg action (expect 403) -> assert leads/alerts.
"""
import json
import sys
import time
import urllib.request
import urllib.error

BASE = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8080").rstrip("/")


def call(method, path, token=None, body=None):
    req = urllib.request.Request(
        BASE + path, method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json",
                 **({"Authorization": f"Bearer {token}"} if token else {})})
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            return resp.status, json.loads(resp.read() or b"null")
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"null")


def check(name, cond, detail=""):
    print(f"{'PASS' if cond else 'FAIL'}  {name}  {detail if not cond else ''}")
    if not cond:
        sys.exit(1)


def main():
    email = f"sim-{int(time.time())}@example.com"
    s, v = call("POST", "/api/auth/register",
                body={"tenant_name": "模拟租户", "email": email, "password": "secret123"})
    check("register", s == 200, v)
    token = v["token"]

    s, v = call("POST", "/api/qq/instances", token, {})
    check("create qq instance", s == 200 and v["state"] == "awaiting_qr", v)
    inst = v["id"]
    print(f"  qr_payload={v['qr_payload']} driver={v.get('driver')}")

    s, v = call("POST", f"/api/qq/instances/{inst}/mock-login", token, {})
    check("mock-login online", s == 200 and v["state"] == "online", v)

    s, groups = call("GET", f"/api/qq/instances/{inst}/groups", token)
    check("mock groups seeded", s == 200 and len(groups) == 3, groups)
    groups = [{**g, "enabled": g["external_id"] == "10001"} for g in groups]
    s, _ = call("PUT", f"/api/qq/instances/{inst}/groups", token, {"groups": groups})
    check("enable group 10001", s == 200)

    now = int(time.time())
    event = {"post_type": "message", "message_type": "group", "group_id": 10001,
             "user_id": 42, "message_id": now, "raw_message": "求推荐靠谱的海外仓，多少钱？急着发货",
             "sender": {"nickname": "卖家小王", "card": ""}, "time": now}
    s, v = call("POST", f"/api/qq/instances/{inst}/mock-event", token, {"event": event})
    check("group purchase message queued", s == 200 and v["reason"] == "queued", v)

    event = {"post_type": "message", "message_type": "private", "user_id": 42,
             "message_id": now + 1, "raw_message": "求推荐海外仓多少钱",
             "sender": {"nickname": "卖家小王"}, "time": now}
    s, v = call("POST", f"/api/qq/instances/{inst}/mock-event", token, {"event": event})
    check("private message dropped", s == 200 and v["reason"] == "private_dropped", v)

    s, v = call("POST", f"/api/qq/instances/{inst}/action", token,
                {"action": "send_group_msg", "params": {"group_id": 10001, "message": "hi"}})
    check("send action forbidden 403", s == 403 and v["error"]["code"] == "ACTION_FORBIDDEN", v)

    leads = {"total": 0}
    for _ in range(20):
        s, leads = call("GET", "/api/leads", token)
        if leads.get("total", 0) >= 1:
            break
        time.sleep(0.25)
    check("lead created", leads.get("total") == 1, leads)
    lead = leads["items"][0]
    print(f"  lead score={lead['score']} category={lead['category']} text={lead['text']}")
    check("lead score >= 70", lead["score"] >= 70, lead)

    s, alerts = call("GET", "/api/alerts", token)
    check("high-score alert", any(a["kind"] == "high_score" for a in alerts), alerts)
    print("ALL PASS")


if __name__ == "__main__":
    main()
