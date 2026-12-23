#!/usr/bin/env python3
# seed_demo.py — 演示场景 seed（5 场景合一）
#
# 用法：
#   ./deploy/install.sh --with-demo   # 部署时灌入全部 5 个场景
#   ./deploy/seed.sh                  # 已部署环境单独灌入（幂等，可重复执行）
#   python3 seed_demo.py --scene ra   # 只灌单个场景
#
# 5 个场景的项目 key / 账号前缀 / 部门 code 全部隔离，脚本幂等，可重复执行。
# 配置（环境变量优先，缺省读 deploy/.env）：
#   PROJECTY_API_BASE  默认 http://localhost:28080
#   ADMIN_ACCOUNT      默认读 .env，再缺省 admin
#   ADMIN_PASSWORD     默认读 .env（必填）
#   PROJECTY_DEMO_PASSWORD  演示账号统一密码，缺省读 .env
#
# 依赖：Python 3.8+，仅标准库。

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.request

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))

def env_value(key):
    """从上级目录 .env 读某个键（不 source，避免值里的空格/引号被 shell 解释）。"""
    for path in (os.path.join(SCRIPT_DIR, "..", ".env"), os.path.join(SCRIPT_DIR, ".env")):
        if not os.path.isfile(path):
            continue
        value = ""
        with open(path, encoding="utf-8") as f:
            for line in f:
                line = line.rstrip("\n")
                if line.startswith(key + "="):
                    value = line[len(key) + 1:]
        if value.strip():
            return value.strip()
    return ""

API_BASE = os.environ.get("PROJECTY_API_BASE", "http://localhost:28080").rstrip("/")
ADMIN_ACCOUNT = os.environ.get("ADMIN_ACCOUNT") or env_value("ADMIN_ACCOUNT") or "admin"
ADMIN_PASSWORD = os.environ.get("ADMIN_PASSWORD") or env_value("ADMIN_PASSWORD")
API = API_BASE + "/api/v1"

# 演示账号统一密码：由 install.sh --with-demo 随机生成并写入 .env
DEMO_PASSWORD = os.environ.get("PROJECTY_DEMO_PASSWORD") or env_value("PROJECTY_DEMO_PASSWORD") or ""

# 各场景数据。activate() 把这些键写进模块全局，供公共函数读取。
SCENES = {
    "pj": {
        "PROJECT_KEY": "PJ",
        "PROJECT_NAME": "朴捷自研 dogfood · 版本发布",
        "LANE_NAMES": ["待处理", "进行中", "评审中", "已完成"],
        "DEPARTMENTS": [  # (name, code, parent_code)
    ("产品部", "PJ", None),
    ("产品组", "PJ-PM", "PJ"),
    ("后端组", "PJ-BE", "PJ"),
    ("前端组", "PJ-FE", "PJ"),
    ("测试组", "PJ-QA", "PJ"),
    ("智能体组", "PJ-AI", "PJ"),
],
        "USERS": [  # (account, display_name, dept_code, project_role)
    ("pj_pm", "祝遥", "PJ-PM", "manager"),
    ("pj_be", "程一舟", "PJ-BE", "member"),
    ("pj_fe", "林见微", "PJ-FE", "member"),
    ("pj_qa", "左婷", "PJ-QA", "member"),
    ("pj_ai", "欧阳澈", "PJ-AI", "member"),
],
        "MILESTONES": [  # (name, due_date)
    ("v1.4.0 发布", "2026-11-14"),
    ("v1.5.0 功能冻结", "2026-12-12"),
    ("v1.5.0 发布", "2026-12-26"),
],
        "PERIODS": [  # (name, start, end, auto_start)
    ("Sprint 24", "2026-10-12", "2026-10-30", True),
    ("Sprint 25", "2026-11-02", "2026-11-20", False),
    ("Sprint 26", "2026-11-23", "2026-12-11", False),
],
        "AGENT_KEY_NAME": "seed-demo-agent-key",
    },
    "gov": {
        "PROJECT_KEY": "GOV",
        "PROJECT_NAME": "星洲市智慧园区信息化平台建设验收",
        "STATUS_PLAN": [
    ("待启动", "todo"),
    ("建设实施", "active"),
    ("联调测试", "active"),
    ("整改复测", "active"),
    ("验收评审", "review"),
    ("已完成", "done"),
],
        "DEPARTMENTS": [  # (name, code, parent_code)
    ("智慧园区项目办", "GOV", None),
    ("建设方·管委会信息中心", "GOV-OWN", "GOV"),
    ("承建方·星洲集成", "GOV-VEN", "GOV"),
    ("监理方·正衡监理", "GOV-SUP", "GOV"),
],
        "USERS": [  # (account, display_name, dept_code, project_role)
    ("gov_pm", "包正言", "GOV-OWN", "manager"),
    ("gov_dev", "雷震宇", "GOV-VEN", "member"),
    ("gov_test", "秦霜", "GOV-VEN", "member"),
    ("gov_doc", "温雅", "GOV-OWN", "member"),
    ("gov_sup", "慎独", "GOV-SUP", "viewer"),
],
        "MILESTONES": [  # (name, due_date)
    ("初验通过", "2026-11-20"),
    ("终验申请", "2026-12-18"),
    ("档案移交", "2026-12-31"),
],
        "PERIODS": [  # (name, start, end, auto_start)
    ("初验准备期", "2026-10-12", "2026-10-30", True),
    ("整改复测期", "2026-11-02", "2026-11-20", False),
    ("终验移交期", "2026-11-23", "2026-12-31", False),
],
    },
    "fin": {
        "PROJECT_KEY": "CHG",
        "PROJECT_NAME": "恒信银行核心账务系统变更管理",
        "STATUS_PLAN": [
    ("变更申请", "todo"),
    ("影响评估", "active"),
    ("实施准备", "active"),
    ("窗口实施", "active"),
    ("CAB 评审", "review"),
    ("已关闭", "done"),
],
        "DEPARTMENTS": [  # (name, code, parent_code)
    ("金融科技部", "FIN", None),
    ("应用运维部", "FIN-OPS", "FIN"),
    ("开发一部", "FIN-DEV", "FIN"),
    ("信息安全部", "FIN-SEC", "FIN"),
    ("基础设施部", "FIN-INFRA", "FIN"),
    ("业务运营部", "FIN-BIZ", "FIN"),
],
        "USERS": [  # (account, display_name, dept_code, project_role)
    ("chg_pm", "罗守恒", "FIN", "manager"),
    ("chg_ops", "戚云帆", "FIN-OPS", "member"),
    ("chg_dev", "袁朗", "FIN-DEV", "member"),
    ("chg_sec", "柯岚", "FIN-SEC", "member"),
    ("chg_infra", "穆远山", "FIN-INFRA", "member"),
    ("chg_biz", "宁雨桐", "FIN-BIZ", "member"),
],
        "MILESTONES": [  # (name, due_date)
    ("V9.2 月度版本上线", "2026-11-08"),
    ("反洗钱名单接口改造投产", "2026-11-22"),
    ("年终结算保障就绪", "2026-12-20"),
],
        "PERIODS": [  # (name, start, end, auto_start)
    ("10 月变更窗口", "2026-10-19", "2026-11-08", True),
    ("11 月变更窗口", "2026-11-09", "2026-12-06", False),
    ("年终冻结期", "2026-12-07", "2026-12-31", False),
],
    },
    "ra": {
        "PROJECT_KEY": "RA",
        "PROJECT_NAME": "安晴 NEB-200 医用压缩雾化器注册申报",
        "STATUS_PLAN": [
    ("立项待办", "todo"),
    ("研究与检测", "active"),
    ("临床评价", "active"),
    ("申报审评", "active"),
    ("阶段评审", "review"),
    ("已完成", "done"),
],
        "DEPARTMENTS": [  # (name, code, parent_code)
    ("医疗器械事业部", "MED", None),
    ("注册法规部", "MED-RA", "MED"),
    ("研发部", "MED-RD", "MED"),
    ("质量部", "MED-QA", "MED"),
    ("临床事务部", "MED-CLIN", "MED"),
    ("生产与供应链部", "MED-MFG", "MED"),
],
        "USERS": [  # (account, display_name, dept_code, project_role)
    ("ra_pm", "顾延之", "MED", "manager"),
    ("ra_reg", "宋昭", "MED-RA", "member"),
    ("ra_rd", "陆则明", "MED-RD", "member"),
    ("ra_qa", "白苇", "MED-QA", "member"),
    ("ra_clin", "沈知微", "MED-CLIN", "member"),
    ("ra_mfg", "石峰", "MED-MFG", "member"),
],
        "MILESTONES": [  # (name, due_date)
    ("产品技术要求定稿", "2026-11-06"),
    ("注册检验报告出具", "2026-11-27"),
    ("临床评价报告完成", "2026-12-11"),
    ("申报受理", "2026-12-31"),
],
        "PERIODS": [  # (name, start, end, auto_start)
    ("检测送样冲刺", "2026-10-12", "2026-11-06", True),
    ("申报资料编制", "2026-11-09", "2026-12-11", False),
    ("受理前收口", "2026-12-14", "2026-12-31", False),
],
    },
    "npi": {
        "PROJECT_KEY": "NPI",
        "PROJECT_NAME": "灵控 T1 智能温控面板新品导入",
        "STATUS_PLAN": [
    ("需求池", "todo"),
    ("EVT 工程验证", "active"),
    ("DVT 设计验证", "active"),
    ("PVT 生产验证", "active"),
    ("阶段评审", "review"),
    ("已完成", "done"),
],
        "DEPARTMENTS": [  # (name, code, parent_code)
    ("硬件产品线", "HW", None),
    ("结构工程部", "HW-STRUCT", "HW"),
    ("电子工程部", "HW-EE", "HW"),
    ("固件工程部", "HW-FW", "HW"),
    ("测试与质量部", "HW-QA", "HW"),
    ("制造工程部", "HW-MFG", "HW"),
],
        "USERS": [  # (account, display_name, dept_code, project_role)
    ("npi_pm", "周启航", "HW", "manager"),
    ("npi_struct", "沈毅", "HW-STRUCT", "member"),
    ("npi_ee", "林致远", "HW-EE", "member"),
    ("npi_fw", "韩笑", "HW-FW", "member"),
    ("npi_qa", "陈默", "HW-QA", "member"),
    ("npi_mfg", "赵拓", "HW-MFG", "member"),
],
        "MILESTONES": [  # (name, due_date)
    ("EVT 出样", "2026-10-30"),
    ("DVT 设计冻结", "2026-11-20"),
    ("PVT 放行", "2026-12-15"),
    ("量产 SOP", "2026-12-31"),
],
        "PERIODS": [  # (name, start, end, auto_start)
    ("EVT 验证冲刺", "2026-10-09", "2026-10-30", True),
    ("DVT 验证冲刺", "2026-11-02", "2026-11-20", False),
    ("PVT 试产冲刺", "2026-11-23", "2026-12-15", False),
],
    },
}

SCENE_KEYS = list(SCENES)

def activate(key):
    """把场景常量注入模块全局，并重编译该场景的任务号正则。"""
    global TASK_KEY_RE
    scene = SCENES[key]
    for name, value in scene.items():
        globals()[name] = value
    TASK_KEY_RE = re.compile(rf"{PROJECT_KEY}-\d+")

# ---- 公共框架（5 场景共用，逐字取自原脚本） ----

class ApiError(Exception):
    def __init__(self, status, message):
        super().__init__(f"HTTP {status}: {message}")
        self.status = status
        self.message = message

def api(method, path, token=None, body=None):
    data = json.dumps(body, ensure_ascii=False).encode("utf-8") if body is not None else None
    req = urllib.request.Request(API + path, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    if token:
        if token.startswith("proj_"):  # API Key 走 X-API-Key 头,JWT 走 Bearer
            req.add_header("X-API-Key", token)
        else:
            req.add_header("Authorization", "Bearer " + token)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            payload = json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        message = raw
        try:
            parsed = json.loads(raw)
            message = parsed.get("message") or parsed.get("msg") or raw
        except ValueError:
            pass
        raise ApiError(e.code, message)
    except urllib.error.URLError:
        print(f"✗ 无法连接 {API_BASE},请先启动后端(或检查 PROJECTY_API_BASE)。")
        sys.exit(1)
    if isinstance(payload, dict) and payload.get("code", 0) not in (0, None):
        raise ApiError(200, str(payload.get("message") or payload))
    if isinstance(payload, dict) and "data" in payload:
        return payload["data"]
    return payload

def as_list(data):
    """统一列表响应形状: 直接数组 / {items:[...]} / {users:[...]} 等分页包装。"""
    if isinstance(data, list):
        return data
    if isinstance(data, dict):
        for key in ("items", "users", "list", "tree", "nodes", "records", "data"):
            if isinstance(data.get(key), list):
                return data[key]
    return []

def ensure_departments(admin_token):
    def fetch_by_code():
        data = api("GET", "/departments/org-tree", admin_token)
        # org-tree 返回 {departments: [...], members: [...]} 扁平结构
        nodes = data.get("departments") if isinstance(data, dict) else None
        if nodes is None:
            nodes = as_list(data)
        return {n["code"]: n for n in nodes if n.get("code")}

    by_code = fetch_by_code()
    ids = {}
    for name, code, parent_code in DEPARTMENTS:
        if code in by_code:
            ids[code] = by_code[code]["id"]
            continue
        body = {"name": name, "code": code}
        if parent_code:
            body["parent_id"] = ids[parent_code]
        try:
            d = api("POST", "/departments", admin_token, body)
            ids[code] = d["id"]
            ok(f"部门 {name}({code})")
        except ApiError as e:
            if "已存在" in e.message:  # 并发兜底,重查
                by_code = fetch_by_code()
                ids[code] = by_code[code]["id"]
            else:
                raise
    return ids

def ensure_dependency(token, task_key, depends_on_key):
    try:
        api("POST", f"/tasks/{task_key}/dependencies", token,
            {"depends_on_task_key": depends_on_key})
        return True
    except ApiError as e:
        if e.status in (400, 409, 422) or "已" in e.message:
            return False
        raise

def ensure_handover(token, task_key):
    hs = as_list(api("GET", f"/tasks/{task_key}/handovers", token))
    if hs:
        hs.sort(key=lambda h: h.get("round_no", 0))
        return hs[-1]
    return api("POST", f"/tasks/{task_key}/handovers", token)

def ensure_members(pm_token, user_ids):
    members = as_list(api("GET", f"/projects/{PROJECT_KEY}/members", pm_token))
    have = set()
    for m in members:
        uid = m.get("user_id") or (m.get("user") or {}).get("id") or m.get("id")
        if uid:
            have.add(uid)
    for account, _name, _dept, role in USERS:
        uid = user_ids[account]
        if uid in have:
            continue
        api("POST", f"/projects/{PROJECT_KEY}/members", pm_token,
            {"user_id": uid, "role": role})
        ok(f"项目成员 {account}({role})")

def ensure_milestones(pm_token, owner_id):
    existing = {m["name"]: m for m in as_list(api("GET", f"/projects/{PROJECT_KEY}/milestones", pm_token))}
    ids = {}
    for name, due in MILESTONES:
        if name in existing:
            ids[name] = existing[name]["id"]
            continue
        m = api("POST", f"/projects/{PROJECT_KEY}/milestones", pm_token,
                {"name": name, "due_date": due, "owner_user_id": owner_id})
        ids[name] = m["id"]
        ok(f"里程碑 {name}({due})")
    return ids

def ensure_periods(pm_token):
    existing = {p["name"]: p for p in as_list(api("GET", f"/projects/{PROJECT_KEY}/periods", pm_token))}
    ids = {}
    for name, start, end, auto_start in PERIODS:
        p = existing.get(name)
        if not p:
            p = api("POST", f"/projects/{PROJECT_KEY}/periods", pm_token,
                    {"name": name, "start_date": start, "end_date": end})
            ok(f"周期 {name}({start} ~ {end})")
        ids[name] = p["id"]
        if auto_start and p.get("status") not in ("active", "closed", "已开启", "已关闭"):
            try:
                api("POST", f"/periods/{p['id']}/start", pm_token)
                ok(f"周期 {name} 已启动")
            except ApiError as e:
                warn(f"周期 {name} 启动失败(可忽略): {e.message}")
    return ids

def ensure_users(admin_token, dept_ids):
    # page_size 拉满：默认 30 条，5 个场景的演示账号加起来会超，漏读会被当成「不存在」再 POST 撞 409。
    existing = {u.get("account"): u for u in as_list(api("GET", "/users?page_size=100", admin_token))}
    ids = {}
    for account, display_name, dept_code, _role in USERS:
        if account in existing:
            ids[account] = existing[account]["id"]
            # 已存在的账号也把密码对齐到当前 .env 的演示密码。
            # 旧逻辑直接跳过，于是「.env 里的演示密码换过」或「账号正被登录退避锁着」时
            # 重跑 seed 修不好，只会在 login_usable 那里抛 401/429 中断。
            # PATCH 带 password 会一并清掉该账号的失败退避（后端 login_guard.clear）。
            api("PATCH", f"/users/{ids[account]}", admin_token, {"password": DEMO_PASSWORD})
            ok(f"账号 {account}({display_name}) 密码已同步")
            continue
        d = api("POST", "/users", admin_token, {
            "account": account,
            "password": DEMO_PASSWORD,
            "display_name": display_name,
            "department_ids": [dept_ids[dept_code]],
        })
        ids[account] = d["id"]
        ok(f"账号 {account}({display_name})")
    return ids

def ensure_wiki(pm_token, project_id, title, source):
    wikis = as_list(api("GET", f"/wikis?scope=project&scope_id={project_id}", pm_token))
    for w in wikis:
        if w.get("title") == title:
            detail = api("GET", f"/wikis/{w['id']}", pm_token)
            if (detail.get("markdown") or "").strip() != source.strip():
                api("PATCH", f"/wikis/{w['id']}/content", pm_token, {"source": source})
                return "updated"
            return "exists"
    api("POST", "/wikis", pm_token, {
        "scope": "project",
        "scope_id": project_id,
        "kind": "markdown",
        "title": title,
        "source": source,
    })
    return "created"

def env_value(key):
    """从脚本同目录 .env 读某个键(不 source,避免值里的空格/引号被 shell 解释)。"""
    path = os.path.join(SCRIPT_DIR, ".env")
    if not os.path.isfile(path):
        return ""
    value = ""
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith(key + "="):
                value = line[len(key) + 1:]
    return value.strip()

def fill_handover_section(token, handover, section, text):
    """把交接单文档里指定小节填上正文(小节非空才算填,进/出评审的判据)。"""
    wiki_id = handover["wiki_id"]
    detail = api("GET", f"/wikis/{wiki_id}", token)
    md = detail.get("markdown") or ""
    pat = re.compile(r"(^##\s*" + re.escape(section) + r"\s*$)(.*?)(?=^##\s|\Z)",
                     re.S | re.M)
    m = pat.search(md)
    if m and m.group(2).strip():
        return  # 已填
    if m:
        new = md[:m.start(2)] + "\n\n" + text.strip() + "\n\n" + md[m.end(2):]
    else:
        new = md.rstrip() + f"\n\n## {section}\n\n{text.strip()}\n"
    api("PATCH", f"/wikis/{wiki_id}/content", token, {"source": new})

def handover_flag(token, task_key, field):
    hs = as_list(api("GET", f"/tasks/{task_key}/handovers", token))
    if not hs:
        return False
    hs.sort(key=lambda h: h.get("round_no", 0))
    return bool(hs[-1].get(field))

def login(account, password):
    try:
        d = api("POST", "/auth/login", body={"account": account, "password": password})
    except ApiError as e:
        if e.status == 429:
            # 登录失败退避是后端**内存态**：连错 5 次锁 15 分钟，重启后端即清零。
            # 部署时最常见的触发顺序是「先在登录页试登（账号还没建）→ 再跑 seed」。
            print(f"✗ 账号 {account} 处于登录失败退避：{e.message}")
            print("  退避按账号记在后端内存里，重启后端即可清零：docker compose restart backend")
            print("  （升级到含 login_guard.clear 的版本后，建号/改密会自动清退避，不必重启）")
            sys.exit(1)
        raise
    return d["access_token"]

def login_usable(account, password):
    """登录并摘掉 must_change_password 标记(新账号首登强制改密,否则其余 API 一律 403)。
    改密用「原密码 → 原密码」,凭证不变,只会清标记。"""
    token = login(account, password)
    try:
        api("GET", "/projects", token)
        return token
    except ApiError as e:
        if e.status == 403 and "初始密码" in e.message:
            api("PATCH", "/me/password", token,
                {"current_password": password, "new_password": password})
            return login(account, password)
        raise

def move(token, task_key, target_id, lane, actual_hours=None, note=None):
    """幂等流转: 当前已在 target 或在 lane 上越过 target 则跳过。"""
    t = api("GET", f"/tasks/{task_key}", token)
    cur = t["status_id"]
    if cur == target_id or cur not in lane:
        return False
    if lane.index(cur) >= lane.index(target_id):
        return False
    body = {"status_id": target_id, "expected_updated_at": t["updated_at"]}
    if actual_hours is not None:
        body["actual_hours"] = str(actual_hours)  # Decimal 走 serde-with-str,必须是字符串
    if note:
        body["work_log_note"] = note
    api("POST", f"/tasks/{task_key}/transition", token, body)
    return True

def ok(msg):
    print(f"    ✓ {msg}")

def step(msg):
    print(f"\n==> {msg}")

def warn(msg):
    print(f"    ⚠ {msg}")

# ---- 场景 pj（原样取自 seed_pj_demo.py） ----
def run_pj():
    activate("pj")

    def agent_api_key(ai_token):
        """按名称复用 pj_ai 名下的演示 Key: 存在且可回显则 reveal 取明文;否则(吊销旧 Key 后)新签。"""
        keys = as_list(api("GET", "/me/api-keys", ai_token))
        found = next((k for k in keys if k.get("name") == AGENT_KEY_NAME and not k.get("revoked_at")), None)
        if found and found.get("can_reveal"):
            plain = api("GET", f"/me/api-keys/{found['id']}/reveal", ai_token)["key"]
            return found, plain, False
        if found:  # JWT_SECRET 轮换等导致旧 Key 解不开: 吊销重签
            api("POST", f"/me/api-keys/{found['id']}/revoke", ai_token)
        d = api("POST", "/me/api-keys", ai_token,
                {"name": AGENT_KEY_NAME, "require_approval_for_high_risk": False})
        return d, d["key"], True

    def ensure_label(token, task_key, name):
        """按名挂标签(同名已挂/标签已存在等情况一律静默跳过,幂等)。"""
        try:
            api("POST", f"/tasks/{task_key}/labels", token, {"name": name})
            return True
        except ApiError as e:
            if e.status in (400, 409, 422) or "已" in e.message:
                return False
            raise

    def fetch_status_map(pm_token):
        """读项目自带的默认四列(待处理/进行中/评审中/已完成),返回 状态名 → id。"""
        statuses = as_list(api("GET", f"/projects/{PROJECT_KEY}/statuses", pm_token))
        by_name = {s["name"]: s["id"] for s in statuses}
        missing = [n for n in LANE_NAMES if n not in by_name]
        if missing:
            raise RuntimeError(f"项目缺少默认状态列 {missing},请确认项目是新建未定制过的。")
        return by_name

    def run_review_cycle(tokens, pm, sid, task, assignee, delivery, review, actual_hours, note):
        """完整阶段评审流: 进行中 →(交接单·交付内容)→ 评审中 →(评审结果)→ 已完成。
        链上每个 done 阶段都走过这套流程 —— 交接单就是「阶段评审记录」。
        design 类型豁免交接单门槛(矩阵按类型生效),但种子照填,评审语义完整。幂等: 已在已完成则跳过。"""
        lane = [sid[n] for n in LANE_NAMES]
        cur = api("GET", f"/tasks/{task['task_key']}", pm)
        if cur["status_id"] == sid["已完成"]:
            return False
        at = tokens[assignee]
        move(at, task["task_key"], sid["进行中"], lane)
        h = ensure_handover(at, task["task_key"])
        fill_handover_section(at, h, "交付内容", delivery)
        if task.get("task_type") == "feature" and not handover_flag(at, task["task_key"], "delivery_filled"):
            warn(f"{task['task_key']} 交付内容未被识别为已填,请检查交接单模板小节名")
        move(at, task["task_key"], sid["评审中"], lane)
        fill_handover_section(pm, ensure_handover(pm, task["task_key"]), "评审结果", review)
        move(pm, task["task_key"], sid["已完成"], lane, actual_hours=actual_hours, note=note)
        return True

    def ensure_project(pm_token, dept_ids):
        try:
            return api("GET", f"/projects/{PROJECT_KEY}", pm_token)
        except ApiError as e:
            if e.status != 404:
                raise
        proj = api("POST", "/projects", pm_token, {
            "project_key": PROJECT_KEY,
            "name": PROJECT_NAME,
            "description": "朴捷自己用朴捷管理朴捷的研发迭代:迭代=周期、版本=里程碑、发布走真实评审流;"
                           "智能体组通过 API Key 让 Agent 以本人身份直连系统(建任务/登工时/发评论),"
                           "审计 request_source=openapi 可辨来源。",
            "primary_department_id": dept_ids["PJ"],
        })
        ok(f"项目 {PROJECT_KEY}({PROJECT_NAME})")
        return proj

    def ensure_task(token, slug, payload):
        """按 client_request_id 幂等建任务;撞 409 说明已建过,取回已有任务。"""
        payload = dict(payload)
        payload["client_request_id"] = f"pj-seed-{slug}"
        try:
            return api("POST", f"/projects/{PROJECT_KEY}/tasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_subtask(token, parent_key, slug, payload):
        payload = dict(payload)
        payload["client_request_id"] = f"pj-seed-{slug}"
        try:
            return api("POST", f"/tasks/{parent_key}/subtasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def apply_matrix(pm_token, project_id):
        """阶段门三件套: 评审必交接单 + 子任务未完禁转阶段 + member/assignee 不能完工
        (manager 与任务评审人自动全放行,兜底 block)。
        交接单门槛挂任务类型: 仅 feature 必交接单,design/docs/chore 等豁免 ——
        门槛按类型颗粒度生效,豁免的是「门槛」不是功能(任何类型都可以主动建交接单)。"""
        api("PUT", f"/projects/{project_id}/transition-rules/matrix", pm_token, {
            "role_to_categories": {
                "member": ["todo", "active", "review"],
                "viewer": [],
            },
            "relation_to_categories": {
                "assignee": ["todo", "active", "review"],
                "reporter": ["todo"],
            },
            "require_handover_on_review": True,
            "handover_task_types": ["feature"],
            "allow_incomplete_subtasks": False,
        })
        ok("流转矩阵: 评审必交接单(仅 feature 类型) / 子任务门槛 / 仅 manager·reviewer 可完工")

    def _scene_main():
        print(f"==> PJ dogfood demo seed 开始  API={API_BASE}  admin={ADMIN_ACCOUNT}")
        if not ADMIN_PASSWORD:
            print("✗ 未找到管理员密码: 请设 ADMIN_PASSWORD 环境变量,或在脚本同目录 .env 里配置。")
            sys.exit(1)

        admin_token = login_usable(ADMIN_ACCOUNT, ADMIN_PASSWORD)
        ok(f"管理员 {ADMIN_ACCOUNT} 登录")

        step("1/9 组织架构(产品部 + 5 个组)")
        dept_ids = ensure_departments(admin_token)

        step("2/9 演示账号(5 个,统一密码 " + DEMO_PASSWORD + ")")
        user_ids = ensure_users(admin_token, dept_ids)

        tokens = {account: login_usable(account, DEMO_PASSWORD) for account, _n, _d, _r in USERS}
        pm = tokens["pj_pm"]

        step("3/9 项目 + 成员 + 生命周期四列 + 阶段门矩阵(交接单挂 feature 类型)")
        proj = ensure_project(pm, dept_ids)
        pid = proj["id"]
        ensure_members(pm, user_ids)
        sid = fetch_status_map(pm)  # 状态名 → id(默认四列: 待处理/进行中/评审中/已完成)
        apply_matrix(pm, pid)
        milestones = ensure_milestones(pm, user_ids["pj_pm"])
        periods = ensure_periods(pm)

        LANE_MAIN = [sid[n] for n in LANE_NAMES]
        LANE_SUB = [sid["待处理"], sid["进行中"], sid["已完成"]]  # 子任务不进评审,由 manager 关
        sprint24 = [periods["Sprint 24"]]
        sprint25 = [periods["Sprint 25"]]
        sprint26 = [periods["Sprint 26"]]

        # —— 阶段链基建 ——
        # 链形态与「⛓ 阶段链」按钮(instantiate 端点)的产物 1:1: 标题「前缀 · 阶段」、
        # 描述带「(阶段链「标准研发链」i/4)」、顺序阻塞、「链:前缀」标签。
        # stages 元组: (slug, 阶段名, task_type, assignee, reviewer, est, act, due, target列, goal, delivery, review)
        def seed_chain(chain_slug, prefix, milestone_id, period_list, stages):
            chain = {}
            prev_key = None
            total = len(stages)
            for i, (slug, name, ttype, assignee, reviewer, est, _act, due, _t, goal, _d, _r) in enumerate(stages):
                payload = {
                    "title": f"{prefix} · {name}",
                    "description": f"{goal}（阶段链「标准研发链」{i + 1}/{total}）",
                    "priority": "high" if name in ("研发", "测试") else "medium",
                    "task_type": ttype,
                    "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                    "estimated_hours": est,
                    "due_at": due + "T09:00:00Z", "period_ids": period_list,
                }
                if milestone_id:
                    payload["milestone_id"] = milestone_id
                task, created = ensure_task(tokens[assignee], f"{chain_slug}-{slug}", payload)
                ensure_label(pm, task["task_key"], f"链:{prefix}")
                if prev_key:
                    ensure_dependency(pm, task["task_key"], prev_key)
                prev_key = task["task_key"]
                chain[name] = (task, created)
                if created:
                    ok(f"链任务 {task['task_key']} {prefix} · {name}")
            return chain

        def advance_chain(chain, stages):
            """按各阶段 target 推进: 已完成走完整评审流,评审中走到填完交付内容停驻,进行中只流转,待处理不动(展示阻塞)。"""
            for (_slug, name, _tt, assignee, _rev, _est, act, _due, target, _g, delivery, review) in stages:
                task, _created = chain[name]
                key = task["task_key"]
                if target == "已完成":
                    if run_review_cycle(tokens, pm, sid, task, assignee, delivery, review, act,
                                        f"{task['title']} 完工登记"):
                        ok(f"{key} {task['title']} → 已完成")
                elif target == "评审中":
                    if api("GET", f"/tasks/{key}", pm)["status_id"] != sid["评审中"]:
                        at = tokens[assignee]
                        move(at, key, sid["进行中"], LANE_MAIN)
                        h = ensure_handover(at, key)
                        fill_handover_section(at, h, "交付内容", delivery)
                        move(at, key, sid["评审中"], LANE_MAIN)
                        ok(f"{key} {task['title']} 停驻「评审中」(评审结果留空,demo 现场评)")
                elif target == "进行中":
                    if move(tokens[assignee], key, sid["进行中"], LANE_MAIN):
                        ok(f"{key} {task['title']} → 进行中")

        step("4/9 v1.4.0 已发布: 审计导出阶段链 ×4 + 单任务 ×3(先全部建好,避免里程碑被提前自动达成)")
        # 链 D「审计日志导出」: v1.4.0 全量完工链 —— 需求/方案/研发/测试 四阶段,
        # 每个阶段都是独立任务、各自走完一次完整评审流(交接单 = 阶段评审记录)。
        chain_d_stages = [
            ("req", "需求", "feature", "pj_pm", "pj_qa", "2", "2", "2026-10-13", "已完成",
             "安全合规要求审计日志可导出归档:运营与审计方需要按筛选条件导出 CSV 留档,导出动作本身必须可审计。",
             "需求评审通过:导出场景、字段口径(操作人/动作/对象/结果/request_source)、合规要求(水印、留痕)已确认,纳入 v1.4.0 范围。",
             "需求评审通过。口径与安全组对齐,优先级 high,排期 Sprint 24。"),
            ("design", "方案", "design", "pj_be", "pj_pm", "3", "3", "2026-10-14", "已完成",
             "导出链路技术方案:异步生成 + 站内通知取件,单次上限 5 万行;水印含账号与时间戳;导出动作落审计。",
             "方案评审通过:任务队列异步生成 CSV、临时取件链接、限流与字段脱敏策略;性能与安全的折中已写清。",
             "方案评审通过。异步方案与限流策略符合安全评审意见。"),
            ("dev", "研发", "feature", "pj_be", "pj_pm", "8", "8", "2026-10-16", "已完成",
             "审计页支持按筛选条件导出 CSV:含操作人、动作、对象、结果、request_source 全字段;导出水印与操作留痕。",
             "导出功能已上线:单次上限 5 万行,异步生成 + 站内通知取件;导出动作本身落审计(who/when/筛选条件),水印含账号与时间戳。",
             "评审通过。导出限流与字段脱敏符合安全评审意见,纳入 v1.4.0 发布说明。"),
            ("test", "测试", "feature", "pj_qa", "pj_pm", "3", "3", "2026-10-17", "已完成",
             "导出功能验收:5 万行上限、异步取件、水印、审计回写四条验收点全覆盖。",
             "验收通过:5 万行上限、水印、审计回写三条都验了;边界(空结果/超限)用例已归档。",
             "评审通过。纳入 v1.4.0 发布说明。"),
        ]
        chain_d = seed_chain("chain-audit", "审计日志导出", milestones["v1.4.0 发布"], sprint24, chain_d_stages)

        # 单任务直发(链是生成器不是强制,独立需求照样单建): v1.4.0 另外三项
        done_plan = [
            ("period-stats", "周期健康度统计面板", "feature", "high", "pj_fe", "pj_pm",
             "10", "11", "2026-10-20",
             "项目首页周期视角:完成率、在制分布、临期任务三卡;周期下拉带状态 chip(进行中/未开始/已关闭)。",
             "面板已上线:完成率保留 1 位小数无无限循环;周期下拉按状态排序并带 chip 与完成计数;全部任务视角为全局概览。",
             "评审通过。数字取整规则统一收口在后端,前端只负责渲染;体验走查通过。"),
            ("subtask-gate", "子任务未完工禁止进评审门槛", "feature", "urgent", "pj_be", "pj_qa",
             "6", "6", "2026-10-22",
             "阶段门规则:父任务存在未完工子任务时禁止进入评审列,拦截动作落 blocked 审计;对 manager 与评审人同样生效。",
             "门槛已生效:拦截提示明确列出未完工子任务数;manager/评审人无豁免;审计 result=blocked 带完整上下文。",
             "评审通过。拦截文案与审计字段经测试组用例覆盖(含子任务取消的边界)。"),
            ("handover-tpl", "交接单结构化模板", "improvement", "medium", "pj_qa", "pj_pm",
             "6", "5", "2026-10-24",
             "交接单 wiki 模板结构化:交付内容/评审结果两个必备小节,小节非空才允许进/出评审;模板版本可演进。",
             "模板已切换:历史交接单不受影响,新单自动带两小节;填写状态在任务详情页可见。",
             "评审通过。模板小节名与门槛判据一致,后续新增小节走模板版本号管理。"),
        ]
        done_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, _act, due, desc, _d, _r in done_plan:
            task, created = ensure_task(pm, slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "milestone_id": milestones["v1.4.0 发布"], "estimated_hours": est,
                "due_at": due + "T09:00:00Z", "period_ids": sprint24,
            })
            done_tasks[slug] = (task, created)
            if created:
                ok(f"任务 {task['task_key']} {title}")

        # RC 父任务必须先建好并关联周期 —— 它是永不完工的叙事主线,
        # 后续子任务挂在它下面;周期内任务全完工时负责人只会收到「建议关闭」通知,周期本身不会自动关闭。
        rc_parent, rc_fresh = ensure_task(pm, "rc-verify", {
            "title": "v1.5.0 RC 验证与发布",
            "description": "v1.5.0 候选版验证与发布总控:回归测试 / 性能基准 / 发布说明 / 灰度计划四项齐备后,"
                           "方可进「评审中」开会定版。冻结(12-12)后只收 bugfix,正式发布 12-26。",
            "priority": "urgent", "task_type": "feature",
            "assignee_id": user_ids["pj_qa"], "reviewer_id": user_ids["pj_pm"],
            "milestone_id": milestones["v1.5.0 发布"],
            "due_at": "2026-11-19T09:00:00Z", "period_ids": sprint25,
        })
        rc_key = rc_parent["task_key"]

        step("5/9 完整评审周期: 链 D 四阶段 + 单任务 ×3(交接单 → 进评审 → 评审结论 → 关闭落工时)")
        advance_chain(chain_d, chain_d_stages)
        for slug, title, _tt, _pr, assignee, _rev, _est, act, _due, _desc, delivery, review in done_plan:
            task, _fresh = done_tasks[slug]
            if run_review_cycle(tokens, pm, sid, task, assignee, delivery, review, act, f"{title} 完工登记"):
                ok(f"{task['task_key']} {title} → 已完成(里程碑 v1.4.0 发布)")

        step("6/9 RC 验证(阶段门叙事: 子任务完工 → 交接单 → 停驻评审)+ Agent 治理包(被拦演示)")
        move(tokens["pj_qa"], rc_key, sid["进行中"], LANE_MAIN)

        sub_plan = [
            ("regression", "v1.5.0 全量回归测试", "pj_qa",
             "覆盖看板/评审流/周期/审计四大面共 214 条用例;阶段门相关用例优先,失败用例当日回归。", "8"),
            ("perf-bench", "性能基准复测", "pj_be",
             "看板首屏、任务详情、审计列表三个高频接口复测:P95 较 v1.4.0 不退化超过 5%。", "6"),
            ("release-notes", "发布说明与升级指南", "pj_pm",
             "面向管理员与普通用户两份说明:新特性清单、行为变化(子任务门槛文案)、升级与回退步骤。", "3"),
            ("canary-plan", "灰度发布计划", "pj_be",
             "先内部 dogfood 环境灰度 3 天,无 P1 问题再全量;监控面板与一键回退预案就位。", "4"),
        ]
        rc_subs = {}
        for slug, title, who, desc, act in sub_plan:
            sub, c = ensure_subtask(tokens[who], rc_key, slug, {
                "title": title, "description": desc, "priority": "high", "task_type": "feature",
                "assignee_id": user_ids[who], "reviewer_id": user_ids["pj_pm"],
            })
            rc_subs[slug] = (sub, who, act)
            if c:
                ok(f"子任务 {sub['task_key']} {title}")

        for slug, (sub, who, act) in rc_subs.items():
            key = sub["task_key"]
            move(tokens[who], key, sid["进行中"], LANE_SUB)
            move(pm, key, sid["已完成"], LANE_SUB, actual_hours=act, note=f"{sub['title']} 完成")
        ok("4 个 RC 子任务全部完工(触发父任务就绪通知)")

        h = ensure_handover(pm, rc_key)
        fill_handover_section(pm, h, "交付内容",
                              "v1.5.0 RC 四项就绪:回归 214 条全过 / P95 较 v1.4.0 持平 / 发布说明双版本齐 / 灰度计划(内部 3 天)已排。"
                              "提请评审定版,评审通过后按灰度计划推进,12-26 正式发布。")
        move(pm, rc_key, sid["评审中"], LANE_MAIN)
        ok(f"{rc_key} RC 验证 停驻「评审中」(评审结果留空,demo 现场评)")

        # Agent 治理增强包: 停在进行中列,子任务未启动 —— demo 现场拖进评审会被子任务门槛拦
        gov_parent, _ = ensure_task(tokens["pj_ai"], "agent-gov", {
            "title": "Agent 治理增强包",
            "description": "面向无人值守 Agent 的治理增强:高危操作审批单、限额配置、来源审计报表、会话回放。"
                           "子任务尚未启动——现场演示把它拖进「评审中」会被子任务门槛拦截(对评审人同样生效)。",
            "priority": "high", "task_type": "feature",
            "assignee_id": user_ids["pj_ai"], "reviewer_id": user_ids["pj_qa"],
            "milestone_id": milestones["v1.5.0 功能冻结"],
            "due_at": "2026-11-18T09:00:00Z", "period_ids": sprint25,
        })
        gov_key = gov_parent["task_key"]
        move(tokens["pj_ai"], gov_key, sid["进行中"], LANE_MAIN)
        gov_subs = []
        for slug, title in [("approval-switch", "高危操作人工审批开关"),
                            ("quota-config", "Agent 操作限额配置"),
                            ("source-report", "request_source 审计报表"),
                            ("session-replay", "Agent 会话回放")]:
            sub, _c = ensure_subtask(tokens["pj_ai"], gov_key, slug, {
                "title": title, "priority": "high", "task_type": "feature",
                "assignee_id": user_ids["pj_ai"], "reviewer_id": user_ids["pj_pm"],
            })
            gov_subs.append(sub)
        # 交接单先填好 —— 让现场拦截确定性地来自「子任务门槛」而不是交接单门槛
        gh = ensure_handover(tokens["pj_ai"], gov_key)
        fill_handover_section(tokens["pj_ai"], gh, "交付内容",
                              "治理包方案与交互稿已就绪(审批单/限额/来源报表/会话回放四项);开发待子任务排期启动。")
        ok(f"{gov_key} Agent 治理增强包 停驻「进行中」列(4 个子任务未启动)")

        # —— 预期拦截: 评审人 qa 在子任务未完工时把治理包拖进评审中,被阶段门拦下(留 blocked 审计)。
        # 仅叙事未展开时尝试(重跑时前提不变——治理包永停在进行中,故每次重跑都会再留一条 blocked,属预期)。
        gov_now = api("GET", f"/tasks/{gov_key}", pm)
        if gov_now["status_id"] != sid["评审中"]:
            try:
                api("POST", f"/tasks/{gov_key}/transition", tokens["pj_qa"],
                    {"status_id": sid["评审中"], "expected_updated_at": gov_now["updated_at"]})
                warn("qa 提前转评审未被拦截!子任务门槛疑似未生效")
            except ApiError as e:
                ok(f"预期拦截 ✓ qa 提前转评审被拒: {e.message}")

        step("7/9 在制阶段链 ×3(泳道/周报/燃尽)+ 单任务 ×3 + 需求池 ×7 + 依赖/删除恢复/评论/工时")
        # 链 A「看板泳道」: 需求/方案已评完,研发在制,测试未启动(被研发阻塞,展示链上阻塞关系)
        chain_a_stages = [
            ("req", "需求", "feature", "pj_pm", "pj_qa", "2", "2", "2026-11-04", "已完成",
             "看板信息密度升高后需要分组视角:按负责人/优先级泳道分组,拖拽即改派;与阶段门规则联动(禁拖列置灰)。",
             "需求评审通过:泳道分组维度(负责人/优先级)、拖拽改派交互、禁拖列置灰联动已确认,纳入 v1.5.0 must 范围。",
             "需求评审通过。交互由前端牵头,研发排期 Sprint 25。"),
            ("design", "方案", "design", "pj_fe", "pj_pm", "3", "3", "2026-11-06", "已完成",
             "泳道视图技术方案:前端虚拟滚动 + 分组聚合本地计算,拖拽改派复用现有流转接口;泳道内排序记忆落用户偏好。",
             "方案评审通过:分组计算不新增后端接口,排序记忆走用户偏好存储;性能预算看板 200 任务不卡顿。",
             "方案评审通过。注意与阶段门置灰规则的样式统一。"),
            ("dev", "研发", "feature", "pj_fe", "pj_pm", "10", "0", "2026-11-06", "进行中",
             "看板支持按负责人/优先级泳道分组:拖拽即改派,泳道内排序记忆;与阶段门规则联动(禁拖列置灰)。", "", ""),
            ("test", "测试", "feature", "pj_qa", "pj_pm", "3", "0", "2026-11-12", "待处理",
             "泳道视图验收:分组/拖拽改派/置灰联动/排序记忆四条验收点。", "", ""),
        ]
        chain_a = seed_chain("chain-swimlane", "看板泳道", milestones["v1.5.0 功能冻结"], sprint25, chain_a_stages)

        # 链 B「工时周报」: 研发完工,测试在评审(交付内容已填、评审结果留空 → demo 现场评)
        chain_b_stages = [
            ("req", "需求", "feature", "pj_pm", "pj_qa", "2", "2", "2026-11-05", "已完成",
             "管理侧需要每周工时汇总视角:按人/任务/类型三视角,异常(超估 20%+)高亮;数据口径对齐审计导出。",
             "需求评审通过:三视角口径、超估 20% 高亮规则、每周一 09:00 自动生成已确认,纳入 v1.5.0 must 范围。",
             "需求评审通过。口径必须与审计导出对齐,避免两套数。"),
            ("design", "方案", "design", "pj_be", "pj_pm", "3", "3", "2026-11-06", "已完成",
             "周报生成方案:每周一 09:00 定时任务汇总上周工时,落库快照 + 站内通知;口径 SQL 与审计导出共用。",
             "方案评审通过:快照表可回溯历史周;异常判定在汇总 SQL 内完成,前端只渲染;复用审计导出字段口径。",
             "方案评审通过。定时任务失败要有重试与告警。"),
            ("dev", "研发", "feature", "pj_be", "pj_pm", "8", "8", "2026-11-10", "已完成",
             "每周一 09:00 自动生成上周工时周报:按人/任务/类型三视角,异常(超估 20%+)高亮;数据口径对齐审计导出。",
             "周报功能已完成:定时任务 + 三视角聚合 + 异常高亮上线;快照表可回溯历史周;口径与审计导出对齐(依赖其字段口径)。",
             "评审通过。超估阈值 20% 先做死,后续可配;转测试验收。"),
            ("test", "测试", "feature", "pj_qa", "pj_pm", "3", "0", "2026-11-13", "评审中",
             "周报验收:三视角数据正确性、异常高亮阈值、快照回溯三条验收点。",
             "验收进行中:三视角数据已对账(抽 3 人/10 任务核对无差);快照回溯已验;异常高亮阈值用例 2 条待跑。提请评审。", ""),
        ]
        chain_b = seed_chain("chain-weekly", "工时周报", None, sprint25, chain_b_stages)

        # 链 C「燃尽图」: 需求已评完,方案在制(口径待定),研发/测试未启动
        chain_c_stages = [
            ("req", "需求", "feature", "pj_pm", "pj_qa", "2", "2", "2026-11-06", "已完成",
             "里程碑维度燃尽:剩余任务数/剩余工时双线,理想线对照;帮助 PM 在冻结前识别进度风险。",
             "需求评审通过:双线 + 理想线 + 里程碑页签入口已确认;数据源复用周期统计口径,纳入 v1.5.0 must 范围。",
             "需求评审通过。口径细节在方案阶段定,先定一条线还是两条线。"),
            ("design", "方案", "design", "pj_fe", "pj_pm", "4", "0", "2026-11-13", "进行中",
             "里程碑维度燃尽:剩余任务数/剩余工时双线,理想线对照;数据源复用周期统计口径,方案评审先定口径。", "", ""),
            ("dev", "研发", "feature", "pj_fe", "pj_pm", "8", "0", "2026-11-18", "待处理",
             "燃尽图实现:图表库复用周期统计面板同款,双线 + 理想线;里程碑页签入口。", "", ""),
            ("test", "测试", "feature", "pj_qa", "pj_pm", "2", "0", "2026-11-20", "待处理",
             "燃尽图验收:数据口径与周期统计一致、理想线计算、空里程碑边界。", "", ""),
        ]
        chain_c = seed_chain("chain-burndown", "燃尽图", None, sprint25, chain_c_stages)

        advance_chain(chain_a, chain_a_stages)
        advance_chain(chain_b, chain_b_stages)
        advance_chain(chain_c, chain_c_stages)

        # 单任务直发(改进类小需求不走链): 通知偏好/Wiki 对比 在制,移动端一期被 RC 阻塞未启动
        single_plan = [
            ("notify-prefs", "消息通知偏好设置", "improvement", "medium", "pj_be", "pj_qa", "6", "2026-11-05", "进行中",
             "通知按事件类型 + 渠道(站内/邮件)矩阵配置;阶段门拦截、评审结论两类默认强提醒不可关。"),
            ("wiki-diff", "Wiki 版本对比视图", "improvement", "low", "pj_fe", "pj_pm", "8", "2026-11-17", "进行中",
             "wiki 任意两版本 diff 视图:行级增删高亮 + 作者着色(复用 blame 数据);交接单文档同样适用。"),
            ("mobile-p1", "移动端适配一期", "feature", "medium", "pj_pm", "pj_qa", "16", "2026-11-19", "待处理",
             "一期只做看板与任务详情只读 + 评审结论填写;接口与 v1.5.0 RC 对齐,排在 RC 定版后启动开发。"),
        ]
        single_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, due, stage, desc in single_plan:
            task, created = ensure_task(tokens[assignee], slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "estimated_hours": est, "due_at": due + "T09:00:00Z", "period_ids": sprint25,
            })
            single_tasks[slug] = (task, created)
            if stage == "进行中":
                move(tokens[assignee], task["task_key"], sid["进行中"], LANE_MAIN)
            if created:
                ok(f"任务 {task['task_key']} {title} → {stage}")

        todo_plan = [
            ("okr-view", "OKR 对齐视图", "feature", "low", "pj_pm", "pj_qa", "2026-11-27",
             "任务可挂公司 OKR 关键结果,里程碑页聚合对齐度;先做只读视图,不写回。"),
            ("cross-proj-deps", "跨项目依赖看板", "feature", "medium", "pj_be", "pj_pm", "2026-12-04",
             "依赖关系跨项目可视化:被阻塞方自动收到阻塞方状态变化通知。"),
            ("custom-fields", "自定义字段配置", "feature", "medium", "pj_be", "pj_pm", "2026-12-08",
             "项目级自定义字段(单行文本/下拉/日期),进任务详情与列表筛选;审计快照同步记录。"),
            ("bulk-ops", "看板批量操作", "improvement", "low", "pj_fe", "pj_qa", "2026-11-25",
             "多选任务批量改派/挂周期/加标签;批量操作走单条审计聚合,避免刷屏。"),
            ("webhook", "开放 Webhook", "feature", "high", "pj_be", "pj_pm", "2026-12-10",
             "任务/评审/里程碑事件外发 Webhook:签名验证 + 失败重投;与 Agent 通道共用事件总线。"),
            ("sso", "SSO 登录接入(OIDC)", "feature", "medium", "pj_be", "pj_qa", "2026-12-09",
             "标准 OIDC 接入企业 IdP:账号自动供给(按部门映射),本地密码可禁用。"),
            ("theme", "暗色主题细节打磨", "improvement", "low", "pj_fe", "pj_pm", "2026-11-24",
             "暗色模式对比度与chip/看板列配色细节走查,修一轮视觉回归。"),
        ]
        todo_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, due, desc in todo_plan:
            task, created = ensure_task(tokens[assignee], slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "due_at": due + "T09:00:00Z", "period_ids": sprint26,
            })
            todo_tasks[slug] = task
            if created:
                ok(f"任务 {task['task_key']} {title} → 待处理(Sprint 26)")

        # 依赖: 工时周报·研发 ← 审计导出·测试(已满足);移动端一期 ← RC 验证(未满足,阻塞展示)
        ensure_dependency(pm, chain_b["研发"][0]["task_key"], chain_d["测试"][0]["task_key"])
        ensure_dependency(pm, single_tasks["mobile-p1"][0]["task_key"], rc_key)
        ok("依赖: 工时周报·研发←审计导出·测试(已满足) / 移动端一期←RC 验证(阻塞中)")

        # 删除 → 恢复叙事(仅本轮新建时重演,保证重跑幂等)
        log_task, log_fresh = ensure_task(tokens["pj_fe"], "old-roadmap", {
            "title": "旧版 Roadmap 评审材料归档", "description": "v1.3 时代的 Roadmap 评审任务,内容已被 v1.5.0 规划取代,误删后需恢复存档。",
            "priority": "low", "task_type": "docs",
            "assignee_id": user_ids["pj_fe"], "reviewer_id": user_ids["pj_pm"],
            "period_ids": sprint24,
        })
        if log_fresh:
            api("POST", f"/tasks/{log_task['task_key']}/delete", tokens["pj_fe"],
                {"reason": "以为已被新规划取代,误操作删除"})
            api("POST", f"/tasks/{log_task['task_key']}/restore", pm)
            ok(f"{log_task['task_key']} 旧版 Roadmap: 林见微误删 → 祝遥恢复")

        # 评论与手动工时(仅任务本轮新建时写,避免重跑重复)
        comment_plan = [
            (rc_key, "pj_pm", rc_fresh,
             "RC 评审会定 11-19 下午:回归报告、性能对比、灰度计划三样上屏;发布说明初稿会前两小时发群里。"),
            (chain_c["方案"][0]["task_key"], "pj_pm", chain_c["方案"][1],
             "燃尽口径先定「剩余任务数」一条线就够,工时线等周报功能上线后再加,别一次做满。"),
            (chain_d["测试"][0]["task_key"], "pj_qa", chain_d["测试"][1],
             "导出功能验收通过:5 万行上限、水印、审计回写三条都验了 ✓ 用例已归档。"),
        ]
        if log_fresh:
            comment_plan.append((log_task["task_key"], "pj_pm", True,
                                 "任务已恢复。归档类任务请走关闭流程,不要直接删除。"))
        for key, who, fresh, body in comment_plan:
            if fresh:
                api("POST", f"/tasks/{key}/comments", tokens[who], {"body": body})

        worklog_plan = [
            (chain_a["研发"], "pj_fe", "2026-10-13", "5", "泳道分组与拖拽改派联调,禁拖列置灰待联"),
            (single_tasks["notify-prefs"], "pj_be", "2026-10-14", "4", "偏好矩阵存储结构与默认强提醒事件梳理"),
            (chain_c["方案"], "pj_fe", "2026-10-14", "3", "燃尽口径方案对比稿(任务数 vs 工时)"),
        ]
        for (task, fresh), who, day, hours, desc in worklog_plan:
            if fresh:
                api("POST", "/work-logs", tokens[who], {
                    "task_key": task["task_key"], "work_date": day,
                    "hours": hours, "description": desc,
                })
        ok("评论 ×3 + 手动工时 ×3")

        # ---------------- Agent 实操: API Key 直连 ----------------
        step("8/9 Agent 实操(pj_ai 签 API Key → 直连建任务/评论/工时,审计 request_source=openapi)")
        ai = tokens["pj_ai"]
        key_view, key_plain, key_fresh = agent_api_key(ai)
        if key_fresh:
            ok(f"签发 API Key {key_view['key_prefix']}…(挂在 欧阳澈/pj_ai 本人名下,可回显可吊销)")
        else:
            ok(f"复用 API Key {key_view['key_prefix']}…(reveal 回显明文)")

        # 以下全部用 API Key 直连(Bearer = Key 明文,非 JWT): 审计 request_source=openapi、api_key_id 落库
        scan_task, scan_fresh = ensure_task(key_plain, "agent-scan", {
            "title": "[Agent] Sprint 25 健康度扫描: 2 个任务临期未更新",
            "description": "欧阳澈的 Agent 每日 09:00 扫描产出:Sprint 25 范围内 2 个任务超 5 天未更新状态、"
                           "1 个任务工时超估 20%。已派祝遥跟进收敛。\n\n"
                           "本任务由 Agent 通过 API Key 自动创建(非人工操作)——审计日志 request_source=openapi、"
                           "api_key_id 指向本人名下 Key,来源可辨、责任可溯。",
            "priority": "medium", "task_type": "chore",
            "assignee_id": user_ids["pj_pm"], "reviewer_id": user_ids["pj_ai"],
            "due_at": "2026-11-04T09:00:00Z", "period_ids": sprint25,
        })
        scan_key = scan_task["task_key"]
        if scan_fresh:
            api("POST", f"/tasks/{scan_key}/comments", key_plain, {
                "body": "扫描依据:状态快照 + 工时台账(口径同审计导出)。明细:临期任务看板列「进行中」2 项;"
                        "超估任务 1 项(超 22%)。每日 09:00 自动复扫,异常收敛后本任务由 Agent 自行关闭。"})
            api("POST", "/work-logs", key_plain, {
                "task_key": scan_key, "work_date": "2026-10-15",
                "hours": "0.2", "description": "Sprint 25 健康度自动扫描执行"})
            api("POST", "/work-logs", key_plain, {
                "task_key": scan_key, "work_date": "2026-10-15",
                "hours": "0.3", "description": "扫描结果复核与异常派发"})
            ok(f"{scan_key} Agent 建任务 + 评论 ×1 + 工时 ×2(全部走 API Key,审计来源 openapi)")
        else:
            ok(f"{scan_key} Agent 任务已存在,跳过写入(幂等)")

        step("9/9 项目文档(wiki ×4,正文引用真实任务编号)")
        k = {slug: t["task_key"] for slug, (t, _c) in done_tasks.items()}
        k.update({slug: t["task_key"] for slug, (t, _c) in single_tasks.items()})
        k.update({slug: t["task_key"] for slug, t in todo_tasks.items()})
        for tag, chain in (("a", chain_a), ("b", chain_b), ("c", chain_c), ("d", chain_d)):
            for stage_name, (t, _c) in chain.items():
                k[f"{tag}-{stage_name}"] = t["task_key"]
        k["rc"] = rc_key
        k["gov"] = gov_key
        k["scan"] = scan_key
        sub_keys = {slug: s["task_key"] for slug, (s, _w, _a) in rc_subs.items()}

        ensure_wiki(pm, pid, "v1.5.0 版本规划与范围定义", f"""# v1.5.0 版本规划与范围定义

    ## 版本节奏

    | 节点 | 日期 | 系统承载 |
    | --- | --- | --- |
    | RC 验证 | Sprint 25(11-02 ~ 11-20) | {k['rc']}(评审中) |
    | 功能冻结 | 12-12 | 里程碑,冻结后只收 bugfix |
    | 正式发布 | 12-26 | 里程碑 |

    ## 范围(must)—— 在制需求一律走「阶段链」(需求 → 方案 → 研发 → 测试)

    - 看板泳道链(自 {k['a-需求']} 起):研发 {k['a-研发']} 进行中,测试 {k['a-测试']} 待启动
    - 工时周报链(自 {k['b-需求']} 起):测试 {k['b-测试']} 评审中
    - 里程碑燃尽图链(自 {k['c-需求']} 起):方案 {k['c-方案']} 进行中
    - 通知偏好 {k['notify-prefs']}(改进类单任务直发;阶段门拦截/评审结论默认强提醒)

    ## 范围(should / could)

    - Wiki 版本对比 {k['wiki-diff']}、移动端一期 {k['mobile-p1']}(依赖 RC 定版,阻塞中)
    - Agent 治理增强包 {k['gov']} —— 力争冻结前完成,否则顺延 v1.5.1

    ## 范围外(Sprint 26 待处理再评)

    OKR 对齐 {k['okr-view']}、跨项目依赖 {k['cross-proj-deps']}、自定义字段 {k['custom-fields']}、Webhook {k['webhook']}、SSO {k['sso']}。
    """)

        ensure_wiki(pm, pid, "发版流程与发布评审清单", f"""# 发版流程与发布评审清单

    ## 流程(阶段 = 任务,看板列 = 通用生命周期)

    在制需求以「阶段链」推进:**需求 → 方案 → 研发 → 测试** 四个阶段任务,顺序阻塞、同挂「链:」标签;
    看板列只有 待处理 → 进行中 → 评审中 → 已完成 —— 列只回答「任务处于生命周期哪一段」,阶段进展看链不看列。

    1. 每个阶段任务各自走评审:进「评审中」前填交接单「交付内容」,出评审必须填「评审结果」;
       交接单门槛**按任务类型生效**:仅 feature 类型必填,design 等类型豁免(豁免的是门槛不是功能,仍可主动建单);
    2. **子任务未全部完工禁止进评审** —— 对 manager 与评审人同样生效(规则见 {k['subtask-gate']},拦截案例见 {k['gov']});
    3. 只有产品经理或任务评审人能点「已完成」,工时随关闭自动登记;
    4. 新需求在任务页点「新建任务 → 阶段链」按模板一键生成四阶段任务,不必手工连建四个。

    ## RC 评审清单(对照 {k['rc']} 交接单逐项过)

    - [ ] 全量回归报告({sub_keys['regression']}):214 条用例全过,失败用例清零
    - [ ] 性能基准({sub_keys['perf-bench']}):P95 较 v1.4.0 退化 ≤5%
    - [ ] 发布说明双版本({sub_keys['release-notes']}):管理员版 + 用户版
    - [ ] 灰度计划({sub_keys['canary-plan']}):内部 dogfood 3 天,一键回退预案

    ## 发布纪律

    - 冻结(12-12)后只收 bugfix,新功能一律挂 v1.5.1;
    - 发布当值:程一舟(后端)+ 左婷(测试)双人在场;
    - 发布后 48 小时内由 Agent 做健康度复扫(参考 {k['scan']} 同款机制)。
    """)

        ensure_wiki(pm, pid, "Agent 接入与治理规范", f"""# Agent 接入与治理规范

    智能体组(欧阳澈)的 Agent 以 **API Key 直连** 系统,不模拟人工点击、不共用账号。

    ## 接入方式

    1. 本人在「我的 → API Key」签发 Key(可设过期时间、可回显明文、可随时吊销);
    2. Agent 用 `Authorization: Bearer <Key>` 调 OpenAPI,权限等同本人;
    3. 审计日志 `request_source=openapi` + `api_key_id` 双字段,**谁签的 Key 谁负责**。

    ## 当前在跑的能力(示例: {k['scan']})

    - 每日 09:00 迭代健康度扫描:临期未更新、工时超估两类异常,自动建任务派给 PM;
    - 扫描耗时由 Agent 自己登工时(0.2h/次),工作量可统计。

    ## 治理红线(增强包 {k['gov']} 落地前的人工约定)

    - 高危操作(删任务/改矩阵/动成员)**必须人工**,Agent 只读写任务、评论、工时;
    - 单人单 Key,禁止转借;Key 吊销即失效,审计留存历史操作;
    - Agent 建的任务标题统一 `[Agent]` 前缀,一眼可辨。
    """)

        ensure_wiki(pm, pid, "Sprint 24 复盘纪要", f"""# Sprint 24 复盘纪要(10-12 ~ 10-30)

    ## 交付(v1.4.0,7/7 达成 ✓)

    - 审计日志导出链(自 {k['d-需求']} 起):需求/方案/研发/测试 四阶段全程走评审 —— 5 万行上限 + 水印 + 审计回写(验收见 {k['d-测试']})
    - {k['period-stats']} 周期健康度统计面板 —— 完成率取整收口后端,周期下拉带状态 chip
    - {k['subtask-gate']} 子任务门槛 —— 拦截留 blocked 审计,无豁免
    - {k['handover-tpl']} 交接单结构化模板 —— 两小节非空门槛(按任务类型生效,feature 必交)

    ## 做得好的

    - 阶段门规则全部系统承载,评审会只看交接单,不看口头汇报;
    - 审计导出第一个按「阶段链」全程走完:每个阶段一次评审,交接单就是阶段评审记录,回溯一目了然;
    - 完成率无限循环小数的显示问题在面板上线前修掉,前后端职责厘清。

    ## 要改进的

    - 归档类任务被误删({k.get('old-roadmap', 'PJ-?')}):后续归档走关闭流程,删除权限再收一档;
    - Sprint 中期需求插入 2 次,下个迭代待处理评审要严格按冻结时间卡点。
    """)
        ok("wiki ×4 就绪")

        # ---------------- 汇总 ----------------
        step("seed 完成 —— 演示数据总览")
        tasks = as_list(api("GET", f"/projects/{PROJECT_KEY}/tasks?page_size=100", pm))
        buckets = {}
        for t in tasks:
            name = next((n for n, i in sid.items() if i == t["status_id"]), "?")
            buckets[name] = buckets.get(name, 0) + 1
        for name in LANE_NAMES:
            print(f"    {name}: {buckets.get(name, 0)} 个任务")
        ms = {m["name"]: m for m in as_list(api("GET", f"/projects/{PROJECT_KEY}/milestones", pm))}
        v140_ms = ms.get("v1.4.0 发布", {})
        print(f"    里程碑 v1.4.0 发布: {'已达成 ✓' if v140_ms.get('is_reached') else '未达成'} "
              f"({v140_ms.get('task_done', '?')}/{v140_ms.get('task_total', '?')})")

        print(f"""
    ==> 演示路线
        1. 看板四列通用生命周期: 待处理 → 进行中 → 评审中 → 已完成;「阶段 = 任务」——
           在制需求走阶段链(需求/方案/研发/测试,顺序阻塞),任务页筛标签「链:」可看全组
        2. 交接单门槛按类型生效: 仅 feature 必交接单 —— 对比「审计日志导出 · 方案」(design,豁免)
           与「··· · 研发」(feature,必填)两条链任务的评审记录
        3. {rc_key}「v1.5.0 RC 验证」: 评审中 + 交接单(交付内容已填,评审结果留空 → 现场评)
        4. {gov_key}「Agent 治理增强包」: 现场拖进「评审中」→ 子任务门槛拦截(审计留 blocked)
        5. 任务页「新建任务 → 阶段链」: 现场生成一条标准研发链,形态与既有链完全一致
        6. Agent 实操: {scan_key} 由 API Key 直连创建 → 审计页筛 request_source=openapi,
           可见 Key 归属(欧阳澈)、建任务/评论/工时全链路;「我的 → API Key」可现场吊销
        7. 周期下拉: Sprint 24 进行中(状态 chip),v1.4.0 里程碑已达成(7/7)
        8. 审计日志: 搜 transition_rules / handover / task 可看评审全链路

    ==> 演示账号(密码统一 {DEMO_PASSWORD})
        pj_pm 祝遥(产品经理)   pj_be 程一舟(后端)   pj_fe 林见微(前端)
        pj_qa 左婷(测试)      pj_ai 欧阳澈(智能体)
    """)
    _scene_main()


# ---- 场景 gov（原样取自 seed_gov_demo.py） ----
def run_gov():
    activate("gov")

    def ensure_department_grants(pm_token, dept_ids):
        """按部门授权项目角色:建设方/承建方 member,监理方 viewer(只读)。
        grant 接口是 upsert(改角色/恢复撤销同一个接口);父部门 GOV 的整体授权会把监理方也带成 member,必须撤销。"""
        def active_grants():
            d = api("GET", f"/projects/{PROJECT_KEY}/department-grants", pm_token)
            return {g["department_id"]: g for g in as_list(d) if not g.get("revoked_at")}

        grants = active_grants()
        gov_parent = dept_ids["GOV"]
        if gov_parent in grants:
            api("POST", f"/projects/{PROJECT_KEY}/department-grants/{gov_parent}/revoke", pm_token)
            ok("撤销父部门 智慧园区项目办 整体授权(避免监理方沿部门树继承 member)")
            grants = active_grants()
        for code, role in [("GOV-OWN", "member"), ("GOV-VEN", "member"), ("GOV-SUP", "viewer")]:
            did = dept_ids[code]
            if (grants.get(did) or {}).get("role") == role:
                continue
            api("POST", f"/projects/{PROJECT_KEY}/department-grants", pm_token,
                {"department_id": did, "role": role})
            ok(f"部门授权 {code} → {role}")

    def ensure_project(pm_token, dept_ids):
        try:
            return api("GET", f"/projects/{PROJECT_KEY}", pm_token)
        except ApiError as e:
            if e.status != 404:
                raise
        proj = api("POST", "/projects", pm_token, {
            "project_key": PROJECT_KEY,
            "name": PROJECT_NAME,
            "description": "星洲市智慧园区信息化平台建设项目验收管理:建设方(管委会信息中心)、承建方(星洲集成)、"
                           "监理方(正衡监理)三方协同;初验 → 整改复测 → 终验 → 档案移交全流程系统承载,"
                           "验收报告即交接单;监理方 viewer 角色全程只读、越权操作一律拦截。",
            # 主部门挂建设方(自动产生 GOV-OWN 的 member 授权);承建/监理的授权由 ensure_department_grants 显式授予。
            # 不能挂父部门 GOV:整体授权沿部门树下沉,监理方会被带成 member,viewer 演示失效。
            "primary_department_id": dept_ids["GOV-OWN"],
        })
        ok(f"项目 {PROJECT_KEY}({PROJECT_NAME})")
        return proj

    def ensure_task(token, slug, payload):
        """按 client_request_id 幂等建任务;撞 409 说明已建过,取回已有任务。"""
        payload = dict(payload)
        payload["client_request_id"] = f"gov-seed-{slug}"
        try:
            return api("POST", f"/projects/{PROJECT_KEY}/tasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_subtask(token, parent_key, slug, payload):
        payload = dict(payload)
        payload["client_request_id"] = f"gov-seed-{slug}"
        try:
            return api("POST", f"/tasks/{parent_key}/subtasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_statuses(pm_token):
        """默认 4 列(待处理/进行中/评审中/已完成) → 重命名 + 新增两列 active + 排序成六列。"""
        def fetch():
            return as_list(api("GET", f"/projects/{PROJECT_KEY}/statuses", pm_token))

        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}

        # 1) 默认列重命名(按 category 找,重复执行时按名字已命中)
        rename_map = {"todo": "待启动", "review": "验收评审", "done": "已完成"}
        for cat, wanted in rename_map.items():
            if wanted in by_name:
                continue
            cand = next((s for s in statuses if s["category"] == cat), None)
            if cand:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{cand['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": cand["updated_at"]})
                ok(f"状态列 「{cand['name']}」→「{wanted}」")

        # 2) active 三列: 默认「进行中」改名「建设实施」,再补「联调测试」「整改复测」
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        for wanted in ("建设实施", "联调测试", "整改复测"):
            if wanted in by_name:
                continue
            legacy = by_name.pop("进行中", None)
            if legacy:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{legacy['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": legacy["updated_at"]})
                ok(f"状态列 「进行中」→「{wanted}」")
            else:
                api("POST", f"/projects/{PROJECT_KEY}/statuses", pm_token,
                    {"name": wanted, "category": "active"})
                ok(f"状态列 新增「{wanted}」")

        # 3) 排序(必须含全部状态 id)
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        order = [by_name[name]["id"] for name, _cat in STATUS_PLAN if name in by_name]
        extras = [s["id"] for s in statuses if s["name"] not in dict(STATUS_PLAN)]
        api("PATCH", f"/projects/{PROJECT_KEY}/statuses/order", pm_token,
            {"status_ids": order + extras})
        return {name: by_name[name]["id"] for name, _cat in STATUS_PLAN}

    def apply_matrix(pm_token, project_id):
        """阶段门三件套: 评审必交接单 + 子任务未完禁转阶段 + member/assignee 不能完工
        (manager 与任务评审人自动全放行,viewer 无任何流转权限,兜底 block)。"""
        api("PUT", f"/projects/{project_id}/transition-rules/matrix", pm_token, {
            "role_to_categories": {
                "member": ["todo", "active", "review"],
                "viewer": [],
            },
            "relation_to_categories": {
                "assignee": ["todo", "active", "review"],
                "reporter": ["todo"],
            },
            "require_handover_on_review": True,
            "allow_incomplete_subtasks": False,
        })
        ok("流转矩阵: 评审必交接单 / 子任务门槛 / 仅 manager·reviewer 可完工 / viewer 零权限")

    def _scene_main():
        print(f"==> GOV 政企验收 demo seed 开始  API={API_BASE}  admin={ADMIN_ACCOUNT}")
        if not ADMIN_PASSWORD:
            print("✗ 未找到管理员密码: 请设 ADMIN_PASSWORD 环境变量,或在脚本同目录 .env 里配置。")
            sys.exit(1)

        admin_token = login_usable(ADMIN_ACCOUNT, ADMIN_PASSWORD)
        ok(f"管理员 {ADMIN_ACCOUNT} 登录")

        step("1/9 三方组织(项目办 + 建设方/承建方/监理方)")
        dept_ids = ensure_departments(admin_token)

        step("2/9 演示账号(5 个,统一密码 " + DEMO_PASSWORD + ")")
        user_ids = ensure_users(admin_token, dept_ids)

        tokens = {account: login_usable(account, DEMO_PASSWORD) for account, _n, _d, _r in USERS}
        pm = tokens["gov_pm"]

        step("3/9 项目 + 成员 + 六列看板 + 阶段门矩阵(viewer 零权限)")
        proj = ensure_project(pm, dept_ids)
        pid = proj["id"]
        ensure_department_grants(pm, dept_ids)  # 先授权(监理方=viewer),再核对成员——部门来源成员无需 direct 行
        ensure_members(pm, user_ids)
        sid = ensure_statuses(pm)  # 状态名 → id
        apply_matrix(pm, pid)
        milestones = ensure_milestones(pm, user_ids["gov_pm"])
        periods = ensure_periods(pm)

        LANE_MAIN = [sid["待启动"], sid["建设实施"], sid["验收评审"], sid["已完成"]]
        LANE_SUB = [sid["待启动"], sid["建设实施"], sid["已完成"]]
        prep = [periods["初验准备期"]]
        rectify = [periods["整改复测期"]]
        final = [periods["终验移交期"]]

        step("4/9 初验范围建设任务 ×4(承建方交付,先全部建好)+ 初验评审会总控任务")
        done_plan = [
            ("cabling", "园区综合布线及网络建设", "feature", "high", "gov_dev",
             "12", "13", "2026-10-16",
             "12 栋楼宇光纤到楼 + 无线 AP 全覆盖:含管线敷设、机房配线、网络割接方案与回退预案;出具竣工图纸与链路测试报告。",
             "交付内容:综合布线竣工图 12 册、福禄克链路测试报告(合格率 100%)、网络割接记录(10-08 凌晨割接,零回退);核心-汇聚-接入三层拓扑已稳定运行 7 天。",
             "初验意见:通过。竣工资料齐套,链路质量达标;割接回退预案经演练有效。准予进入初验评审会审议。"),
            ("security-iot", "安防监控平台部署上线", "feature", "high", "gov_dev",
             "10", "10", "2026-10-20",
             "218 路高清监控接入 + 周界报警联动:平台部署、存储 90 天配置、与门禁/消防系统对接联调。",
             "交付内容:监控平台上线运行报告(在线率 99.6%)、218 路点位清单与命名规范、联动测试记录;存储策略 90 天已生效并抽验。",
             "初验意见:通过。发现 2 处监控盲区(北门卸货区、B3 车库拐角),已开整改通知单(见整改复测任务子项),不影响整体通过。"),
            ("datacenter", "数据中心机房建设", "feature", "urgent", "gov_dev",
             "14", "15", "2026-10-22",
             "B 级机房:供配电(2N UPS)、精密空调、动环监控、消防气体灭火;含满载压测与 UPS 切换方案。",
             "交付内容:机房竣工验收单、2N UPS 配置与满载压测报告(带载 82% 运行 4h)、动环监控点位表、消防验收备案回执。",
             "初验意见:通过。UPS 切换未做带载演练,列入整改项限期复测(见整改复测任务子项);其余各项指标符合 B 级机房标准。"),
            ("portal", "一网通办门户联调与试运行", "feature", "high", "gov_test",
             "8", "9", "2026-10-24",
             "园区企业/居民服务门户:32 项服务事项上线,与市政务云统一身份认证对接,试运行 14 天收集反馈。",
             "交付内容:门户试运行报告(14 天,注册 1,872 户、办件 3,406 笔、满意度 96.2%)、统一身份认证对接联调记录、无障碍检测初测报告。",
             "初验意见:通过。无障碍改造有 3 项未达标(对比度、键盘导航),列入整改项;试运行数据达到合同考核口径。"),
        ]
        done_tasks = {}
        for slug, title, ttype, prio, assignee, est, _act, due, desc, _d, _r in done_plan:
            task, created = ensure_task(pm, slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids["gov_pm"],
                "milestone_id": milestones["初验通过"], "estimated_hours": est,
                "due_at": due + "T09:00:00Z", "period_ids": prep,
            })
            done_tasks[slug] = (task, created)
            if created:
                ok(f"任务 {task['task_key']} {title}")

        # 初验评审会总控任务必须先建好并挂「初验通过」里程碑 —— 它是永不停在 done 的叙事主线,
        # 里程碑保持 4/5 未达成;demo 现场评完它,里程碑即 5/5 自动达成。
        kickoff, kickoff_fresh = ensure_task(pm, "initial-review", {
            "title": "初验评审会组织与初验报告",
            "description": "初验评审会总控:四项建设任务交付物汇总、初验报告编制、评审会组织(专家 3 人 + 三方到会)、"
                           "会议纪要签署。会议定 10-28 下午,评审结论现场填写——通过则「初验通过」里程碑自动达成(5/5)。",
            "priority": "urgent", "task_type": "docs",
            "assignee_id": user_ids["gov_doc"], "reviewer_id": user_ids["gov_pm"],
            "milestone_id": milestones["初验通过"],
            "due_at": "2026-10-28T09:00:00Z", "period_ids": prep,
        })
        kickoff_key = kickoff["task_key"]

        step("5/9 完整验收周期 ×4(交接单=交付清单 → 进验收评审 → 建设方评审结论 → 关闭落工时)")
        for slug, title, _tt, _pr, assignee, _est, act, _due, _desc, delivery, review in done_plan:
            task, _fresh = done_tasks[slug]
            key = task["task_key"]
            cur = next(s for s, i in sid.items() if i == api("GET", f"/tasks/{key}", pm)["status_id"])
            if cur == "已完成":
                continue
            at = tokens[assignee]
            move(at, key, sid["建设实施"], LANE_MAIN)
            h = ensure_handover(at, key)
            fill_handover_section(at, h, "交付内容", delivery)
            if not handover_flag(at, key, "delivery_filled"):
                warn(f"{key} 交付内容未被识别为已填,请检查交接单模板小节名")
            move(at, key, sid["验收评审"], LANE_MAIN)
            fill_handover_section(pm, ensure_handover(pm, key), "评审结果", review)
            move(pm, key, sid["已完成"], LANE_MAIN, actual_hours=act, note=f"{title} 完工登记")
            ok(f"{key} {title} → 已完成(里程碑 初验通过 {list(done_tasks).index(slug) + 1}/5)")

        step("6/9 初验评审会(停驻验收评审,现场评)+ 整改复测(被拦演示)")
        at_doc = tokens["gov_doc"]
        move(at_doc, kickoff_key, sid["建设实施"], LANE_MAIN)
        h = ensure_handover(at_doc, kickoff_key)
        fill_handover_section(at_doc, h, "交付内容",
                              "初验报告(送审稿)已编制:四项建设任务交付物齐套(竣工资料 / 试运行报告 / 检测记录见附件清单),"
                              "初验意见均为「通过」;评审会 10-28 14:00 三楼会议室,专家组名单与议程已发三方;"
                              "3 项初验发现问题已开整改通知单并转入整改复测任务。")
        if not handover_flag(at_doc, kickoff_key, "delivery_filled"):
            warn(f"{kickoff_key} 交付内容未被识别为已填,请检查交接单模板小节名")
        move(at_doc, kickoff_key, sid["验收评审"], LANE_MAIN)
        ok(f"{kickoff_key} 初验评审会 停驻「验收评审」(评审结果留空,demo 现场评 → 里程碑 5/5)")

        # 整改复测: 停在整改复测列,4 个整改子任务未启动 —— demo 现场拖进验收评审会被拦
        rectify_parent, _ = ensure_task(tokens["gov_test"], "rectify-verify", {
            "title": "初验整改项复测与销项",
            "description": "初验评审发现的 4 项问题整改复测总控:整改通知单 → 承建方整改 → 监理见证 → 复测销项。"
                           "子任务尚未启动——现场演示把它拖进「验收评审」会被阶段门拦截(对评审人同样生效)。",
            "priority": "urgent", "task_type": "feature",
            "assignee_id": user_ids["gov_test"], "reviewer_id": user_ids["gov_pm"],
            "milestone_id": milestones["终验申请"],
            "due_at": "2026-11-18T09:00:00Z", "period_ids": rectify,
        })
        rectify_key = rectify_parent["task_key"]
        move(tokens["gov_test"], rectify_key, sid["整改复测"],
             [sid["待启动"], sid["建设实施"], sid["联调测试"], sid["整改复测"]])
        rectify_subs = []
        for slug, title, who in [
                ("blindspot", "监控盲区补点(北门卸货区/B3 车库)", "gov_dev"),
                ("ups-drill", "机房 UPS 带载切换演练", "gov_dev"),
                ("a11y-fix", "门户无障碍改造复测(3 项)", "gov_test"),
                ("cutover-drill", "网络割接回退演练复核", "gov_test")]:
            sub, _c = ensure_subtask(tokens[who], rectify_key, slug, {
                "title": title, "priority": "high", "task_type": "feature",
                "assignee_id": user_ids[who], "reviewer_id": user_ids["gov_pm"],
            })
            rectify_subs.append(sub)
            if _c:
                ok(f"整改子任务 {sub['task_key']} {title}")
        ok(f"{rectify_key} 整改复测 停驻「整改复测」列(4 个整改项未启动)")

        # —— 预期拦截: 评审人 pm 在整改项未完工时把复测任务拖进验收评审,被阶段门拦下(留 blocked 审计)。
        # 仅叙事未展开时尝试(重跑时前提不变——复测任务永停在整改复测,故每次重跑都会再留一条 blocked,属预期)。
        rectify_now = api("GET", f"/tasks/{rectify_key}", pm)
        if rectify_now["status_id"] != sid["验收评审"]:
            try:
                api("POST", f"/tasks/{rectify_key}/transition", pm,
                    {"status_id": sid["验收评审"], "expected_updated_at": rectify_now["updated_at"]})
                warn("pm 提前转评审未被拦截!子任务门槛疑似未生效")
            except ApiError as e:
                ok(f"预期拦截 ✓ pm 提前转评审被拒: {e.message}")

        step("7/9 viewer 越权演示(监理慎独: 能看全项目,建任务/转任务一律 403)")
        sup = tokens["gov_sup"]
        readable = as_list(api("GET", f"/projects/{PROJECT_KEY}/tasks", sup))
        ok(f"viewer 可读 ✓ 慎独(监理)能看到 {len(readable)} 个任务(只读视角)")
        try:
            api("POST", f"/projects/{PROJECT_KEY}/tasks", sup, {
                "title": "监理旁站记录(越权写入测试)", "priority": "low", "task_type": "chore",
                "assignee_id": user_ids["gov_sup"], "period_ids": rectify,
            })
            warn("viewer 建任务未被拦截!写权限校验疑似失效")
        except ApiError as e:
            if e.status == 403:
                ok(f"预期拦截 ✓ viewer 建任务被拒(403): {e.message}")
            else:
                raise
        todo_probe = next((t for t in readable if t.get("status_id") == sid["待启动"]), None)
        if todo_probe:
            try:
                api("POST", f"/tasks/{todo_probe['task_key']}/transition", sup,
                    {"status_id": sid["建设实施"], "expected_updated_at": todo_probe["updated_at"]})
                warn("viewer 转任务未被拦截!流转矩阵 viewer 权限疑似失效")
            except ApiError as e:
                if e.status == 403:
                    ok(f"预期拦截 ✓ viewer 转任务被拒(403): {e.message}")
                else:
                    raise

        step("8/9 在制任务(建设实施/联调测试/整改复测 ×4)+ 待启动 ×4 + 依赖/删除恢复/评论/工时")
        active_plan = [
            ("cloud-expand", "政务云资源扩容", "feature", "medium", "gov_dev", "8", "2026-11-10", "建设实施", rectify,
             "按终验容量规划扩容:计算 40 vCPU、存储 8TB、带宽升配;与市政务云资源池走变更流程,附容量测算表。"),
            ("exchange-api", "数据交换平台接口联调", "feature", "high", "gov_test", "10", "2026-11-13", "联调测试", rectify,
             "与市大数据局数据交换平台 6 类接口联调:目录订阅、数据推送、质量对账;联调记录作为终验附件。"),
            ("djcp-rectify", "网络安全等保二级测评整改", "feature", "urgent", "gov_dev", "12", "2026-11-17", "整改复测", rectify,
             "等保二级测评发现的 5 项中危问题整改:双因子认证、日志留存 180 天、边界访问控制策略收紧;整改报告送测评机构复核。"),
            ("archive", "项目档案汇编", "docs", "medium", "gov_doc", "10", "2026-11-19", "建设实施", final,
             "按《星洲市信息化项目档案管理办法》汇编:立项/合同/设计/施工/检测/初验六大卷,电子化归档双套制;档案移交清单同步编制。"),
        ]
        active_tasks = {}
        for slug, title, ttype, prio, assignee, est, due, stage, period, desc in active_plan:
            task, created = ensure_task(tokens[assignee], slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids["gov_pm"],
                "estimated_hours": est, "due_at": due + "T09:00:00Z", "period_ids": period,
            })
            active_tasks[slug] = (task, created)
            move(tokens[assignee], task["task_key"], sid[stage],
                 [sid["待启动"], sid["建设实施"], sid["联调测试"], sid["整改复测"]])
            if created:
                ok(f"任务 {task['task_key']} {title} → {stage}")

        todo_plan = [
            ("final-apply", "终验申请材料编制", "docs", "high", "gov_doc", "2026-12-08",
             "终验申请报告 + 建设总结 + 财务决算说明 + 用户使用报告四件套;走管委会内部会签后报市大数据局。"),
            ("third-party", "第三方测评报告归档", "chore", "medium", "gov_doc", "2026-12-10",
             "软件测评、等保测评、机房检测三份第三方报告原件归档,扫描件挂项目 wiki;归档回执入档案卷。"),
            ("handover-train", "运维移交与培训", "feature", "medium", "gov_dev", "2026-12-15",
             "向管委会信息中心运维组移交:系统架构/账号权限/应急预案三场培训,签到表与培训材料归档。"),
            ("warranty", "质保期服务协议签署", "docs", "low", "gov_doc", "2026-12-18",
             "三年质保服务协议:SLA(7×24 响应,P1 两小时到场)、备品备件清单、巡检计划;法务会签后双方盖章。"),
        ]
        todo_tasks = {}
        for slug, title, ttype, prio, assignee, due, desc in todo_plan:
            task, created = ensure_task(tokens[assignee], slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids["gov_pm"],
                "due_at": due + "T09:00:00Z", "period_ids": final,
            })
            todo_tasks[slug] = task
            if created:
                ok(f"任务 {task['task_key']} {title} → 待启动(终验移交期)")

        # 依赖: 整改复测 ← 初验评审会(初验未过,整改不能销项——阻塞中);档案汇编 ← 综合布线(已满足)
        ensure_dependency(pm, rectify_key, kickoff_key)
        ensure_dependency(pm, active_tasks["archive"][0]["task_key"],
                          done_tasks["cabling"][0]["task_key"])
        ok("依赖: 整改复测←初验评审会(阻塞中) / 档案汇编←综合布线(已满足)")

        # 删除 → 恢复叙事(仅本轮新建时重演,保证重跑幂等)
        log_task, log_fresh = ensure_task(tokens["gov_doc"], "old-outline", {
            "title": "旧版验收大纲材料归档", "description": "立项初期编制的验收大纲(征求意见稿),已被 9 月修订版取代,误删后需恢复存档备查。",
            "priority": "low", "task_type": "docs",
            "assignee_id": user_ids["gov_doc"], "reviewer_id": user_ids["gov_pm"],
            "period_ids": prep,
        })
        if log_fresh:
            api("POST", f"/tasks/{log_task['task_key']}/delete", tokens["gov_doc"],
                {"reason": "以为已被修订版取代,误操作删除"})
            api("POST", f"/tasks/{log_task['task_key']}/restore", pm)
            ok(f"{log_task['task_key']} 旧版验收大纲: 温雅误删 → 包正言恢复")

        # 评论与手动工时(仅任务本轮新建时写,避免重跑重复)
        comment_plan = [
            (kickoff_key, "gov_pm", kickoff_fresh,
             "评审会专家已确认:市大数据局高工 1 人、信息化协会专家 2 人。初验报告送审稿请今天下班前发三方预审,有意见会上一次过。"),
            (rectify_key, "gov_sup", _c,
             "监理意见:4 项整改均须现场见证,UPS 带载切换演练提前 48 小时通知我方到场;整改影像资料按通知单编号归档。"),
            (active_tasks["djcp-rectify"][0]["task_key"], "gov_pm", active_tasks["djcp-rectify"][1],
             "等保整改是终验前置条件,优先级提到最高;测评机构复核窗口 11-20 前只有两次,务必卡住。"),
        ]
        if log_fresh:
            comment_plan.append((log_task["task_key"], "gov_pm", True,
                                 "任务已恢复。归档类材料请走关闭流程归档,不要直接删除——档案管理有留痕要求。"))
        for key, who, fresh, body in comment_plan:
            if fresh:
                api("POST", f"/tasks/{key}/comments", tokens[who], {"body": body})

        worklog_plan = [
            ("cloud-expand", "gov_dev", "2026-10-13", "4", "容量测算表编制,与政务云资源池变更窗口对齐"),
            ("exchange-api", "gov_test", "2026-10-14", "5", "目录订阅接口联调:3 个接口通过,2 个对账字段待确认"),
            ("archive", "gov_doc", "2026-10-14", "3", "档案卷目录骨架搭建,立项卷与合同卷归集完毕"),
        ]
        for slug, who, day, hours, desc in worklog_plan:
            task, fresh = active_tasks[slug]
            if fresh:
                api("POST", "/work-logs", tokens[who], {
                    "task_key": task["task_key"], "work_date": day,
                    "hours": hours, "description": desc,
                })
        ok("评论 ×4 + 手动工时 ×3")

        step("9/9 项目文档(wiki ×4,正文引用真实任务编号)")
        k = {slug: t["task_key"] for slug, (t, _c) in done_tasks.items()}
        k.update({slug: t["task_key"] for slug, (t, _c) in active_tasks.items()})
        k.update({slug: t["task_key"] for slug, t in todo_tasks.items()})
        k["kickoff"] = kickoff_key
        k["rectify"] = rectify_key
        sub_keys = {slug: s["task_key"] for slug, s in
                    zip(["blindspot", "ups-drill", "a11y-fix", "cutover-drill"], rectify_subs)}

        ensure_wiki(pm, pid, "项目验收大纲", f"""# 星洲市智慧园区信息化平台 · 项目验收大纲

    ## 验收阶段与系统承载

    | 阶段 | 系统看板列 | 周期 | 里程碑 |
    | --- | --- | --- | --- |
    | 初验 | 验收评审 | 初验准备期(10-12 ~ 10-30) | 初验通过(11-20) |
    | 整改复测 | 整改复测 | 整改复测期(11-02 ~ 11-20) | —— |
    | 终验 | 验收评审 | 终验移交期(11-23 ~ 12-31) | 终验申请(12-18) |
    | 档案移交 | 已完成 | 终验移交期 | 档案移交(12-31) |

    ## 三方职责

    - **建设方**(管委会信息中心 · 包正言):验收组织与评审结论,项目 manager;
    - **承建方**(星洲集成 · 雷震宇/秦霜):建设实施与整改,任务负责人;
    - **监理方**(正衡监理 · 慎独):全程见证,**viewer 只读**——能看全部任务与文档,不能建/改/转任务,越权操作系统自动拦截(403)。

    ## 初验范围(对应「初验通过」里程碑,共 5 项)

    - {k['cabling']} 综合布线及网络建设 ✓ / {k['security-iot']} 安防监控平台 ✓
    - {k['datacenter']} 数据中心机房 ✓ / {k['portal']} 一网通办门户 ✓
    - {k['kickoff']} 初验评审会组织与初验报告(验收评审中)

    ## 验收纪律

    1. 进「验收评审」必须填交接单「交付内容」(=交付清单),出评审必须填「评审结果」(=验收意见);
    2. 整改未销项不得进入下一次评审 —— 子任务门槛系统强制,无豁免({k['rectify']} 为当前实例);
    3. 全部验收记录留痕可查:交接单即验收单,审计日志即见证记录。
    """)

        ensure_wiki(pm, pid, "初验报告(送审稿摘要)", f"""# 初验报告(送审稿摘要)

    > 正式稿见 {k['kickoff']} 交接单附件;本页为送审稿摘要,供评审会预审。

    ## 建设任务初验结论(4/4 通过)

    | 任务 | 承建方负责人 | 建设方评审人 | 初验意见 |
    | --- | --- | --- | --- |
    | {k['cabling']} 综合布线 | 雷震宇 | 包正言 | 通过 |
    | {k['security-iot']} 安防监控 | 雷震宇 | 包正言 | 通过(附 2 项盲区整改) |
    | {k['datacenter']} 机房建设 | 雷震宇 | 包正言 | 通过(附 UPS 演练整改) |
    | {k['portal']} 门户试运行 | 秦霜 | 包正言 | 通过(附无障碍整改) |

    ## 初验发现问题(已开整改通知单,转 {k['rectify']} 复测)

    - {sub_keys['blindspot']}:北门卸货区、B3 车库拐角 2 处盲区,限期补点;
    - {sub_keys['ups-drill']}:UPS 带载切换未演练,监理见证补做;
    - {sub_keys['a11y-fix']}:门户无障碍 3 项(对比度/键盘导航)未达标;
    - {sub_keys['cutover-drill']}:网络割接回退预案复核演练。

    ## 评审会议程(10-28 14:00)

    1. 承建方汇报建设情况(30 分钟);2. 专家组质询(40 分钟);
    3. 分组查验资料与现场(60 分钟);4. 评议并形成初验结论(30 分钟)。
    """)

        ensure_wiki(pm, pid, "整改通知单汇总", f"""# 整改通知单汇总(初验批次)

    所有整改项由 {k['rectify']} 总控,销项规则:承建方整改 → 监理见证 → 建设方复测确认 → 子任务完工。
    **4 项全部销项前,{k['rectify']} 不得进入「验收评审」(系统阶段门强制)。**

    | 通知单号 | 整改子任务 | 责任方 | 期限 | 见证 |
    | --- | --- | --- | --- | --- |
    | ZG-2026-011 | {sub_keys['blindspot']} | 雷震宇 | 11-13 | 慎独 |
    | ZG-2026-012 | {sub_keys['ups-drill']} | 雷震宇 | 11-14 | 慎独(提前 48h 通知到场) |
    | ZG-2026-013 | {sub_keys['a11y-fix']} | 秦霜 | 11-17 | 慎独 |
    | ZG-2026-014 | {sub_keys['cutover-drill']} | 秦霜 | 11-18 | 慎独 |

    ## 关联整改(等保测评批次)

    - {k['djcp-rectify']}:等保二级测评 5 项中危问题,**终验前置条件**,11-20 前送测评机构复核。
    """)

        ensure_wiki(pm, pid, "项目档案目录", f"""# 项目档案目录(按市档案管理办法六卷制)

    汇编任务:{k['archive']}(温雅负责,终验移交期);移交里程碑:档案移交(12-31)。

    ## 卷目与对应系统留痕

    | 卷 | 内容 | 系统内出处 |
    | --- | --- | --- |
    | 一·立项卷 | 立项批复/可研/初设 | ——(前置,纸质) |
    | 二·合同卷 | 总包合同/补充协议/质保协议 | {k['warranty']}(质保协议,待签) |
    | 三·设计卷 | 深化设计/变更 | ——(竣工图纸见各建设任务交接单) |
    | 四·施工卷 | 实施记录/割接记录 | {k['cabling']}、{k['datacenter']} 交接单 |
    | 五·检测卷 | 链路测试/软件测评/等保 | {k['security-iot']}、{k['third-party']}(待归档) |
    | 六·验收卷 | 初验报告/整改/终验材料 | {k['kickoff']}、{k['rectify']}、{k['final-apply']}(待编制) |

    ## 归档纪律

    - 双套制:纸质原件 + 电子扫描件,扫描件挂本 wiki 空间;
    - 归档类任务走关闭流程,**禁止直接删除**(误删案例:{k.get('old-outline', 'GOV-?')},已恢复并留痕);
    - 运维移交培训材料随档案一并移交:{k['handover-train']}。
    """)
        ok("wiki ×4 就绪")

        # ---------------- 汇总 ----------------
        step("seed 完成 —— 演示数据总览")
        tasks = as_list(api("GET", f"/projects/{PROJECT_KEY}/tasks", pm))
        buckets = {}
        for t in tasks:
            name = next((n for n, i in sid.items() if i == t["status_id"]), "?")
            buckets[name] = buckets.get(name, 0) + 1
        for name, _cat in STATUS_PLAN:
            print(f"    {name}: {buckets.get(name, 0)} 个任务")
        ms = {m["name"]: m for m in as_list(api("GET", f"/projects/{PROJECT_KEY}/milestones", pm))}
        first_ms = ms.get("初验通过", {})
        print(f"    里程碑 初验通过: {'已达成 ✓' if first_ms.get('is_reached') else '未达成(4/5,现场评完即达成)'} "
              f"({first_ms.get('task_done', '?')}/{first_ms.get('task_total', '?')})")

        print(f"""
    ==> 演示路线
        1. 三方协同: 建设方(包正言 manager)/承建方(雷震宇·秦霜)/监理方(慎独 viewer),一项目三组织
        2. 看板六列: 待启动 → 建设实施 → 联调测试 → 整改复测 → 验收评审 → 已完成(验收全流程)
        3. {kickoff_key}「初验评审会」: 验收评审中 + 交接单=初验报告(评审结果留空 → 现场评,
           评完「初验通过」里程碑 4/5 → 5/5 自动达成)
        4. {rectify_key}「整改复测」: 现场拖进「验收评审」→ 子任务门槛拦截(审计留 blocked)
        5. viewer 越权: gov_sup 登录能看全项目,建任务/拖任务一律 403(本脚本已实测两条)
        6. 跨方验收: 4 个建设任务交接单(交付清单→建设方评审意见)全链路;依赖: 整改←初验会(阻塞中)

    ==> 演示账号(密码统一 {DEMO_PASSWORD})
        gov_pm 包正言(建设方·manager)  gov_dev 雷震宇(承建方)  gov_test 秦霜(承建方)
        gov_doc 温雅(建设方·文档)      gov_sup 慎独(监理·viewer 只读)
    """)
    _scene_main()


# ---- 场景 fin（原样取自 seed_fin_demo.py） ----
def run_fin():
    activate("fin")

    def ensure_project(pm_token, dept_ids):
        try:
            return api("GET", f"/projects/{PROJECT_KEY}", pm_token)
        except ApiError as e:
            if e.status != 404:
                raise
        proj = api("POST", "/projects", pm_token, {
            "project_key": PROJECT_KEY,
            "name": PROJECT_NAME,
            "description": "恒信银行核心账务系统变更管理:CAB 评审流 + 上线窗口管控 + 紧急变更通道。"
                           "演示流转规则、交接单评审、窗口=周期、回滚预案联动与全程审计留痕。",
            "primary_department_id": dept_ids["FIN"],
        })
        ok(f"项目 {PROJECT_KEY}({PROJECT_NAME})")
        return proj

    def ensure_task(token, slug, payload):
        """按 client_request_id 幂等建任务;撞 409 说明已建过,取回已有任务。"""
        payload = dict(payload)
        payload["client_request_id"] = f"chg-seed-{slug}"
        try:
            return api("POST", f"/projects/{PROJECT_KEY}/tasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_subtask(token, parent_key, slug, payload):
        payload = dict(payload)
        payload["client_request_id"] = f"chg-seed-{slug}"
        try:
            return api("POST", f"/tasks/{parent_key}/subtasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_statuses(pm_token):
        """默认 4 列(待处理/进行中/评审中/已完成) → 重命名 + 新增两列 active + 排序成六列。"""
        def fetch():
            return as_list(api("GET", f"/projects/{PROJECT_KEY}/statuses", pm_token))

        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}

        # 1) 默认列重命名(按 category 找,重复执行时按名字已命中)
        rename_map = {"todo": "变更申请", "review": "CAB 评审", "done": "已关闭"}
        for cat, wanted in rename_map.items():
            if wanted in by_name:
                continue
            cand = next((s for s in statuses if s["category"] == cat), None)
            if cand:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{cand['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": cand["updated_at"]})
                ok(f"状态列 「{cand['name']}」→「{wanted}」")

        # 2) active 三列: 默认「进行中」改名「影响评估」,再补「实施准备」「窗口实施」
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        for wanted in ("影响评估", "实施准备", "窗口实施"):
            if wanted in by_name:
                continue
            legacy = by_name.pop("进行中", None)
            if legacy:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{legacy['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": legacy["updated_at"]})
                ok(f"状态列 「进行中」→「{wanted}」")
            else:
                api("POST", f"/projects/{PROJECT_KEY}/statuses", pm_token,
                    {"name": wanted, "category": "active"})
                ok(f"状态列 新增「{wanted}」")

        # 3) 排序(必须含全部状态 id)
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        order = [by_name[name]["id"] for name, _cat in STATUS_PLAN if name in by_name]
        extras = [s["id"] for s in statuses if s["name"] not in dict(STATUS_PLAN)]
        api("PATCH", f"/projects/{PROJECT_KEY}/statuses/order", pm_token,
            {"status_ids": order + extras})
        return {name: by_name[name]["id"] for name, _cat in STATUS_PLAN}

    def apply_matrix(pm_token, project_id):
        """阶段门三件套: 评审必交接单 + 子任务未完禁转阶段 + member/assignee 不能完工
        (manager 与任务评审人自动全放行,兜底 block)。"""
        api("PUT", f"/projects/{project_id}/transition-rules/matrix", pm_token, {
            "role_to_categories": {
                "member": ["todo", "active", "review"],
                "viewer": [],
            },
            "relation_to_categories": {
                "assignee": ["todo", "active", "review"],
                "reporter": ["todo"],
            },
            "require_handover_on_review": True,
            "allow_incomplete_subtasks": False,
        })
        ok("流转矩阵: 评审必交接单 / 子任务门槛 / 仅 manager·reviewer 可完工")

    def _scene_main():
        print(f"==> FIN demo seed 开始  API={API_BASE}  admin={ADMIN_ACCOUNT}")
        if not ADMIN_PASSWORD:
            print("✗ 未找到管理员密码: 请设 ADMIN_PASSWORD 环境变量,或在脚本同目录 .env 里配置。")
            sys.exit(1)

        admin_token = login_usable(ADMIN_ACCOUNT, ADMIN_PASSWORD)
        ok(f"管理员 {ADMIN_ACCOUNT} 登录")

        step("1/8 组织架构(金融科技部 + 5 个部门)")
        dept_ids = ensure_departments(admin_token)

        step("2/8 演示账号(6 个,统一密码 " + DEMO_PASSWORD + ")")
        user_ids = ensure_users(admin_token, dept_ids)

        tokens = {account: login_usable(account, DEMO_PASSWORD) for account, _n, _d, _r in USERS}
        pm = tokens["chg_pm"]

        step("3/8 项目 + 成员 + 六列看板 + 阶段门矩阵")
        proj = ensure_project(pm, dept_ids)
        pid = proj["id"]
        ensure_members(pm, user_ids)
        sid = ensure_statuses(pm)  # 状态名 → id
        apply_matrix(pm, pid)
        milestones = ensure_milestones(pm, user_ids["chg_pm"])
        periods = ensure_periods(pm)

        LANE_MAIN = [sid["变更申请"], sid["影响评估"], sid["CAB 评审"], sid["已关闭"]]
        LANE_SUB = [sid["变更申请"], sid["影响评估"], sid["已关闭"]]
        window_ids = [periods["10 月变更窗口"]]

        step("4/8 V9.2 版本上线里程碑任务 ×4(先全部建好,避免里程碑被提前自动达成)")
        done_plan = [
            ("cert-rotate", "TLS 证书轮换变更", "chore", "high", "chg_infra", "chg_pm",
             "8", "8", "2026-10-21",
             "互联网区与手机银行域名证书 11 月到期,轮换为新 CA 签发证书:变更窗口内灰度切换负载均衡证书组,回退方案为原证书组保留 7 天。",
             "证书组已按窗口计划完成灰度切换:两台 F5 先后切入新证书,业务探针全程无告警;旧证书组保留至 10-28,回退命令与验证脚本附实施手册。",
             "评审通过。切换过程零告警,旧证书组到期后按计划吊销,台账同步更新。"),
            ("report-fix", "监管报表口径修正(1104 报表)", "feature", "high", "chg_dev", "chg_pm",
             "12", "13", "2026-10-23",
             "按监管最新口径修正 1104 报表 G01 表同业科目取数逻辑:涉及汇总作业 2 支,需业务部门会签确认口径后窗口内上线。",
             "取数逻辑已按会签口径修正并通过并行比对:新旧口径并行跑批 3 天,差异项全部为预期调整;业务运营部出具口径确认单。",
             "评审通过。并行比对证据归档,口径确认单随交接单一并存档备查。"),
            ("idx-optimize", "核心库慢查询索引优化", "improvement", "medium", "chg_infra", "chg_pm",
             "10", "9", "2026-10-26",
             "日终批量超窗口预警:账户交易明细表新增复合索引,执行计划评审后窗口内在线建索引,评估锁表风险与回退方案。",
             "索引已在窗口内在线创建完成:日终批量耗时从 47 分钟回落至 31 分钟,执行计划全命中;观察期 3 天无慢查询新增。",
             "评审通过。批量窗口裕量恢复,纳入基线监控;执行计划截图与 AWR 报告归档。"),
            ("batch-param", "批量作业窗口参数调整", "chore", "medium", "chg_ops", "chg_pm",
             "6", "6", "2026-10-27",
             "结息日批量链路重排:调整 6 支作业的并发度与启动依赖,缩短关键路径;参数变更经 CAB 预审后窗口内生效。",
             "参数已按预审方案调整:关键路径缩短 22 分钟,结息日试跑全部按时完成;调度配置版本号 v2026.10 已基线化。",
             "评审通过。调度配置基线入库,下月窗口沿用此版本。"),
        ]
        done_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, _act, due, desc, _d, _r in done_plan:
            task, created = ensure_task(pm, slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "milestone_id": milestones["V9.2 月度版本上线"], "estimated_hours": est,
                "due_at": due + "T09:00:00Z", "period_ids": window_ids,
            })
            done_tasks[slug] = (task, created)
            if created:
                ok(f"任务 {task['task_key']} {title}")

        # 反洗钱父任务必须先建好并关联周期 —— 它是永不完工的叙事主线,
        # 后续子任务挂在它下面;周期内任务全完工时负责人只会收到「建议关闭」通知,周期本身不会自动关闭。
        aml_parent, aml_fresh = ensure_task(pm, "aml-online", {
            "title": "反洗钱名单接口改造上线",
            "description": "监管要求的名单筛查接口改造:对接新版名单库,交易实时筛查 + 批量回溯。"
                           "CAB 阶段门:子任务(开发/联调/回滚预案/实施手册)全部完成后方可进入评审。",
            "priority": "urgent", "task_type": "feature",
            "assignee_id": user_ids["chg_dev"], "reviewer_id": user_ids["chg_sec"],
            "milestone_id": milestones["反洗钱名单接口改造投产"],
            "due_at": "2026-10-30T09:00:00Z", "period_ids": window_ids,
        })
        aml_key = aml_parent["task_key"]

        step("5/8 完整评审周期 ×4(交接单 → 进评审 → 评审结论 → 关闭落工时)")
        for slug, title, _tt, _pr, assignee, _rev, _est, act, _due, _desc, delivery, review in done_plan:
            task, _fresh = done_tasks[slug]
            key = task["task_key"]
            cur = next(s for s, i in sid.items() if i == api("GET", f"/tasks/{key}", pm)["status_id"])
            if cur == "已关闭":
                continue
            at = tokens[assignee]
            move(at, key, sid["影响评估"], LANE_MAIN)
            h = ensure_handover(at, key)
            fill_handover_section(at, h, "交付内容", delivery)
            if not handover_flag(at, key, "delivery_filled"):
                warn(f"{key} 交付内容未被识别为已填,请检查交接单模板小节名")
            move(at, key, sid["CAB 评审"], LANE_MAIN)
            fill_handover_section(pm, ensure_handover(pm, key), "评审结果", review)
            move(pm, key, sid["已关闭"], LANE_MAIN, actual_hours=act, note=f"{title} 完工登记")
            ok(f"{key} {title} → 已关闭(里程碑 V9.2 月度版本上线 {list(done_tasks).index(slug) + 1}/4)")

        step("6/8 反洗钱上线(阶段门叙事: 拦截 → 子任务完工 → 交接单 → 停驻评审)")
        move(tokens["chg_dev"], aml_key, sid["影响评估"], LANE_MAIN)

        sub_plan = [
            ("api-dev", "名单筛查接口开发与单元测试",
             "对接新版名单库:实时筛查接口(同步)与批量回溯接口(异步)开发,单元测试覆盖率 ≥80%。", "8"),
            ("joint-test", "与核心账务联调测试",
             "联调核心账务交易链路:筛查耗时对交易 RT 影响 ≤5ms,超时熔断策略验证。", "6"),
            ("rollback-review", "回滚预案评审(SecOps 会签)",
             "回滚预案:RTO ≤15 分钟,一键切回原名单库;预案经信息安全部与运维会签。", "2"),
            ("runbook", "窗口实施手册与验证脚本",
             "实施手册:发布步骤、验证脚本(筛查命中率抽测、熔断演练)、值守安排与升级路径。", "3"),
        ]
        aml_subs = {}
        for slug, title, desc, act in sub_plan:
            sub, c = ensure_subtask(tokens["chg_dev"], aml_key, slug, {
                "title": title, "description": desc, "priority": "high", "task_type": "feature",
                "assignee_id": user_ids["chg_dev"], "reviewer_id": user_ids["chg_pm"],
            })
            aml_subs[slug] = (sub, act)
            if c:
                ok(f"子任务 {sub['task_key']} {title}")

        # —— 预期拦截: 评审人 sec 在子任务未完工时把父任务拖进评审,被阶段门拦下(留 blocked 审计)。
        # 仅叙事未展开时尝试(重跑时子任务已完工、父任务已在评审列,拦截前提不成立,直接跳过)。
        aml_now = api("GET", f"/tasks/{aml_key}", pm)
        subs_open = any(api("GET", f"/tasks/{s['task_key']}", pm)["status_id"] != sid["已关闭"]
                        for s, _a in aml_subs.values())
        if aml_now["status_id"] != sid["CAB 评审"] and subs_open:
            try:
                api("POST", f"/tasks/{aml_key}/transition", tokens["chg_sec"],
                    {"status_id": sid["CAB 评审"], "expected_updated_at": aml_now["updated_at"]})
                warn("sec 提前转评审未被拦截!子任务门槛疑似未生效")
            except ApiError as e:
                ok(f"预期拦截 ✓ sec 提前转评审被拒: {e.message}")

        for slug, (sub, act) in aml_subs.items():
            key = sub["task_key"]
            move(tokens["chg_dev"], key, sid["影响评估"], LANE_SUB)
            move(pm, key, sid["已关闭"], LANE_SUB, actual_hours=act, note=f"{sub['title']} 完成")
        ok("4 个上线子任务全部完工(触发父任务就绪通知)")

        h = ensure_handover(pm, aml_key)
        fill_handover_section(pm, h, "交付内容",
                              "反洗钱名单接口改造四项子任务完成:接口开发 / 联调测试 / 回滚预案(SecOps 会签)/ 窗口实施手册。"
                              "联调实测筛查耗时 3.2ms,熔断演练 2 次通过;回滚 RTO 实测 11 分钟。提请 CAB 评审排入本窗口。")
        move(pm, aml_key, sid["CAB 评审"], LANE_MAIN)
        ok(f"{aml_key} 反洗钱上线 停驻「CAB 评审」(评审结果留空,demo 现场评)")

        # 紧急变更: 停在实施准备列,子任务未启动 —— demo 现场拖进评审会被拦
        hot_parent, _ = ensure_task(tokens["chg_ops"], "hotfix-recon", {
            "title": "紧急变更:对账延迟热修复",
            "description": "对账文件生成延迟超 40 分钟,业务运营部报障。紧急变更通道:电话 CAB 预审先行,"
                           "手续后补。子任务尚未启动——现场演示把它拖进「CAB 评审」会被阶段门拦截。",
            "priority": "urgent", "task_type": "bug",
            "assignee_id": user_ids["chg_ops"], "reviewer_id": user_ids["chg_pm"],
            "due_at": "2026-10-22T09:00:00Z", "period_ids": window_ids,
        })
        hot_key = hot_parent["task_key"]
        move(tokens["chg_ops"], hot_key, sid["实施准备"],
             [sid["变更申请"], sid["影响评估"], sid["实施准备"]])
        for slug, title in [("impact-check", "影响面分析与报备"),
                            ("patch-dev", "热修复补丁开发"),
                            ("patch-verify", "测试环境验证"),
                            ("night-apply", "夜间窗口实施")]:
            ensure_subtask(tokens["chg_ops"], hot_key, slug, {
                "title": title, "priority": "high", "task_type": "bug",
                "assignee_id": user_ids["chg_ops"], "reviewer_id": user_ids["chg_pm"],
            })
        ok(f"{hot_key} 紧急变更 停驻「实施准备」列(4 个子任务未启动)")

        step("7/8 在制任务(影响评估列 ×6)+ 变更申请 ×7 + 依赖/删除恢复/评论/工时")
        active_plan = [
            ("cmdb-sync", "CMDB 配置项核对与基线刷新", "chore", "high", "chg_infra", "chg_pm", "10", "2026-10-28",
             "变更前置动作:核对核心账务相关配置项(主机/实例/中间件/负载均衡)与 CMDB 一致性,漂移项先纠偏再评变更。"),
            ("monitor-tune", "变更后监控告警阈值复核", "improvement", "medium", "chg_ops", "chg_sec", "8", "2026-10-29",
             "V9.2 上线后监控复盘:交易 RT、批量耗时、名单筛查命中率三类指标阈值复核与误报清理。"),
            ("drill-plan", "灾备切换演练方案(年终保障)", "feature", "high", "chg_infra", "chg_pm", "16", "2026-11-06",
             "年终结算保障动作:同城双活切换演练方案,含演练窗口、验证清单与业务通告模板;排在反洗钱投产后执行。"),
            ("sec-baseline", "安全基线核查(等保 2.0 三级)", "feature", "high", "chg_sec", "chg_pm", "12", "2026-10-30",
             "按等保 2.0 三级要求核查核心账务服务器安全基线:口令策略、审计开关、最小化服务;不合规项建整改单。"),
            ("biz-confirm", "业务影响面确认(对公结算)", "chore", "medium", "chg_biz", "chg_pm", "6", "2026-10-27",
             "报表口径修正的下游影响确认:对公结算条线访谈,确认口径调整对内部台账的影响范围并出确认单。"),
            ("change-calendar", "11 月变更日历编排与冲突检测", "chore", "medium", "chg_ops", "chg_pm", "4", "2026-10-31",
             "编排 11 月变更窗口日历:汇总各部门申报,检测时间冲突与资源冲突(同一中间件不得并行两条变更)。"),
        ]
        active_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, due, desc in active_plan:
            payload = {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "estimated_hours": est, "due_at": due + "T09:00:00Z",
                "period_ids": window_ids,
            }
            if slug == "drill-plan":
                payload["milestone_id"] = milestones["年终结算保障就绪"]
            task, created = ensure_task(tokens[assignee], slug, payload)
            active_tasks[slug] = (task, created)
            move(tokens[assignee], task["task_key"], sid["影响评估"],
                 [sid["变更申请"], sid["影响评估"]])
            if created:
                ok(f"任务 {task['task_key']} {title} → 影响评估")

        todo_plan = [
            ("freeze-rules", "年终冻结期管控细则", "docs", "high", "chg_pm", "chg_sec", "年终结算保障就绪", "2026-12-04",
             "冻结期(12-07 起)管控细则:原则上只接受紧急修复类变更,常规变更一律顺延;细则经 CAB 审议后发文。"),
            ("freeze-exception", "冻结期例外审批流程", "docs", "medium", "chg_biz", "chg_pm", None, "2026-11-20",
             "业务确需在冻结期实施变更的例外审批链:分管行长审批 + CAB 紧急会议 + 双人实施复核。"),
            ("window-2027", "2027 年变更窗口规划", "chore", "low", "chg_ops", "chg_pm", None, "2026-12-11",
             "按结息日、监管报送日、节假日排布 2027 全年变更窗口日历,避开年终与季末关键时点。"),
            ("kpi-review", "变更成功率月度复盘", "improvement", "medium", "chg_pm", "chg_sec", None, "2026-11-13",
             "10 月变更 KPI 复盘:成功率、回退率、紧急变更占比;输出改进项(预审清单模板化)。"),
            ("cab-renew", "CAB 委员换届与授权更新", "chore", "medium", "chg_pm", "chg_sec", None, "2026-11-27",
             "CAB 委员年度换届:提名、授权签字样本更新、评审权限在系统内同步调整。"),
            ("pipeline", "自动化发布流水线接入变更管控", "feature", "high", "chg_dev", "chg_pm", None, "2026-11-24",
             "CI/CD 流水线与变更系统对接:无变更单号的发布一律阻断,单号回写流水线留痕。"),
            ("audit-trail", "变更台账审计留痕自查", "chore", "medium", "chg_sec", "chg_pm", "年终结算保障就绪", "2026-12-08",
             "年终审计前自查:变更单、交接单、审批链、操作日志四者一致性抽查,缺口列整改清单。"),
        ]
        todo_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, ms, due, desc in todo_plan:
            payload = {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "due_at": due + "T09:00:00Z",
                # 项目存在开放周期时根任务必须关联周期: 12 月到期的挂年终冻结期,11 月的挂 11 月变更窗口
                "period_ids": [periods["年终冻结期"] if due >= "2026-12" else periods["11 月变更窗口"]],
            }
            if ms:
                payload["milestone_id"] = milestones[ms]
            task, created = ensure_task(tokens[assignee], slug, payload)
            todo_tasks[slug] = task
            if created:
                ok(f"任务 {task['task_key']} {title} → 变更申请")

        # 依赖: 业务影响确认 ← 报表口径修正(已满足);灾备演练 ← 反洗钱上线(未满足,阻塞展示)
        ensure_dependency(pm, active_tasks["biz-confirm"][0]["task_key"],
                          done_tasks["report-fix"][0]["task_key"])
        ensure_dependency(pm, active_tasks["drill-plan"][0]["task_key"], aml_key)
        ok("依赖: 业务影响确认←报表口径修正(已满足) / 灾备演练←反洗钱上线(阻塞中)")

        # 删除 → 恢复叙事(仅本轮新建时重演,保证重跑幂等)
        log_task, log_fresh = ensure_task(tokens["chg_ops"], "old-runbook", {
            "title": "旧版窗口实施手册(V9.1)", "description": "V9.1 窗口的实施手册草稿,发布步骤已随 V9.2 架构调整作废,误删后需恢复存档。",
            "priority": "low", "task_type": "docs",
            "assignee_id": user_ids["chg_ops"], "reviewer_id": user_ids["chg_pm"],
            "period_ids": window_ids,
        })
        if log_fresh:
            api("POST", f"/tasks/{log_task['task_key']}/delete", tokens["chg_ops"],
                {"reason": "手册版本作废,误操作删除"})
            api("POST", f"/tasks/{log_task['task_key']}/restore", pm)
            ok(f"{log_task['task_key']} 旧版实施手册: 戚云帆误删 → 罗守恒恢复")

        # 评论与手动工时(仅任务本轮新建时写,避免重跑重复)
        comment_plan = [
            (aml_key, "chg_sec", aml_fresh,
             "回滚预案 RTO 15 分钟必须写进实施手册,CAB 评审要看熔断演练记录;名单库切换当晚信息安全部值守。"),
            (active_tasks["drill-plan"][0]["task_key"], "chg_pm", active_tasks["drill-plan"][1],
             "演练排在反洗钱投产后的第一个无变更周末,业务通告模板先送业务运营部预审。"),
            (done_tasks["cert-rotate"][0]["task_key"], "chg_biz", done_tasks["cert-rotate"][1],
             "证书切换当晚手机银行、网银均无用户报障,业务侧确认无感知 ✓"),
        ]
        if log_fresh:
            comment_plan.append((log_task["task_key"], "chg_pm", True,
                                 "任务已恢复。变更类文档即使作废也请走归档流程,不要直接删除。"))
        for key, who, fresh, body in comment_plan:
            if fresh:
                api("POST", f"/tasks/{key}/comments", tokens[who], {"body": body})

        worklog_plan = [
            ("cmdb-sync", "chg_infra", "2026-10-13", "5", "配置项核对:中间件实例与负载均衡条目漂移 3 项已纠偏"),
            ("sec-baseline", "chg_sec", "2026-10-14", "6", "安全基线扫描,4 项不合规建整改单"),
            ("biz-confirm", "chg_biz", "2026-10-14", "3", "对公结算业务影响面访谈与确认单起草"),
        ]
        for slug, who, day, hours, desc in worklog_plan:
            task, fresh = active_tasks[slug]
            if fresh:
                api("POST", "/work-logs", tokens[who], {
                    "task_key": task["task_key"], "work_date": day,
                    "hours": hours, "description": desc,
                })
        ok("评论 ×3 + 手动工时 ×3")

        step("8/8 项目文档(wiki ×4,正文引用真实任务编号)")
        k = {slug: t["task_key"] for slug, (t, _c) in done_tasks.items()}
        k.update({slug: t["task_key"] for slug, (t, _c) in active_tasks.items()})
        k.update({slug: t["task_key"] for slug, t in todo_tasks.items()})
        k["aml"] = aml_key
        k["hot"] = hot_key
        sub_keys = {slug: s["task_key"] for slug, (s, _a) in aml_subs.items()}

        ensure_wiki(pm, pid, "变更管理流程与 CAB 章程", f"""# 变更管理流程与 CAB 章程

    恒信银行核心账务系统一切生产变更走本流程,系统内已配置对应阶段门规则。

    ## 变更分类

    | 类别 | 路径 | 审批 |
    | --- | --- | --- |
    | 常规变更 | 申请 → 影响评估 → 实施准备 → 窗口实施 → CAB 评审 | CAB 例会 |
    | 紧急变更 | 电话 CAB 预审 → 先实施后补手续 | 变更经理 + 值班行长 |
    | 标准变更 | 预审模板复用(如证书轮换 {k['cert-rotate']}) | 一次预审,N 次复用 |

    ## 阶段门规则(系统已配置)

    1. **进「CAB 评审」必须填交接单「交付内容」**,出评审必须填「评审结果」;
    2. **子任务未全部完工,父任务不允许进评审**(拖拽会被拦截并留审计记录,如 {k['aml']});
    3. 只有**变更经理或任务评审人**能关闭变更单,工时随关闭自动登记。

    ## CAB 构成

    变更经理(召集人)、应用运维、开发、信息安全、基础设施、业务运营各一名委员;评审结论记录在交接单「评审结果」小节,与变更单一并存档。
    """)

        ensure_wiki(pm, pid, "回滚预案模板", f"""# 回滚预案模板

    每条窗口实施的变更必须在进评审前完成回滚预案(示例: {sub_keys['rollback-review']})。

    ## 必备要素

    1. **回滚触发条件**:量化指标(交易成功率 < 99.9% 持续 5 分钟 / 批量超时 30 分钟);
    2. **回滚步骤**:命令级操作步骤,标注每步耗时,总 RTO 不超过 15 分钟;
    3. **验证脚本**:回滚后业务验证脚本(探针 + 抽测用例);
    4. **会签**:信息安全部 + 应用运维部双会签,演练记录附后。

    ## 与任务联动

    - 回滚预案评审 = 父变更单的子任务(如 {k['aml']} 下的 {sub_keys['rollback-review']});
    - 预案正文放本子任务描述或附件,评审时对照交接单「交付内容」逐项过;
    - 灾备级演练单独立项,见 {k['drill-plan']}。
    """)

        ensure_wiki(pm, pid, "上线窗口日历与年终冻结期", f"""# 上线窗口日历与年终冻结期

    ## 窗口安排(系统「周期」承载)

    | 窗口 | 时间 | 说明 |
    | --- | --- | --- |
    | 10 月变更窗口 | 10-19 ~ 11-08 | 当前开放,反洗钱改造({k['aml']})排入 |
    | 11 月变更窗口 | 11-09 ~ 12-06 | 编排见 {k['change-calendar']} |
    | 年终冻结期 | 12-07 ~ 12-31 | 仅紧急修复,例外流程见 {k['freeze-exception']} |

    ## 窗口纪律

    - 非窗口期原则上不实施常规变更;紧急变更走 {k['hot']} 同款的紧急通道,手续后补;
    - 同一中间件/同一数据库实例不得并行两条变更,日历编排时做冲突检测;
    - 窗口结束后变更经理输出 KPI 复盘({k['kpi-review']}),成功率与回退率纳入部门考核。
    """)

        ensure_wiki(pm, pid, "紧急变更处置规范", f"""# 紧急变更处置规范

    适用:生产故障、安全漏洞等不立即处理将造成业务损失的场景。当前案例: {k['hot']}(对账延迟热修复)。

    ## 处置流程

    1. **报备**:值班运维电话报变更经理与值班行长,同步在系统建紧急变更单(类型标 bug,优先级 urgent);
    2. **预审**:电话 CAB 预审(变更经理 + 相关委员 ≥2 人),口头批准后立即实施;
    3. **实施**:双人在场,一人操作一人复核,全程录屏;
    4. **补手续**:24 小时内补齐影响分析、验证记录、交接单;**系统阶段门对紧急变更同样生效** —— 子任务未完工照样进不了评审;
    5. **复盘**:事后 3 个工作日内复盘,确认根因与长效措施。

    ## 红线

    - 紧急变更不得绕过交接单与评审记录 —— 先实施后补的是「时间」,不是「手续」;
    - 月度紧急变更占比超 10% 触发流程改进评审。
    """)
        ok("wiki ×4 就绪")

        # ---------------- 汇总 ----------------
        step("seed 完成 —— 演示数据总览")
        tasks = as_list(api("GET", f"/projects/{PROJECT_KEY}/tasks", pm))
        buckets = {}
        for t in tasks:
            name = next((n for n, i in sid.items() if i == t["status_id"]), "?")
            buckets[name] = buckets.get(name, 0) + 1
        for name, _cat in STATUS_PLAN:
            print(f"    {name}: {buckets.get(name, 0)} 个任务")
        ms = {m["name"]: m for m in as_list(api("GET", f"/projects/{PROJECT_KEY}/milestones", pm))}
        v92_ms = ms.get("V9.2 月度版本上线", {})
        print(f"    里程碑 V9.2 月度版本上线: {'已达成 ✓' if v92_ms.get('is_reached') else '未达成'} "
              f"({v92_ms.get('task_done', '?')}/{v92_ms.get('task_total', '?')})")

        print(f"""
    ==> 演示路线
        1. 看板六列: 变更申请 → 影响评估 → 实施准备 → 窗口实施 → CAB 评审 → 已关闭
        2. {aml_key}「反洗钱上线」: CAB 评审中 + 交接单(交付内容已填,评审结果留空 → 现场评)
        3. {hot_key}「紧急变更」: 现场拖进「CAB 评审」→ 子任务门槛拦截(系统提示 + 审计留痕)
        4. 周期=变更窗口: 10 月窗口进行中;年终冻结期仅紧急修复(见 wiki 窗口日历)
        5. 审计日志: 搜 transition_rules / handover / task 可看 CAB 评审全链路

    ==> 演示账号(密码统一 {DEMO_PASSWORD})
        chg_pm 罗守恒(变更经理)   chg_ops 戚云帆(应用运维)   chg_dev 袁朗(开发)
        chg_sec 柯岚(信息安全)   chg_infra 穆远山(基础设施) chg_biz 宁雨桐(业务运营)
    """)
    _scene_main()


# ---- 场景 ra（原样取自 seed_ra_demo.py） ----
def run_ra():
    activate("ra")

    def ensure_project(pm_token, dept_ids):
        try:
            return api("GET", f"/projects/{PROJECT_KEY}", pm_token)
        except ApiError as e:
            if e.status != 404:
                raise
        proj = api("POST", "/projects", pm_token, {
            "project_key": PROJECT_KEY,
            "name": PROJECT_NAME,
            "description": "安晴 NEB-200 医用压缩式雾化器二类注册(注册人制度,省局路径)全流程:"
                           "产品研究 → 注册检验 → 临床评价(同品种比对)→ eRPS 申报 → 受理。"
                           "演示阶段门、评审交接单、里程碑与工时登记。",
            "primary_department_id": dept_ids["MED"],
        })
        ok(f"项目 {PROJECT_KEY}({PROJECT_NAME})")
        return proj

    def ensure_task(token, slug, payload):
        """按 client_request_id 幂等建任务;撞 409 说明已建过,取回已有任务。"""
        payload = dict(payload)
        payload["client_request_id"] = f"ra-seed-{slug}"
        try:
            return api("POST", f"/projects/{PROJECT_KEY}/tasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_subtask(token, parent_key, slug, payload):
        payload = dict(payload)
        payload["client_request_id"] = f"ra-seed-{slug}"
        try:
            return api("POST", f"/tasks/{parent_key}/subtasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_statuses(pm_token):
        """默认 4 列(待处理/进行中/评审中/已完成) → 重命名 + 新增两列 active + 排序成六列。"""
        def fetch():
            return as_list(api("GET", f"/projects/{PROJECT_KEY}/statuses", pm_token))

        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}

        # 1) 默认列重命名(按 category 找,重复执行时按名字已命中)
        rename_map = {"todo": "立项待办", "review": "阶段评审", "done": "已完成"}
        for cat, wanted in rename_map.items():
            if wanted in by_name:
                continue
            cand = next((s for s in statuses if s["category"] == cat), None)
            if cand:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{cand['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": cand["updated_at"]})
                ok(f"状态列 「{cand['name']}」→「{wanted}」")

        # 2) active 三列: 默认「进行中」改名「研究与检测」,再补「临床评价」「申报审评」
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        for wanted in ("研究与检测", "临床评价", "申报审评"):
            if wanted in by_name:
                continue
            legacy = by_name.pop("进行中", None)
            if legacy:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{legacy['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": legacy["updated_at"]})
                ok(f"状态列 「进行中」→「{wanted}」")
            else:
                api("POST", f"/projects/{PROJECT_KEY}/statuses", pm_token,
                    {"name": wanted, "category": "active"})
                ok(f"状态列 新增「{wanted}」")

        # 3) 排序(必须含全部状态 id)
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        order = [by_name[name]["id"] for name, _cat in STATUS_PLAN if name in by_name]
        extras = [s["id"] for s in statuses if s["name"] not in dict(STATUS_PLAN)]
        api("PATCH", f"/projects/{PROJECT_KEY}/statuses/order", pm_token,
            {"status_ids": order + extras})
        return {name: by_name[name]["id"] for name, _cat in STATUS_PLAN}

    def apply_matrix(pm_token, project_id):
        """阶段门三件套: 评审必交接单 + 子任务未完禁转阶段 + member/assignee 不能完工
        (manager 与任务评审人自动全放行,兜底 block)。"""
        api("PUT", f"/projects/{project_id}/transition-rules/matrix", pm_token, {
            "role_to_categories": {
                "member": ["todo", "active", "review"],
                "viewer": [],
            },
            "relation_to_categories": {
                "assignee": ["todo", "active", "review"],
                "reporter": ["todo"],
            },
            "require_handover_on_review": True,
            "allow_incomplete_subtasks": False,
        })
        ok("流转矩阵: 评审必交接单 / 子任务门槛 / 仅 manager·reviewer 可完工")

    def _scene_main():
        print(f"==> RA demo seed 开始  API={API_BASE}  admin={ADMIN_ACCOUNT}")
        if not ADMIN_PASSWORD:
            print("✗ 未找到管理员密码: 请设 ADMIN_PASSWORD 环境变量,或在脚本同目录 .env 里配置。")
            sys.exit(1)

        admin_token = login_usable(ADMIN_ACCOUNT, ADMIN_PASSWORD)
        ok(f"管理员 {ADMIN_ACCOUNT} 登录")

        step("1/8 组织架构(医疗器械事业部 + 5 个部门)")
        dept_ids = ensure_departments(admin_token)

        step("2/8 演示账号(6 个,统一密码 " + DEMO_PASSWORD + ")")
        user_ids = ensure_users(admin_token, dept_ids)

        tokens = {account: login_usable(account, DEMO_PASSWORD) for account, _n, _d, _r in USERS}
        pm = tokens["ra_pm"]

        step("3/8 项目 + 成员 + 六列看板 + 阶段门矩阵")
        proj = ensure_project(pm, dept_ids)
        pid = proj["id"]
        ensure_members(pm, user_ids)
        sid = ensure_statuses(pm)  # 状态名 → id
        apply_matrix(pm, pid)
        milestones = ensure_milestones(pm, user_ids["ra_pm"])
        periods = ensure_periods(pm)

        LANE_MAIN = [sid["立项待办"], sid["研究与检测"], sid["阶段评审"], sid["已完成"]]
        LANE_SUB = [sid["立项待办"], sid["研究与检测"], sid["已完成"]]
        test_period_ids = [periods["检测送样冲刺"]]

        step("4/8 产品技术要求定稿里程碑任务 ×4(先全部建好,避免里程碑被提前自动达成)")
        done_plan = [
            ("ptr-draft", "产品技术要求(PTR)编制与定稿", "design", "high", "ra_rd", "ra_pm",
             "16", "18", "2026-10-16",
             "按《医疗器械产品技术要求编写指导原则》编制 PTR:雾化速率、粒径分布(MMAD)、残液量、噪声等性能指标与检验方法,引用 GB 9706.1 与 YY 9706.102。",
             "PTR V2.0 已按内审意见修订完成:雾化速率 ≥0.2mL/min、MMAD 1~5μm 比例 ≥60%、噪声 ≤65dB;检验方法与抽样方案同步定稿。",
             "评审通过。性能指标与说明书宣称口径一致,同意定稿,作为注册检验依据。"),
            ("risk-report", "产品风险管理报告(YY/T 0316)", "feature", "medium", "ra_qa", "ra_pm",
             "12", "13", "2026-10-20",
             "按 YY/T 0316(ISO 14971)完成风险分析、风险评价与风险控制:覆盖电气安全、机械危害、生物学危害、使用错误与软件失效。",
             "风险管理报告 V1.0 完成:识别危害 23 项,剩余风险均可接受;雾量不足与交叉感染两项控制措施已验证有效。",
             "评审通过。风险受益比可接受,生产后信息收集计划纳入上市后监测预案。"),
            ("labeling", "说明书与最小销售单元标签样稿", "feature", "medium", "ra_reg", "ra_pm",
             "10", "9", "2026-10-21",
             "按《医疗器械说明书和标签管理规定》(6 号令)编写说明书与标签样稿:适用范围、禁忌证、警示语与符号标识。",
             "说明书与标签样稿 V1.2 完成:适用范围限定「供雾化吸入治疗用」,禁忌证与药物配伍警示经临床事务部会签。",
             "评审通过。宣称口径与 PTR 一致(MMAD 1~5μm),不得超出型检报告数据范围。"),
            ("std-comply", "强制性标准符合性清单", "chore", "medium", "ra_qa", "ra_pm",
             "8", "8", "2026-10-23",
             "梳理产品适用的强制性国标/行标:GB 9706.1、YY 9706.102、GB/T 14710 等,逐项确认符合性证据来源。",
             "符合性清单 V1.0 完成:适用标准 7 项全部列明,证据指向型检报告或研究资料对应章节。",
             "评审通过。清单随 PTR 变更同步维护,申报资料引用此版本。"),
        ]
        done_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, _act, due, desc, _d, _r in done_plan:
            task, created = ensure_task(pm, slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "milestone_id": milestones["产品技术要求定稿"], "estimated_hours": est,
                "due_at": due + "T09:00:00Z", "period_ids": test_period_ids,
            })
            done_tasks[slug] = (task, created)
            if created:
                ok(f"任务 {task['task_key']} {title}")

        # 注册检验父任务必须先建好并关联周期 —— 它是永不完工的叙事主线,
        # 后续子任务挂在它下面;周期内任务全完工时负责人只会收到「建议关闭」通知,周期本身不会自动关闭。
        reg_parent, reg_fresh = ensure_task(pm, "reg-test", {
            "title": "注册检验(型式检验)",
            "description": "注册检验质量门:送样、电气安全、电磁兼容、性能全项检测完成后召开阶段评审,"
                           "交接单归档评审结论,通过后方可进入临床评价资料编制。",
            "priority": "urgent", "task_type": "feature",
            "assignee_id": user_ids["ra_rd"], "reviewer_id": user_ids["ra_qa"],
            "due_at": "2026-10-28T09:00:00Z", "period_ids": test_period_ids,
        })
        reg_key = reg_parent["task_key"]

        step("5/8 完整评审周期 ×4(交接单 → 进评审 → 评审结论 → 完工落工时)")
        for slug, title, _tt, _pr, assignee, _rev, _est, act, _due, _desc, delivery, review in done_plan:
            task, _fresh = done_tasks[slug]
            key = task["task_key"]
            cur = next(s for s, i in sid.items() if i == api("GET", f"/tasks/{key}", pm)["status_id"])
            if cur == "已完成":
                continue
            at = tokens[assignee]
            move(at, key, sid["研究与检测"], LANE_MAIN)
            h = ensure_handover(at, key)
            fill_handover_section(at, h, "交付内容", delivery)
            if not handover_flag(at, key, "delivery_filled"):
                warn(f"{key} 交付内容未被识别为已填,请检查交接单模板小节名")
            move(at, key, sid["阶段评审"], LANE_MAIN)
            fill_handover_section(pm, ensure_handover(pm, key), "评审结果", review)
            move(pm, key, sid["已完成"], LANE_MAIN, actual_hours=act, note=f"{title} 完工登记")
            ok(f"{key} {title} → 已完成(里程碑 产品技术要求定稿 {list(done_tasks).index(slug) + 1}/4)")

        step("6/8 注册检验(阶段门叙事: 拦截 → 子任务完工 → 交接单 → 停驻评审)")
        move(tokens["ra_rd"], reg_key, sid["研究与检测"], LANE_MAIN)

        sub_plan = [
            ("sample-ship", "样机送样与检测合同签订",
             "与省医疗器械检验研究院签订检测合同,寄送样机 6 台及关键元器件清单、PTR、说明书。", "3"),
            ("safety-test", "电气安全检测(GB 9706.1)",
             "按 GB 9706.1 全项检测:漏电流、电介质强度、接地阻抗、外壳防护与机械危险防护。", "8"),
            ("emc-test", "电磁兼容检测(YY 9706.102)",
             "按 YY 9706.102 检测:辐射/传导骚扰、静电放电、电快速瞬变脉冲群抗扰度。", "8"),
            ("perf-test", "性能检测(雾化速率/粒径分布)",
             "按 PTR 检验方法实测:雾化速率、MMAD 及 1~5μm 粒子比例、残液量、噪声。", "6"),
        ]
        reg_subs = {}
        for slug, title, desc, act in sub_plan:
            sub, c = ensure_subtask(tokens["ra_qa"], reg_key, slug, {
                "title": title, "description": desc, "priority": "high", "task_type": "feature",
                "assignee_id": user_ids["ra_qa"], "reviewer_id": user_ids["ra_pm"],
            })
            reg_subs[slug] = (sub, act)
            if c:
                ok(f"子任务 {sub['task_key']} {title}")

        # —— 预期拦截: 评审人 qa 在子任务未完工时把父任务拖进评审,被阶段门拦下(留 blocked 审计)。
        # 仅叙事未展开时尝试(重跑时子任务已完工、父任务已在评审列,拦截前提不成立,直接跳过)。
        reg_now = api("GET", f"/tasks/{reg_key}", pm)
        subs_open = any(api("GET", f"/tasks/{s['task_key']}", pm)["status_id"] != sid["已完成"]
                        for s, _a in reg_subs.values())
        if reg_now["status_id"] != sid["阶段评审"] and subs_open:
            try:
                api("POST", f"/tasks/{reg_key}/transition", tokens["ra_qa"],
                    {"status_id": sid["阶段评审"], "expected_updated_at": reg_now["updated_at"]})
                warn("qa 提前转评审未被拦截!子任务门槛疑似未生效")
            except ApiError as e:
                ok(f"预期拦截 ✓ qa 提前转评审被拒: {e.message}")

        for slug, (sub, act) in reg_subs.items():
            key = sub["task_key"]
            move(tokens["ra_qa"], key, sid["研究与检测"], LANE_SUB)
            move(pm, key, sid["已完成"], LANE_SUB, actual_hours=act, note=f"{sub['title']} 完成")
        ok("4 个检测子任务全部完工(触发父任务就绪通知)")

        h = ensure_handover(pm, reg_key)
        fill_handover_section(pm, h, "交付内容",
                              "注册检验四项检测完成:送样合同 / GB 9706.1 电气安全 / YY 9706.102 电磁兼容 / 性能全项,"
                              "检测数据汇总见《注册检验数据汇总》。EMC 传导骚扰裕量 2dB 偏紧,整改列入报告初稿确认任务。")
        move(pm, reg_key, sid["阶段评审"], LANE_MAIN)
        ok(f"{reg_key} 注册检验 停驻「阶段评审」(评审结果留空,demo 现场评)")

        # 临床评价阶段门: 停在临床评价列,子任务未启动 —— demo 现场拖进评审会被拦
        clin_parent, _ = ensure_task(tokens["ra_clin"], "clin-eval", {
            "title": "临床评价(同品种比对)",
            "description": "临床评价质量门:产品在免临床目录内,按同品种比对路径完成文献检索、参数对比、"
                           "等同性论证与评价报告。子任务尚未启动——现场演示把它拖进「阶段评审」会被阶段门拦截。",
            "priority": "high", "task_type": "feature",
            "assignee_id": user_ids["ra_clin"], "reviewer_id": user_ids["ra_pm"],
            "milestone_id": milestones["临床评价报告完成"], "due_at": "2026-12-08T09:00:00Z",
            "period_ids": [periods["申报资料编制"]],
        })
        clin_key = clin_parent["task_key"]
        move(tokens["ra_clin"], clin_key, sid["临床评价"],
             [sid["立项待办"], sid["临床评价"]])
        for slug, title in [("lit-search", "同品种器械文献检索与筛选"),
                            ("data-compare", "比对器械技术参数对比分析"),
                            ("equiv-argue", "差异性与等同性论证"),
                            ("cer-draft", "临床评价报告初稿")]:
            ensure_subtask(tokens["ra_clin"], clin_key, slug, {
                "title": title, "priority": "medium", "task_type": "feature",
                "assignee_id": user_ids["ra_clin"], "reviewer_id": user_ids["ra_pm"],
            })
        ok(f"{clin_key} 临床评价 停驻「临床评价」列(4 个子任务未启动)")

        step("7/8 在制任务(研究与检测列 ×6)+ 立项待办 ×7 + 依赖/删除恢复/评论/工时")
        active_plan = [
            ("test-report-fix", "型检报告初稿确认与问题项整改", "feature", "urgent", "ra_rd", "ra_qa", "20", "2026-10-24",
             "核对检验院回传的报告初稿:数据与 PTR 口径一致性、EMC 传导骚扰裕量 2dB 问题项整改复测安排。"
             "初稿确认无误后出具正式报告,里程碑「注册检验报告出具」随之达成。"),
            ("biocompat", "生物学评价(细胞毒/致敏/刺激)", "feature", "high", "ra_qa", "ra_rd", "16", "2026-10-30",
             "按 GB/T 16886 系列完成面罩与雾化管路的生物学评价:细胞毒、致敏、刺激三项试验报告审核与结论汇总。"),
            ("shelf-life", "有效期加速老化验证方案", "improvement", "medium", "ra_qa", "ra_rd", "12", "2026-10-27",
             "实时老化 + 加速老化并行:按阿伦尼乌斯方程设定 40°C/75%RH 加速条件,验证 2 年有效期宣称。"),
            ("sw-doc", "嵌入式软件描述文档与网络安全研究", "design", "medium", "ra_rd", "ra_qa", "10", "2026-10-29",
             "按《医疗器械软件注册审查指导原则》编写软件描述文档:安全性级别(B 级)、核心算法与版本命名规则;"
             "网络安全研究资料同步编制。"),
            ("cmf-audit", "受托生产企业质量协议与现场审计", "chore", "high", "ra_mfg", "ra_qa", "14", "2026-10-25",
             "注册人制度下委托生产:签订质量协议,对受托方现场审计(人员/设备/物料/记录),不符合项跟踪闭环。"),
            ("qms-gap", "体系核查差距分析(注册人制度)", "feature", "high", "ra_qa", "ra_pm", "16", "2026-10-26",
             "对照《医疗器械生产质量管理规范》及注册人制度要求做差距分析:设计开发、采购、生产过程控制与追溯。"),
        ]
        active_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, due, desc in active_plan:
            payload = {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "estimated_hours": est, "due_at": due + "T09:00:00Z",
                "period_ids": test_period_ids,
            }
            if slug == "test-report-fix":
                payload["milestone_id"] = milestones["注册检验报告出具"]
            task, created = ensure_task(tokens[assignee], slug, payload)
            active_tasks[slug] = (task, created)
            move(tokens[assignee], task["task_key"], sid["研究与检测"],
                 [sid["立项待办"], sid["研究与检测"]])
            if created:
                ok(f"任务 {task['task_key']} {title} → 研究与检测")

        todo_plan = [
            ("erps-tree", "eRPS 申报资料目录树搭建", "docs", "high", "ra_reg", "ra_pm", "申报受理", "2026-11-06",
             "按 eRPS 目录结构搭建申报资料框架:监管信息、综述资料、研究资料、临床评价、说明书标签、体系文件六大模块占位。"),
            ("fee-pay", "注册缴费与受理号跟踪", "chore", "medium", "ra_reg", "ra_pm", "申报受理", "2026-12-18",
             "二类注册费缴纳、受理号领取与审评时限跟踪(技术审评 60 个工作日),登记审评联系人。"),
            ("accept-selfcheck", "受理前形式审查自查", "chore", "urgent", "ra_reg", "ra_pm", "申报受理", "2026-12-28",
             "按省局受理要点逐项自查:签章完整性、文件版本一致性、电子版与纸质版一致性,出具自查记录。"),
            ("patch-plan", "发补预案与补正资料模板", "docs", "medium", "ra_reg", "ra_pm", None, "2026-11-13",
             "预演审评发补场景:常见问题清单(EMC 裕量、生物学豁免依据、临床评价深度)与补正资料模板准备。"),
            ("udi", "UDI 赋码与数据库填报", "feature", "medium", "ra_mfg", "ra_qa", None, "2026-11-17",
             "按唯一标识(UDI)实施要求完成 DI 赋码申请与药监局 UDI 数据库产品标识填报。"),
            ("change-flow", "获批后变更管理流程设计", "improvement", "high", "ra_qa", "ra_pm", None, "2026-11-10",
             "设计注册变更分类流程:登记事项变更 / 许可事项变更判定规则与内部变更控制衔接。"),
            ("post-market", "上市后监管与不良事件监测预案", "docs", "low", "ra_clin", "ra_pm", None, "2026-12-04",
             "按《医疗器械不良事件监测和再评价管理办法》建立监测预案:收集渠道、评价流程、定期风险评价报告计划。"),
        ]
        todo_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, ms, due, desc in todo_plan:
            payload = {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "due_at": due + "T09:00:00Z",
                # 项目存在开放周期时根任务必须关联周期: 11 月内到期的挂申报资料编制,12 月的挂受理前收口
                "period_ids": [periods["受理前收口"] if due >= "2026-12" else periods["申报资料编制"]],
            }
            if ms:
                payload["milestone_id"] = milestones[ms]
            task, created = ensure_task(tokens[assignee], slug, payload)
            todo_tasks[slug] = task
            if created:
                ok(f"任务 {task['task_key']} {title} → 立项待办")

        # 依赖: 型检初稿整改 ← PTR 定稿(已满足);eRPS 目录搭建 ← 型检初稿整改(未满足,阻塞展示)
        ensure_dependency(pm, active_tasks["test-report-fix"][0]["task_key"],
                          done_tasks["ptr-draft"][0]["task_key"])
        ensure_dependency(pm, todo_tasks["erps-tree"]["task_key"],
                          active_tasks["test-report-fix"][0]["task_key"])
        ok("依赖: 型检初稿整改←PTR 定稿(已满足) / eRPS 目录搭建←型检初稿整改(阻塞中)")

        # 删除 → 恢复叙事(仅本轮新建时重演,保证重跑幂等)
        log_task, log_fresh = ensure_task(tokens["ra_clin"], "lit-map-old", {
            "title": "临床文献初筛记录(旧版)", "description": "旧口径的文献初筛台账,检索式与纳排标准已随评价方案调整,需按新版重建。",
            "priority": "low", "task_type": "feature",
            "assignee_id": user_ids["ra_clin"], "reviewer_id": user_ids["ra_pm"],
            "period_ids": test_period_ids,
        })
        if log_fresh:
            api("POST", f"/tasks/{log_task['task_key']}/delete", tokens["ra_clin"],
                {"reason": "检索口径调整,误删待重建"})
            api("POST", f"/tasks/{log_task['task_key']}/restore", pm)
            ok(f"{log_task['task_key']} 临床文献初筛记录: 沈知微误删 → 顾延之恢复")

        # 评论与手动工时(仅任务本轮新建时写,避免重跑重复)
        comment_plan = [
            (reg_key, "ra_qa", reg_fresh,
             "粒径分布实测 MMAD 3.9μm,在说明书宣称 1~5μm 范围内 ✓;EMC 传导骚扰裕量只有 2dB,务必随报告初稿确认一并复核。"),
            (active_tasks["test-report-fix"][0]["task_key"], "ra_qa", active_tasks["test-report-fix"][1],
             "初稿第 4 章雾化速率允差口径与 PTR 有出入,已与检测所老师电话对齐,等书面确认。"),
            (done_tasks["ptr-draft"][0]["task_key"], "ra_pm", done_tasks["ptr-draft"][1],
             "PTR 定稿版已同步检测所作为检验依据,后续任何指标调整走变更控制流程。"),
        ]
        if log_fresh:
            comment_plan.append((log_task["task_key"], "ra_pm", True,
                                 "任务已恢复。删除前请先确认没有关联任务和文档。"))
        for key, who, fresh, body in comment_plan:
            if fresh:
                api("POST", f"/tasks/{key}/comments", tokens[who], {"body": body})

        worklog_plan = [
            ("test-report-fix", "ra_rd", "2026-10-13", "6", "型检初稿问题项核对:雾化速率允差口径与检测所对齐"),
            ("cmf-audit", "ra_mfg", "2026-10-14", "8", "受托生产企业现场审计,开出 3 项一般不符合项"),
            ("biocompat", "ra_qa", "2026-10-14", "4", "细胞毒试验报告审核,浸提液比例与表面积折算复核"),
        ]
        for slug, who, day, hours, desc in worklog_plan:
            task, fresh = active_tasks[slug]
            if fresh:
                api("POST", "/work-logs", tokens[who], {
                    "task_key": task["task_key"], "work_date": day,
                    "hours": hours, "description": desc,
                })
        ok("评论 ×3 + 手动工时 ×3")

        step("8/8 项目文档(wiki ×4,正文引用真实任务编号)")
        k = {slug: t["task_key"] for slug, (t, _c) in done_tasks.items()}
        k.update({slug: t["task_key"] for slug, (t, _c) in active_tasks.items()})
        k.update({slug: t["task_key"] for slug, t in todo_tasks.items()})
        k["reg"] = reg_key
        k["clin"] = clin_key
        sub_keys = {slug: s["task_key"] for slug, (s, _a) in reg_subs.items()}

        ensure_wiki(pm, pid, "二类医疗器械注册申报总流程", f"""# 二类医疗器械注册申报总流程

    安晴 NEB-200 医用压缩式雾化器按**注册人制度**走省局二类注册路径,产品在免临床目录内,临床评价采用同品种比对。

    ## 阶段定义

    | 阶段 | 目标 | 出口标准 |
    | --- | --- | --- |
    | 立项与研究 | 产品定型与研究资料 | PTR 定稿({k['ptr-draft']}) |
    | 注册检验 | 型式检验全项通过 | 四项检测完成({k['reg']}) |
    | 临床评价 | 同品种比对论证 | 评价报告定稿({k['clin']}) |
    | 申报审评 | eRPS 受理与技术审评 | 受理号 + 审评通过 |

    ## 阶段门规则(系统已配置)

    1. **进评审必须填交接单「交付内容」**,出评审必须填「评审结果」;
    2. **子任务未全部完工,父任务不允许进评审**(拖拽会被拦截并留审计记录);
    3. 只有**项目经理或任务评审人**能把任务移入「已完成」,工时随完工自动登记。

    ## 关键里程碑

    PTR 定稿(11-06)→ 注册检验报告(11-27)→ 临床评价报告(12-11)→ 申报受理(12-31)。
    """)

        ensure_wiki(pm, pid, "注册检验送样资料清单", f"""# 注册检验送样资料清单

    注册检验({k['reg']})送样前以下项必须齐套,检测所收样时逐项核对:

    - [ ] 检测合同与委托单({sub_keys['sample-ship']})
    - [ ] 产品技术要求(PTR)定稿版({k['ptr-draft']})
    - [ ] 说明书与标签样稿({k['labeling']})
    - [ ] 样机 6 台 + 关键元器件清单(继电器/气泵/雾化杯)
    - [ ] 电气安全关键件认证证书(电源适配器、保险丝)
    - [ ] 符合性声明与真实性声明(注册人盖章)

    ## 检测项与任务对照

    | 检测项 | 任务 | 标准 |
    | --- | --- | --- |
    | 电气安全 | {sub_keys['safety-test']} | GB 9706.1 |
    | 电磁兼容 | {sub_keys['emc-test']} | YY 9706.102 |
    | 性能全项 | {sub_keys['perf-test']} | PTR 检验方法 |

    > 报告初稿问题项统一在 {k['test-report-fix']} 跟踪,初稿确认后出具正式报告。
    """)

        ensure_wiki(pm, pid, "临床评价(同品种比对)技术要点", f"""# 临床评价(同品种比对)技术要点

    关联任务: {k['clin']}(临床评价阶段门,子任务未启动)

    ## 路径选择

    产品在《免于进行临床评价医疗器械目录》内,按同品种比对路径,无需开展临床试验。

    ## 比对要点

    1. **比对器械选择**:已上市同品种 ≥1 个,优先选结构组成、雾化原理完全一致的产品;
    2. **参数对比**:雾化速率、MMAD、残液量、噪声逐项列表对比,差异项逐一论证;
    3. **等同性论证**:差异不影响安全有效性的论证须有文献或检测数据支撑;
    4. **文献数据**:检索 CNKI / PubMed,纳入标准与偏倚评价留痕。

    ## 常见发补点(预案见任务 erps-tree 关联模板)

    - 比对器械注册证过期或已注销 → 换用有效比对器械;
    - 差异论证只有文字描述没有数据 → 补实测或文献证据。
    """)

        ensure_wiki(pm, pid, "申报资料 eRPS 目录结构", f"""# 申报资料 eRPS 目录结构

    eRPS 电子申报目录六大模块,占位搭建见任务 {k['erps-tree']}。

    ## 模块对照

    | 模块 | 内容 | 来源任务 |
    | --- | --- | --- |
    | CH1 监管信息 | 申请表、符合性声明、缴费凭证 | {k['erps-tree']} / fee-pay |
    | CH2 综述资料 | 产品描述、适用范围、型号规格 | {k['ptr-draft']} / {k['labeling']} |
    | CH3 研究资料 | 性能研究、生物学评价、有效期、软件 | {k['biocompat']} / {k['shelf-life']} / {k['sw-doc']} |
    | CH4 临床评价 | 同品种比对报告 | {k['clin']} |
    | CH5 说明书标签 | 说明书、最小销售单元标签 | {k['labeling']} |
    | CH6 体系文件 | 体系核查自查、质量协议 | {k['qms-gap']} / {k['cmf-audit']} |

    ## 受理前自查

    受理前按 {k['accept-selfcheck']} 的形式审查要点逐项核对:签章、版本一致性、电子纸质一致性。
    """)
        ok("wiki ×4 就绪")

        # ---------------- 汇总 ----------------
        step("seed 完成 —— 演示数据总览")
        tasks = as_list(api("GET", f"/projects/{PROJECT_KEY}/tasks", pm))
        buckets = {}
        for t in tasks:
            name = next((n for n, i in sid.items() if i == t["status_id"]), "?")
            buckets[name] = buckets.get(name, 0) + 1
        for name, _cat in STATUS_PLAN:
            print(f"    {name}: {buckets.get(name, 0)} 个任务")
        ms = {m["name"]: m for m in as_list(api("GET", f"/projects/{PROJECT_KEY}/milestones", pm))}
        ptr_ms = ms.get("产品技术要求定稿", {})
        print(f"    里程碑 产品技术要求定稿: {'已达成 ✓' if ptr_ms.get('is_reached') else '未达成'} "
              f"({ptr_ms.get('task_done', '?')}/{ptr_ms.get('task_total', '?')})")

        print(f"""
    ==> 演示路线
        1. 看板六列: 立项待办 → 研究与检测 → 临床评价 → 申报审评 → 阶段评审 → 已完成
        2. {reg_key}「注册检验」: 评审中 + 交接单(交付内容已填,评审结果留空 → 现场评)
        3. {clin_key}「临床评价」: 现场拖进「阶段评审」→ 子任务门槛拦截(系统提示 + 审计留痕)
        4. 里程碑「产品技术要求定稿」已自动达成;依赖、工时、评论、删除恢复记录齐全
        5. 审计日志: 搜 transition_rules / handover / task 可看阶段门全链路

    ==> 演示账号(密码统一 {DEMO_PASSWORD})
        ra_pm 顾延之(项目经理)   ra_reg 宋昭(注册法规)   ra_rd 陆则明(研发)
        ra_qa 白苇(质量)        ra_clin 沈知微(临床事务) ra_mfg 石峰(生产供应链)
    """)
    _scene_main()


# ---- 场景 npi（原样取自 seed_npi_demo.py） ----
def run_npi():
    activate("npi")

    def ensure_project(pm_token, dept_ids):
        try:
            return api("GET", f"/projects/{PROJECT_KEY}", pm_token)
        except ApiError as e:
            if e.status != 404:
                raise
        proj = api("POST", "/projects", pm_token, {
            "project_key": PROJECT_KEY,
            "name": PROJECT_NAME,
            "description": "智能温控面板从 EVT → DVT → PVT → 量产的新品导入全过程。"
                           "演示阶段门、评审交接单、里程碑与工时登记。",
            "primary_department_id": dept_ids["HW"],
        })
        ok(f"项目 {PROJECT_KEY}({PROJECT_NAME})")
        return proj

    def ensure_task(token, slug, payload):
        """按 client_request_id 幂等建任务;撞 409 说明已建过,取回已有任务。"""
        payload = dict(payload)
        payload["client_request_id"] = f"npi-seed-{slug}"
        try:
            return api("POST", f"/projects/{PROJECT_KEY}/tasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_subtask(token, parent_key, slug, payload):
        payload = dict(payload)
        payload["client_request_id"] = f"npi-seed-{slug}"
        try:
            return api("POST", f"/tasks/{parent_key}/subtasks", token, payload), True
        except ApiError as e:
            if e.status == 409:
                m = TASK_KEY_RE.search(e.message)
                if m:
                    return api("GET", f"/tasks/{m.group(0)}", token), False
            raise

    def ensure_statuses(pm_token):
        """默认 4 列(待处理/进行中/评审中/已完成) → 重命名 + 新增 DVT/PVT 两列 + 排序成六列。"""
        def fetch():
            return as_list(api("GET", f"/projects/{PROJECT_KEY}/statuses", pm_token))

        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}

        # 1) 默认列重命名(按 category 找,重复执行时按名字已命中)
        rename_map = {"todo": "需求池", "review": "阶段评审", "done": "已完成"}
        for cat, wanted in rename_map.items():
            if wanted in by_name:
                continue
            cand = next((s for s in statuses if s["category"] == cat), None)
            if cand:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{cand['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": cand["updated_at"]})
                ok(f"状态列 「{cand['name']}」→「{wanted}」")

        # 2) active 三列: 默认「进行中」改名 EVT,再补 DVT/PVT
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        for wanted in ("EVT 工程验证", "DVT 设计验证", "PVT 生产验证"):
            if wanted in by_name:
                continue
            legacy = by_name.pop("进行中", None)
            if legacy:
                api("PATCH", f"/projects/{PROJECT_KEY}/statuses/{legacy['id']}", pm_token,
                    {"name": wanted, "expected_updated_at": legacy["updated_at"]})
                ok(f"状态列 「进行中」→「{wanted}」")
            else:
                api("POST", f"/projects/{PROJECT_KEY}/statuses", pm_token,
                    {"name": wanted, "category": "active"})
                ok(f"状态列 新增「{wanted}」")

        # 3) 排序(必须含全部状态 id)
        statuses = fetch()
        by_name = {s["name"]: s for s in statuses}
        order = [by_name[name]["id"] for name, _cat in STATUS_PLAN if name in by_name]
        extras = [s["id"] for s in statuses if s["name"] not in dict(STATUS_PLAN)]
        api("PATCH", f"/projects/{PROJECT_KEY}/statuses/order", pm_token,
            {"status_ids": order + extras})
        return {name: by_name[name]["id"] for name, _cat in STATUS_PLAN}

    def apply_matrix(pm_token, project_id):
        """阶段门三件套: 评审必交接单 + 子任务未完禁转阶段 + member/assignee 不能完工
        (manager 与任务评审人自动全放行,兜底 block)。"""
        api("PUT", f"/projects/{project_id}/transition-rules/matrix", pm_token, {
            "role_to_categories": {
                "member": ["todo", "active", "review"],
                "viewer": [],
            },
            "relation_to_categories": {
                "assignee": ["todo", "active", "review"],
                "reporter": ["todo"],
            },
            "require_handover_on_review": True,
            "allow_incomplete_subtasks": False,
        })
        ok("流转矩阵: 评审必交接单 / 子任务门槛 / 仅 manager·reviewer 可完工")

    def _scene_main():
        print(f"==> NPI demo seed 开始  API={API_BASE}  admin={ADMIN_ACCOUNT}")
        if not ADMIN_PASSWORD:
            print("✗ 未找到管理员密码: 请设 ADMIN_PASSWORD 环境变量,或在脚本同目录 .env 里配置。")
            sys.exit(1)

        admin_token = login_usable(ADMIN_ACCOUNT, ADMIN_PASSWORD)
        ok(f"管理员 {ADMIN_ACCOUNT} 登录")

        step("1/8 组织架构(硬件产品线 + 5 个工程部门)")
        dept_ids = ensure_departments(admin_token)

        step("2/8 演示账号(6 个,统一密码 " + DEMO_PASSWORD + ")")
        user_ids = ensure_users(admin_token, dept_ids)

        tokens = {account: login_usable(account, DEMO_PASSWORD) for account, _n, _d, _r in USERS}
        pm = tokens["npi_pm"]

        step("3/8 项目 + 成员 + 六列看板 + 阶段门矩阵")
        proj = ensure_project(pm, dept_ids)
        pid = proj["id"]
        ensure_members(pm, user_ids)
        sid = ensure_statuses(pm)  # 状态名 → id
        apply_matrix(pm, pid)
        milestones = ensure_milestones(pm, user_ids["npi_pm"])
        periods = ensure_periods(pm)

        LANE_MAIN = [sid["需求池"], sid["EVT 工程验证"], sid["阶段评审"], sid["已完成"]]
        LANE_SUB = [sid["需求池"], sid["EVT 工程验证"], sid["已完成"]]
        evt_period_ids = [periods["EVT 验证冲刺"]]

        step("4/8 EVT 出样里程碑任务 ×4(先全部建好,避免里程碑被提前自动达成)")
        done_plan = [
            ("schematic-review", "原理图评审与签发", "design", "high", "npi_ee", "npi_pm",
             "16", "18", "2026-10-16",
             "整机原理图评审:电源树、传感器采样链路、继电器驱动与保护。评审结论签发归档后才能进入 PCB Layout。",
             "原理图 V1.2 已归档,评审意见 6 条全部闭环;关键器件选型表同步更新。",
             "评审通过。电源裕量按 20% 复核无问题,同意签发,进入 PCB Layout。"),
            ("pcb-layout", "PCB Layout 与叠层阻抗设计", "feature", "high", "npi_ee", "npi_pm",
             "24", "22", "2026-10-20",
             "四层板叠层设计,关键走线 50Ω 阻抗控制;Wi-Fi 天线净空区按模组规格书保留。",
             "PCB Layout V1.0 完成,叠层阻抗计算书与 Gerber 已上传;天线匹配预留 π 型网络。",
             "评审通过。继电器走线载流按 16A 加粗,DVT 前完成 SI 仿真复测。"),
            ("struct-3d-print", "结构件 3D 打印样与装配验证", "feature", "medium", "npi_struct", "npi_pm",
             "12", "14", "2026-10-21",
             "外壳 + 按键 + 支架 3D 打印样件,验证装配间隙、按键手感与壁挂结构强度。",
             "3D 打印样件 2 套装配完成,间隙实测 0.15mm;按键行程确认 OK,壁挂承重 5kg 测试通过。",
             "评审通过。脱模斜度 1.5° 已反馈模具厂,DFM 报告同步到项目文档。"),
            ("pilot-bom", "试产物料备料与 BOM 核对", "chore", "medium", "npi_mfg", "npi_pm",
             "8", "8", "2026-10-23",
             "按 EVT BOM 核对试产物料:继电器、NTC 传感器、显示屏、AC-DC 电源模块;长交期料优先下单。",
             "EVT 试产物料 30 套全部齐套,BOM V1.1 冻结;长交期显示屏已锁产能。",
             "评审通过。备选料清单需在 DVT 前补齐第二供应商。"),
        ]
        done_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, _act, due, desc, _d, _r in done_plan:
            task, created = ensure_task(pm, slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "milestone_id": milestones["EVT 出样"], "estimated_hours": est,
                "due_at": due + "T09:00:00Z", "period_ids": evt_period_ids,
            })
            done_tasks[slug] = task
            if created:
                ok(f"任务 {task['task_key']} {title}")

        # EVT 阶段验证父任务必须先建好并关联周期 —— 它是永不完工的叙事主线,
        # 后续子任务挂在它下面;周期内任务全完工时负责人只会收到「建议关闭」通知,周期本身不会自动关闭。
        evt_parent, _ = ensure_task(pm, "evt-validation", {
            "title": "EVT 阶段验证",
            "description": "EVT 阶段质量门:四项验证全部通过后召开阶段评审,交接单归档评审结论,通过后方可进入 DVT。",
            "priority": "urgent", "task_type": "feature",
            "assignee_id": user_ids["npi_pm"], "reviewer_id": user_ids["npi_qa"],
            "due_at": "2026-10-28T09:00:00Z", "period_ids": evt_period_ids,
        })
        evt_key = evt_parent["task_key"]

        step("5/8 完整评审周期 ×4(交接单 → 进评审 → 评审结论 → 完工落工时)")
        for slug, title, _tt, _pr, assignee, _rev, _est, act, _due, _desc, delivery, review in done_plan:
            task = done_tasks[slug]
            key = task["task_key"]
            cur = next(s for s, i in sid.items() if i == api("GET", f"/tasks/{key}", pm)["status_id"])
            if cur == "已完成":
                continue
            at = tokens[assignee]
            move(at, key, sid["EVT 工程验证"], LANE_MAIN)
            h = ensure_handover(at, key)
            fill_handover_section(at, h, "交付内容", delivery)
            if not handover_flag(at, key, "delivery_filled"):
                warn(f"{key} 交付内容未被识别为已填,请检查交接单模板小节名")
            move(at, key, sid["阶段评审"], LANE_MAIN)
            fill_handover_section(pm, ensure_handover(pm, key), "评审结果", review)
            move(pm, key, sid["已完成"], LANE_MAIN, actual_hours=act, note=f"{title} 完工登记")
            ok(f"{key} {title} → 已完成(里程碑 EVT 出样 {list(done_tasks).index(slug) + 1}/4)")

        step("6/8 EVT 阶段验证(阶段门叙事: 拦截 → 子任务完工 → 交接单 → 停驻评审)")
        move(pm, evt_key, sid["EVT 工程验证"], LANE_MAIN)

        sub_plan = [
            ("evt-temp-rise", "温升测试", "满载 4h 温升实测,继电器触点与电源模块外壳温度须低于规格限值。", "6"),
            ("evt-emc-pre", "EMC 预扫", "辐射/传导预扫,定位高风险频点,输出整改清单。", "8"),
            ("evt-drop", "跌落测试", "包装态 6 面 3 棱 1 角 76cm 跌落,拆机检查结构损伤与功能。", "4"),
            ("evt-aging", "72 小时老化测试", "40°C 环境满载连续运行 72h,记录温漂与故障。", "6"),
        ]
        evt_subs = {}
        for slug, title, desc, act in sub_plan:
            sub, c = ensure_subtask(tokens["npi_qa"], evt_key, slug, {
                "title": title, "description": desc, "priority": "high", "task_type": "feature",
                "assignee_id": user_ids["npi_qa"], "reviewer_id": user_ids["npi_pm"],
            })
            evt_subs[slug] = (sub, act)
            if c:
                ok(f"子任务 {sub['task_key']} {title}")

        # —— 预期拦截: 评审人 qa 在子任务未完工时把父任务拖进评审,被阶段门拦下(留 blocked 审计)。
        # 仅叙事未展开时尝试(重跑时子任务已完工、父任务已在评审列,拦截前提不成立,直接跳过)。
        evt_now = api("GET", f"/tasks/{evt_key}", pm)
        subs_open = any(api("GET", f"/tasks/{s['task_key']}", pm)["status_id"] != sid["已完成"]
                        for s, _a in evt_subs.values())
        if evt_now["status_id"] != sid["阶段评审"] and subs_open:
            try:
                api("POST", f"/tasks/{evt_key}/transition", tokens["npi_qa"],
                    {"status_id": sid["阶段评审"], "expected_updated_at": evt_now["updated_at"]})
                warn("qa 提前转评审未被拦截!子任务门槛疑似未生效")
            except ApiError as e:
                ok(f"预期拦截 ✓ qa 提前转评审被拒: {e.message}")

        for slug, (sub, act) in evt_subs.items():
            key = sub["task_key"]
            move(tokens["npi_qa"], key, sid["EVT 工程验证"], LANE_SUB)
            move(pm, key, sid["已完成"], LANE_SUB, actual_hours=act, note=f"{sub['title']} 完成")
        ok("4 个验证子任务全部完工(触发父任务就绪通知)")

        h = ensure_handover(pm, evt_key)
        fill_handover_section(pm, h, "交付内容",
                              "EVT 四项验证完成:温升 / EMC 预扫 / 跌落 / 72h 老化,报告见《EVT 阶段测试报告》。"
                              "EMC 30MHz 余量不足问题已定位,整改方案列入 DVT 任务。")
        move(pm, evt_key, sid["阶段评审"], LANE_MAIN)
        ok(f"{evt_key} EVT 阶段验证 停驻「阶段评审」(评审结果留空,demo 现场评)")

        # DVT 阶段验证: 停在 DVT 列,子任务未启动 —— demo 现场拖进评审会被拦
        dvt_parent, _ = ensure_task(tokens["npi_qa"], "dvt-validation", {
            "title": "DVT 阶段验证",
            "description": "DVT 阶段质量门:环境与可靠性验证。子任务尚未启动——现场演示把它拖进「阶段评审」会被阶段门拦截。",
            "priority": "high", "task_type": "feature",
            "assignee_id": user_ids["npi_qa"], "reviewer_id": user_ids["npi_pm"],
            "milestone_id": milestones["DVT 设计冻结"], "due_at": "2026-11-18T09:00:00Z",
            "period_ids": [periods["DVT 验证冲刺"]],
        })
        dvt_key = dvt_parent["task_key"]
        move(tokens["npi_qa"], dvt_key, sid["DVT 设计验证"],
             [sid["需求池"], sid["DVT 设计验证"]])
        for slug, title in [("dvt-temp-cycle", "高低温循环测试"), ("dvt-salt-spray", "盐雾测试"),
                            ("dvt-key-life", "按键寿命测试"), ("dvt-waterproof", "整机淋雨测试")]:
            ensure_subtask(tokens["npi_qa"], dvt_key, slug, {
                "title": title, "priority": "medium", "task_type": "feature",
                "assignee_id": user_ids["npi_qa"], "reviewer_id": user_ids["npi_pm"],
            })
        ok(f"{dvt_key} DVT 阶段验证 停驻「DVT 设计验证」列(4 个子任务未启动)")

        step("7/8 在制任务(EVT 列 ×6)+ 需求池 ×7 + 依赖/删除恢复/评论/工时")
        active_plan = [
            ("pid-tuning", "固件 PID 温控算法调优", "feature", "urgent", "npi_fw", "npi_qa", "20", "2026-10-24",
             "目标控温精度 ±0.5°C,超调 ≤1.5°C。当前超调 1.8°C,继续整定积分分离与死区补偿参数。"),
            ("ota-design", "OTA 升级方案设计", "design", "high", "npi_fw", "npi_pm", "16", "2026-10-30",
             "双分区 AB 升级 + 断点续传 + 回滚保护。依赖 PID 调优冻结后定稿升级包格式。"),
            ("display-driver", "显示屏驱动适配与亮度校准", "feature", "medium", "npi_fw", "npi_ee", "12", "2026-10-27",
             "段码屏驱动适配,自动亮度按环境光标定,夜间模式亮度上限 30%。"),
            ("mold-quote", "外壳模具报价评估与 DFM 反馈", "chore", "medium", "npi_struct", "npi_mfg", "10", "2026-10-29",
             "三家模具厂报价比对;DFM 反馈:脱模斜度 1.5°、壁厚均匀化、卡扣根部圆角。"),
            ("sensor-compare", "传感器选型对比测试", "improvement", "high", "npi_ee", "npi_qa", "14", "2026-10-25",
             "NTC vs PT1000 精度与成本对比实测,输出选型建议,结论进 BOM V1.2。"),
            ("evt-assembly", "EVT 样机组装与整机调试", "feature", "high", "npi_mfg", "npi_struct", "16", "2026-10-26",
             "首批 5 台 EVT 样机组装,记录装配工时与不良项,输出试产工艺初稿。"),
        ]
        active_tasks = {}
        for slug, title, ttype, prio, assignee, reviewer, est, due, desc in active_plan:
            task, created = ensure_task(tokens[assignee], slug, {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "estimated_hours": est, "due_at": due + "T09:00:00Z",
                "period_ids": evt_period_ids,
            })
            active_tasks[slug] = (task, created)
            move(tokens[assignee], task["task_key"], sid["EVT 工程验证"],
                 [sid["需求池"], sid["EVT 工程验证"]])
            if created:
                ok(f"任务 {task['task_key']} {title} → EVT 工程验证")

        todo_plan = [
            ("dvt-plan", "DVT 测试计划编制", "docs", "high", "npi_qa", "npi_pm", "DVT 设计冻结", "2026-11-06",
             "依据 EVT 问题清单编制 DVT 全项测试计划:高低温循环、盐雾、按键寿命、淋雨、ESD。"),
            ("pvt-line", "PVT 产线工位规划与节拍平衡", "feature", "medium", "npi_mfg", "npi_pm", "PVT 放行", "2026-11-20",
             "规划 12 工位 U 型线,目标节拍 45s;瓶颈工位(烧录 + 老化)双工位配置。"),
            ("launch-review", "量产放行评审会", "chore", "urgent", "npi_pm", "npi_qa", "量产 SOP", "2026-12-28",
             "量产放行终审:PVT 报告、良率数据、物料齐套、售后预案,签发量产放行单。"),
            ("packaging", "包装设计与运输跌落方案", "design", "medium", "npi_struct", "npi_mfg", None, "2026-11-13",
             "彩盒 + 内托缓冲结构设计,按 ISTA 1A 做运输跌落验证方案。"),
            ("cost-review", "目标成本核算与降本方案", "improvement", "high", "npi_pm", "npi_mfg", None, "2026-11-10",
             "对照目标成本 ¥85:当前 BOM ¥92,列出继电器/显示屏/电源模块三项降本路径。"),
            ("cloud-app", "云端联调与 App 配网对接", "feature", "high", "npi_fw", "npi_ee", None, "2026-11-17",
             "MQTT 接入 + SmartConfig 配网联调,App 端温控曲线与定时策略联调。"),
            ("user-manual", "用户手册与快速指南编写", "docs", "low", "npi_qa", "npi_pm", None, "2026-12-04",
             "中英文用户手册 + 快速上手指南,安规警示语按认证要求核对。"),
        ]
        for slug, title, ttype, prio, assignee, reviewer, ms, due, desc in todo_plan:
            payload = {
                "title": title, "description": desc, "priority": prio, "task_type": ttype,
                "assignee_id": user_ids[assignee], "reviewer_id": user_ids[reviewer],
                "due_at": due + "T09:00:00Z",
                # 项目存在开放周期时根任务必须关联周期: 11 月内到期的挂 DVT 冲刺,12 月的挂 PVT 冲刺
                "period_ids": [periods["PVT 试产冲刺"] if due >= "2026-12" else periods["DVT 验证冲刺"]],
            }
            if ms:
                payload["milestone_id"] = milestones[ms]
            task, created = ensure_task(tokens[assignee], slug, payload)
            if created:
                ok(f"任务 {task['task_key']} {title} → 需求池")

        # 依赖: PCB Layout ← 原理图(已满足);OTA ← PID 调优(未满足,阻塞展示)
        ensure_dependency(pm, done_tasks["pcb-layout"]["task_key"], done_tasks["schematic-review"]["task_key"])
        ensure_dependency(pm, active_tasks["ota-design"][0]["task_key"], active_tasks["pid-tuning"][0]["task_key"])
        ok("依赖: PCB Layout←原理图评审(已满足) / OTA←PID 调优(阻塞中)")

        # 删除 → 恢复叙事(仅本轮新建时重演,保证重跑幂等)
        log_task, created = ensure_task(tokens["npi_fw"], "log-mask", {
            "title": "日志脱敏工具开发", "description": "量产固件日志脱敏小工具:MAC/序列号哈希化,满足合规审计要求。",
            "priority": "low", "task_type": "feature",
            "assignee_id": user_ids["npi_fw"], "reviewer_id": user_ids["npi_pm"],
            "period_ids": evt_period_ids,
        })
        if created:
            api("POST", f"/tasks/{log_task['task_key']}/delete", tokens["npi_fw"],
                {"reason": "建错了需求归属,误删"})
            api("POST", f"/tasks/{log_task['task_key']}/restore", pm)
            ok(f"{log_task['task_key']} 日志脱敏工具: 韩笑误删 → 周启航恢复")

        # 评论与手动工时(仅任务本轮新建时写,避免重跑重复)
        comment_plan = [
            (evt_key, "npi_qa", True,
             "EMC 预扫在 30MHz 附近余量只有 2dB,建议电源入口加共模电感,DVT 前必须闭环。"),
            (active_tasks["pid-tuning"][0]["task_key"], "npi_ee", active_tasks["pid-tuning"][1],
             "目前超调 1.8°C,目标 ≤1.5°C。建议把积分分离阈值再降一档试试。"),
            (done_tasks["struct-3d-print"]["task_key"], "npi_pm", True,
             "装配干涉问题已反馈模具厂,报价评估时请同步确认脱模斜度。"),
        ]
        if created:
            comment_plan.append((log_task["task_key"], "npi_pm", True,
                                 "任务已恢复。删除前请先确认没有关联任务和文档。"))
        for key, who, fresh, body in comment_plan:
            if fresh:
                api("POST", f"/tasks/{key}/comments", tokens[who], {"body": body})

        worklog_plan = [
            ("pid-tuning", "npi_fw", "2026-10-13", "6", "PID 参数整定:积分分离 + 死区补偿,超调降到 1.8°C"),
            ("evt-assembly", "npi_mfg", "2026-10-14", "8", "首批 5 台样机组装,2 台继电器焊点返修"),
            ("sensor-compare", "npi_ee", "2026-10-14", "4", "NTC vs PT1000 精度对比实测,PT1000 线性度更优"),
        ]
        for slug, who, day, hours, desc in worklog_plan:
            task, fresh = active_tasks[slug]
            if fresh:
                api("POST", "/work-logs", tokens[who], {
                    "task_key": task["task_key"], "work_date": day,
                    "hours": hours, "description": desc,
                })
        ok("评论 ×3 + 手动工时 ×3")

        step("8/8 项目文档(wiki ×4,正文引用真实任务编号)")
        k = {slug: t["task_key"] for slug, t in done_tasks.items()}
        k.update({slug: t[0]["task_key"] for slug, t in active_tasks.items()})
        k["evt"] = evt_key
        k["dvt"] = dvt_key
        sub_keys = {slug: s["task_key"] for slug, (s, _a) in evt_subs.items()}

        ensure_wiki(pm, pid, "NPI 新品导入总体流程", f"""# NPI 新品导入总体流程

    灵控 T1 智能温控面板按 **EVT → DVT → PVT → 量产** 四个阶段推进,每个阶段结束时过一次「阶段评审」质量门。

    ## 阶段定义

    | 阶段 | 目标 | 出口标准 |
    | --- | --- | --- |
    | EVT 工程验证 | 功能与性能达成 | 四项验证通过({k['evt']}) |
    | DVT 设计验证 | 环境与可靠性 | 可靠性全项通过({k['dvt']}) |
    | PVT 生产验证 | 制程与良率 | 产线节拍与良率达标 |
    | 量产 SOP | 放行量产 | 量产放行评审会签发 |

    ## 阶段门规则(系统已配置)

    1. **进评审必须填交接单「交付内容」**,出评审必须填「评审结果」;
    2. **子任务未全部完工,父任务不允许进评审**(拖拽会被拦截并留审计记录);
    3. 只有**项目经理或任务评审人**能把任务移入「已完成」,工时随完工自动登记。

    ## 关键里程碑

    EVT 出样(10-30)→ DVT 设计冻结(11-20)→ PVT 放行(12-15)→ 量产 SOP(12-31)。
    """)

        ensure_wiki(pm, pid, "EVT 阶段测试报告", f"""# EVT 阶段测试报告

    父任务: {k['evt']}(阶段评审中)

    ## 结论

    | 项目 | 任务 | 结果 |
    | --- | --- | --- |
    | 温升测试 | {sub_keys['evt-temp-rise']} | 通过,继电器触点最高 62°C(限值 85°C) |
    | EMC 预扫 | {sub_keys['evt-emc-pre']} | 有条件通过,30MHz 余量 2dB 不足,整改列入 DVT |
    | 跌落测试 | {sub_keys['evt-drop']} | 通过,6 面 3 棱 1 角跌落无结构损伤 |
    | 72h 老化 | {sub_keys['evt-aging']} | 通过,40°C 满载 72h 无故障,温漂 0.3°C |

    ## 遗留问题

    - EMC 30MHz 余量不足 → 电源入口加共模电感,DVT 前闭环;
    - PID 超调 1.8°C(目标 ≤1.5°C)→ {k['pid-tuning']} 继续整定。
    """)

        ensure_wiki(pm, pid, "研发转试产交接清单", f"""# 研发转试产交接清单

    进入 PVT 前,以下项必须全部齐套(参照 {k['pilot-bom']} 的齐套口径):

    - [ ] 原理图 / PCB Gerber 最终版归档({k['schematic-review']} / {k['pcb-layout']})
    - [ ] BOM 冻结版 + 第二供应商备选清单
    - [ ] 结构 2D/3D 图纸与模具 DFM 确认记录(见《T1 外壳 DFM 分析》)
    - [ ] 固件Release 版本 + 烧录工艺文件({k['pid-tuning']} / {k['ota-design']})
    - [ ] EVT/DVT 测试报告与遗留问题闭环证据
    - [ ] 产线工位规划与作业指导书初稿({k['evt-assembly']} 输出)

    > 交接单在系统内随任务流转:进「阶段评审」前先填交付内容,评审后回填结论。
    """)

        ensure_wiki(pm, pid, "T1 外壳 DFM 分析", f"""# T1 外壳 DFM 分析

    关联任务: {k['mold-quote']}(模具报价评估)、{k['struct-3d-print']}(3D 打印样验证)

    ## 材料与工艺

    - 面壳/底壳: PC+ABS,V0 阻燃;壁厚 2.2mm,局部减胶至 1.8mm 需加加强筋;
    - 按键: 硅胶包塑胶双色,行程 1.2mm(3D 打印样已确认手感)。

    ## DFM 反馈(已回传模具厂)

    1. 脱模斜度统一 1.5°,显示屏开窗处 2°;
    2. 壁挂卡扣根部 R0.5 圆角,防应力开裂;
    3. 螺丝柱加防爆筋,扭矩上限 0.6N·m。

    ## 风险

    - 面壳高光面易划伤 → 评估 IML 或加保护膜,量产前定案。
    """)
        ok("wiki ×4 就绪")

        # ---------------- 汇总 ----------------
        step("seed 完成 —— 演示数据总览")
        tasks = as_list(api("GET", f"/projects/{PROJECT_KEY}/tasks", pm))
        buckets = {}
        for t in tasks:
            name = next((n for n, i in sid.items() if i == t["status_id"]), "?")
            buckets[name] = buckets.get(name, 0) + 1
        for name, _cat in STATUS_PLAN:
            print(f"    {name}: {buckets.get(name, 0)} 个任务")
        ms = {m["name"]: m for m in as_list(api("GET", f"/projects/{PROJECT_KEY}/milestones", pm))}
        evt_ms = ms.get("EVT 出样", {})
        print(f"    里程碑 EVT 出样: {'已达成 ✓' if evt_ms.get('is_reached') else '未达成'} "
              f"({evt_ms.get('task_done', '?')}/{evt_ms.get('task_total', '?')})")

        print(f"""
    ==> 演示路线
        1. 看板六列: 需求池 → EVT → DVT → PVT → 阶段评审 → 已完成
        2. {evt_key}「EVT 阶段验证」: 评审中 + 交接单(交付内容已填,评审结果留空 → 现场评)
        3. {dvt_key}「DVT 阶段验证」: 现场拖进「阶段评审」→ 子任务门槛拦截(系统提示 + 审计留痕)
        4. 里程碑「EVT 出样」已自动达成;依赖、工时、评论、删除恢复记录齐全
        5. 审计日志: 搜 transition_rules / handover / task 可看阶段门全链路

    ==> 演示账号(密码统一 {DEMO_PASSWORD})
        npi_pm 周启航(项目经理)  npi_struct 沈毅(结构)  npi_ee 林致远(电子)
        npi_fw 韩笑(固件)      npi_qa 陈默(测试)      npi_mfg 赵拓(制造)
    """)
    _scene_main()


def main():
    ap = argparse.ArgumentParser(description="灌入演示场景数据")
    ap.add_argument("--scene", default="all", choices=SCENE_KEYS + ["all"],
                    help="场景 key，默认 all（按 PJ→GOV→CHG→RA→NPI 顺序）")
    args = ap.parse_args()
    if not ADMIN_PASSWORD:
        print("✗ 未找到管理员密码: 请设 ADMIN_PASSWORD 环境变量,或在 deploy/.env 里配置。")
        sys.exit(1)
    if not DEMO_PASSWORD:
        print("✗ 未找到演示账号密码: 请用 ./deploy/install.sh --with-demo，或设置 PROJECTY_DEMO_PASSWORD。")
        sys.exit(1)
    keys = SCENE_KEYS if args.scene == "all" else [args.scene]
    for key in keys:
        print(f"\n########## 场景 {key.upper()} ##########")
        globals()[f"run_{key}"]()
    print("\n==> 全部场景 seed 完成")


if __name__ == "__main__":
    main()
