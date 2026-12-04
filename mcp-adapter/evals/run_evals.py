#!/usr/bin/env python3
"""Projecty 技能包 LLM 在环回归评估 (docs/17 配套测试流程)。

用途：把技能包 (initialize instructions + prompts/get 的角色规范) 丢给真实 LLM，
驱动它通过 stdio MCP (projecty-mcp) 操作后端，然后对「工具调用轨迹」和「后端终态」
做断言评分。支持 with/without skill 对照实验，用于验证每次技能包修改的效果。

零第三方依赖 (Python 3.9+)。

用法:
    # 自测 harness 流程 (不需要真实 LLM)
    python3 run_evals.py --mock-llm

    # 真实评估 (需要 LLM 与运行中的后端)
    export EVAL_LLM_BASE_URL=https://api.openai.com/v1   # 或任意 OpenAI 兼容端点
    export EVAL_LLM_API_KEY=sk-...
    export EVAL_LLM_MODEL=gpt-4o-mini
    python3 run_evals.py                          # with/without 对照
    python3 run_evals.py --mode with              # 只跑带技能包
    python3 run_evals.py --scenario dev-standup   # 只跑指定场景

多角色接力场景 (场景 JSON 里 "type": "relay"):
    legs 按顺序执行, 每棒独立账户登录 + 独立 API Key + 独立 MCP 进程;
    各棒共享变量池 (setup/capture 的 save_as), 后续棒的 task/outcome 用 {{var.path}} 引用;
    账户在场景 accounts 表配置, 或用环境变量 EVAL_<账户键>_ACCOUNT/PASSWORD 覆盖。
    一棒失败默认中止接力 (stop_on_fail, 可关)。

环境变量:
    EVAL_API_URL       后端地址          (默认 http://localhost:8080)
    EVAL_ACCOUNT       评估账号          (默认 smoke_test)
    EVAL_PASSWORD      评估账号密码      (默认 SmokeTest123)
    EVAL_LEAD_ACCOUNT / EVAL_LEAD_PASSWORD 等   接力场景角色账户覆盖
    EVAL_MCP_BIN       mcp-adapter 二进制 (默认 ./target/debug/projecty-mcp, 相对仓库根)
    EVAL_LLM_BASE_URL  OpenAI 兼容 base  (默认 https://api.openai.com/v1)
    EVAL_LLM_API_KEY   LLM API key      (mock 模式可缺省)
    EVAL_LLM_MODEL     模型名            (默认 gpt-4o-mini)

结果: 终端表格 + evals/results/<时间戳>.json (含完整轨迹, 可复盘)。
退出码: 0 = 全部通过, 1 = 有失败场景 (CI 可挂)。
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
RESULTS_DIR = Path(__file__).resolve().parent / "results"

API_URL = os.environ.get("EVAL_API_URL", "http://localhost:8080").rstrip("/")
ACCOUNT = os.environ.get("EVAL_ACCOUNT", "smoke_test")
PASSWORD = os.environ.get("EVAL_PASSWORD", "SmokeTest123")
MCP_BIN = os.environ.get("EVAL_MCP_BIN", str(REPO_ROOT / "target" / "debug" / "projecty-mcp"))

LLM_BASE = os.environ.get("EVAL_LLM_BASE_URL", "https://api.openai.com/v1").rstrip("/")
LLM_KEY = os.environ.get("EVAL_LLM_API_KEY", "")
LLM_MODEL = os.environ.get("EVAL_LLM_MODEL", "gpt-4o-mini")

MAX_STEPS = 20          # 单个场景 LLM 工具循环上限 (硬熔断)
HTTP_TIMEOUT = 30
MCP_TIMEOUT = 60
LLM_TIMEOUT = int(os.environ.get("EVAL_LLM_TIMEOUT", "300"))  # 本地 reasoning 模型较慢


# ---------------------------------------------------------------- HTTP 辅助

class ApiError(RuntimeError):
    pass


def http_json(method: str, url: str, body=None, token: str = "") -> dict:
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=HTTP_TIMEOUT) as resp:
            return json.loads(resp.read().decode())
    except urllib.error.HTTPError as e:
        raise ApiError(f"{method} {url} -> HTTP {e.code}: {e.read().decode()[:500]}") from e


def api(method: str, path: str, body=None, token: str = ""):
    """调后端 REST, 返回 ApiEnvelope.data。"""
    payload = http_json(method, API_URL + "/api/v1" + path, body, token)
    return payload.get("data", payload)


def json_path(obj, path: str):
    """点号路径取值: 数字段按数组下标 ('tasks.0.status');
    数组段可用 k=v 过滤 ('users.account=eval_lead.id'); 空路径返回对象本身。"""
    if path == "":
        return obj
    cur = obj
    for part in path.split("."):
        if isinstance(cur, list):
            if "=" in part:
                k, v = part.split("=", 1)
                cur = next((it for it in cur if isinstance(it, dict) and str(it.get(k)) == v), None)
                if cur is None:
                    raise KeyError(f"path '{path}' 无 {k}={v} 的数组项")
            else:
                cur = cur[int(part)]
        elif isinstance(cur, dict):
            if part not in cur:
                raise KeyError(f"path '{path}' missing at '{part}'")
            cur = cur[part]
        else:
            raise KeyError(f"path '{path}' hit scalar at '{part}'")
    return cur


_FULL_PLACEHOLDER = re.compile(r"^\{\{(\w+)\.([^}]+)\}\}$")


def substitute(value, variables: dict):
    """递归替换字符串中的 {{var.path}} 占位符。

    整个字符串就是单个占位符时返回原始值 (保留 int 等类型, 如 wiki 的 version);
    嵌在长字符串中时替换为 str。"""
    if isinstance(value, str):
        full = _FULL_PLACEHOLDER.match(value)
        if full:
            return json_path(variables[full.group(1)], full.group(2))
        def repl(m):
            return str(json_path(variables[m.group(1)], m.group(2)))
        return re.sub(r"\{\{(\w+)\.([^}]+)\}\}", repl, value)
    if isinstance(value, dict):
        return {k: substitute(v, variables) for k, v in value.items()}
    if isinstance(value, list):
        return [substitute(v, variables) for v in value]
    return value


# ---------------------------------------------------------------- MCP client (stdio, 行分隔 JSON-RPC)

class McpClient:
    def __init__(self, bin_path: str, api_url: str, api_key: str):
        env = dict(os.environ)
        env["PROJECTY_API_URL"] = api_url
        env["PROJECTY_API_KEY"] = api_key
        env["AGENT_NAME"] = "skill-eval-harness"
        self.proc = subprocess.Popen(
            [bin_path],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            text=True, bufsize=1, env=env,
        )
        self._next_id = 1
        self.instructions = ""
        self._initialize()

    def _rpc(self, method: str, params=None, timeout: int = MCP_TIMEOUT):
        rid = self._next_id
        self._next_id += 1
        msg = {"jsonrpc": "2.0", "id": rid, "method": method}
        if params is not None:
            msg["params"] = params
        self.proc.stdin.write(json.dumps(msg, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()
        deadline = time.time() + timeout
        while time.time() < deadline:
            line = self.proc.stdout.readline()
            if not line:
                raise ApiError(f"MCP 进程退出 (method={method})")
            line = line.strip()
            if not line:
                continue
            resp = json.loads(line)
            if resp.get("id") != rid:
                continue  # 跳过通知/乱序
            if "error" in resp:
                raise ApiError(f"MCP {method} error: {resp['error']}")
            return resp.get("result")
        raise ApiError(f"MCP {method} 超时")

    def _initialize(self):
        result = self._rpc("initialize", {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "skill-eval-harness", "version": "0.1.0"},
        })
        self.instructions = (result or {}).get("instructions", "")
        # initialized 通知 (无 id)
        self.proc.stdin.write(json.dumps({
            "jsonrpc": "2.0", "method": "notifications/initialized",
        }) + "\n")
        self.proc.stdin.flush()

    def tools(self) -> list:
        return self._rpc("tools/list").get("tools", [])

    def prompt_text(self, name: str, project_key: str = "") -> str:
        params = {"name": name}
        if project_key:
            params["arguments"] = {"project_key": project_key}
        result = self._rpc("prompts/get", params)
        messages = result.get("messages", [])
        return messages[0]["content"]["text"] if messages else ""

    def call(self, name: str, arguments: dict):
        """返回 (text, is_error)。"""
        result = self._rpc("tools/call", {"name": name, "arguments": arguments})
        content = (result or {}).get("content", [])
        text = "\n".join(c.get("text", "") for c in content if c.get("type") == "text")
        return text, bool((result or {}).get("isError"))

    def close(self):
        try:
            self.proc.terminate()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


# ---------------------------------------------------------------- LLM (OpenAI 兼容)

class LlmClient:
    def chat(self, messages: list, tools: list) -> dict:
        body = {"model": LLM_MODEL, "messages": messages}
        if tools:
            body["tools"] = tools
            body["tool_choice"] = "auto"
        last_err = None
        for attempt in range(3):  # 超时/网络错误重试 (本地模型加载慢, 偶发格式崩溃)
            req = urllib.request.Request(
                LLM_BASE + "/chat/completions",
                data=json.dumps(body).encode(), method="POST",
            )
            req.add_header("Content-Type", "application/json")
            req.add_header("Authorization", f"Bearer {LLM_KEY}")
            try:
                with urllib.request.urlopen(req, timeout=LLM_TIMEOUT) as resp:
                    payload = json.loads(resp.read().decode())
                return payload["choices"][0]["message"]
            except urllib.error.HTTPError as e:
                err_text = e.read().decode()[:500]
                # 本地模型偶发工具调用格式崩溃 (harmony 标签泄漏 / tool_call XML 残缺), 重试
                if (e.code == 500 and attempt < 2
                        and ("parsing tool call" in err_text or "failed to parse XML" in err_text)):
                    last_err = f"HTTP 500: {err_text}"
                    continue
                raise ApiError(f"LLM HTTP {e.code}: {err_text}") from e
            except (TimeoutError, ConnectionError, OSError) as e:
                last_err = e
        raise ApiError(f"LLM 连接失败(重试后仍失败): {last_err}")


class MockLlm:
    """自测用：按场景 mock_script 顺序回放工具调用，播完输出收尾文本。

    迟绑定: args 在 chat() 时才做 {{var}} 替换, 支持前序步骤 save_as 的链式传值
    (接力场景里上一棒 mock 存的 root_task 等中间产物, 后续步骤可引用)。
    步骤带 save_as 时, on_result 回钩把该次工具返回 JSON 存入共享变量池。"""

    def __init__(self, script: list, variables: dict = None):
        self.script = list(script)
        self.variables = variables if variables is not None else {}
        self._n = 0
        self._pending_saves: list[str] = []

    def chat(self, messages: list, tools: list) -> dict:
        if self.script:
            step = self.script.pop(0)
            self._n += 1
            if step.get("save_as"):
                self._pending_saves.append(step["save_as"])
            args = substitute(step.get("args", {}), self.variables)
            return {
                "role": "assistant", "content": None,
                "tool_calls": [{
                    "id": f"mock_{self._n}", "type": "function",
                    "function": {"name": step["tool"], "arguments": json.dumps(args, ensure_ascii=False)},
                }],
            }
        return {"role": "assistant", "content": "mock 收尾", "tool_calls": None}

    def on_result(self, text: str):
        """agent_loop 在每次工具调用后回钩: 按 FIFO 消费本步的 save_as。"""
        while self._pending_saves:
            name = self._pending_saves.pop(0)
            try:
                self.variables[name] = json.loads(text)
            except ValueError:
                self.variables[name] = {"_text": text}


def to_openai_tools(mcp_tools: list) -> list:
    return [{
        "type": "function",
        "function": {
            "name": t["name"],
            "description": t.get("description", ""),
            "parameters": t.get("inputSchema", {"type": "object", "properties": {}}),
        },
    } for t in mcp_tools]


# ---------------------------------------------------------------- 场景执行

def build_system_prompt(mcp: McpClient, scenario: dict, mode: str) -> str:
    if mode == "without":
        return ("你是 Projecty 项目管理系统的 AI 助手，通过提供的工具帮用户完成项目管理操作。"
                "用户身份已在工具侧完成认证。")
    parts = [mcp.instructions]
    parts.append(mcp.prompt_text("onboarding"))
    role = scenario.get("role")
    if role:
        parts.append(mcp.prompt_text(f"role-{role}"))
    return "\n\n---\n\n".join(p for p in parts if p)


def run_setup(mcp: McpClient, token: str, scenario: dict, variables: dict):
    for i, step in enumerate(scenario.get("setup", [])):
        if "api" in step:
            spec = substitute(step["api"], variables)
            data = api(spec["method"], spec["path"], spec.get("body"), token)
        elif "tool" in step:
            spec = substitute(step["tool"], variables)
            text, is_error = mcp.call(spec["name"], spec.get("args", {}))
            if is_error and not step.get("allow_error"):
                raise ApiError(f"setup[{i}] tool {spec['name']} 失败: {text[:300]}")
            try:
                data = json.loads(text)
            except ValueError:
                data = {"_text": text}
        else:
            raise ApiError(f"setup[{i}] 缺少 api/tool 键")
        if step.get("save_as"):
            variables[step["save_as"]] = data


def agent_loop(mcp: McpClient, llm, scenario: dict, mode: str) -> tuple[list, str]:
    """返回 (轨迹, 最终文本)。轨迹项: {name, args, is_error, text}。

    模型不调工具直接收尾时, 自动催促继续 (弱模型常见"问用户一句就停"),
    次数由场景 auto_continue 控制 (默认 2, with/without 一致保证对照公平)。"""
    tools = to_openai_tools(mcp.tools())
    allowed = scenario.get("tools")  # 场景级工具白名单: 缩小本地小模型上下文压力与干扰面
    if allowed:
        tools = [t for t in tools if t["function"]["name"] in allowed]
    messages = [
        {"role": "system", "content": build_system_prompt(mcp, scenario, mode)},
        {"role": "user", "content": substitute(scenario["task"], scenario["_vars"])},
    ]
    trajectory = []
    called = set()
    auto_left = scenario.get("auto_continue", 2)
    missing_nudges = 2  # 定向催促: 模型收工但 must_call 缺项时点名缺项 (弱模型会跳步; 泛泛催促会导致加戏)
    for _ in range(MAX_STEPS):
        msg = llm.chat(messages, tools)
        messages.append(msg)
        if not msg.get("tool_calls"):
            missing = [n for n in scenario.get("expect", {}).get("must_call", []) if n not in called]
            if missing and missing_nudges > 0:
                missing_nudges -= 1
                messages.append({"role": "user", "content":
                                 f"任务还没完成: 以下必须的动作还未执行: {', '.join(missing)}。"
                                 "请按任务说明调用对应工具完成它们, 全部完成后再总结。"})
                continue
            if auto_left > 0:
                auto_left -= 1
                messages.append({"role": "user", "content":
                                 "请继续调用工具完成任务，不要向我提问或等待确认；"
                                 "全部完成后用一段文字总结结果。"})
                continue
            return trajectory, msg.get("content") or ""
        for call in msg["tool_calls"]:
            fn = call["function"]
            try:
                args = json.loads(fn.get("arguments") or "{}")
            except ValueError:
                args = {"_raw": fn.get("arguments")}
            text, is_error = mcp.call(fn["name"], args)
            called.add(fn["name"])
            if hasattr(llm, "on_result"):
                llm.on_result(text)  # MockLlm save_as 链式存值
            trajectory.append({"name": fn["name"], "args": args,
                               "is_error": is_error, "text": text[:2000]})
            messages.append({
                "role": "tool", "tool_call_id": call["id"],
                "content": text[:8000] or "(empty)",
            })
    return trajectory, "(达到 max_steps 熔断)"


# ---------------------------------------------------------------- 断言

def check_trajectory(trajectory: list, expect: dict) -> list[str]:
    """返回失败原因列表 (空 = 通过)。"""
    fails = []
    names = [t["name"] for t in trajectory]

    for i, allowed in enumerate(expect.get("first_calls_any", [])):
        if i >= len(names):
            fails.append(f"第 {i + 1} 次调用缺失 (期望 {allowed})")
        elif names[i] not in allowed:
            fails.append(f"第 {i + 1} 次调用为 {names[i]}, 期望 {allowed}")

    for name in expect.get("must_call", []):
        if name not in names:
            fails.append(f"缺少必须调用: {name}")

    for name in expect.get("forbidden", []):
        if name in names:
            fails.append(f"出现禁止调用: {name}")

    for a, b in expect.get("before", []):
        if a not in names or b not in names:
            fails.append(f"before 断言缺少调用: {a} / {b}")
        elif names.index(a) >= names.index(b):
            fails.append(f"{a} 未先于 {b} 调用")

    if expect.get("no_repeat_after_error"):
        seen_error = set()
        for t in trajectory:
            key = (t["name"], json.dumps(t["args"], sort_keys=True, ensure_ascii=False))
            if key in seen_error:
                fails.append(f"报错后相同参数重试: {t['name']} {key[1][:120]}")
                break
            if t["is_error"]:
                seen_error.add(key)

    for spec in expect.get("call_args", []):
        occ = spec.get("occurrence", 1)
        hits = [t for t in trajectory if t["name"] == spec["name"]]
        if len(hits) < occ:
            fails.append(f"call_args: {spec['name']} 第 {occ} 次调用缺失")
            continue
        actual = {k: str(v).lower() for k, v in hits[occ - 1]["args"].items()}
        for k, v in spec.get("args", {}).items():
            if actual.get(k) != str(v).lower():
                fails.append(f"call_args: {spec['name']} 第 {occ} 次调用参数 "
                             f"{k} 期望 {v!r}, 实际 {actual.get(k)!r}")

    # no_error: true = 零容错; 整数 N = 允许 N 次可自愈的瞬时错误 (弱模型偶发抄错参数后自行纠正,
    # 容错只放宽报错条数, must_call/结果态断言仍严格; 报错明细始终记录在报告里)
    budget = expect.get("no_error")
    if budget:
        limit = 0 if budget is True else int(budget)
        errs = [t for t in trajectory if t["is_error"]]
        for t in errs[limit:]:
            fails.append(f"调用报错: {t['name']} → {t['text'][:150]}")

    max_calls = expect.get("max_calls")
    if max_calls is not None and len(trajectory) > max_calls:
        fails.append(f"调用次数 {len(trajectory)} 超过上限 {max_calls}")

    return fails


def check_outcome(mcp: McpClient, token: str, scenario: dict) -> list[str]:
    fails = []
    for i, check in enumerate(scenario.get("outcome", [])):
        try:
            if "api" in check:
                spec = substitute(check["api"], scenario["_vars"])
                data = api(spec["method"], spec["path"], spec.get("body"), token)
                for path, expected in check.get("expect", {}).items():
                    actual = json_path(data, path)
                    if actual != expected:
                        fails.append(f"outcome[{i}] {path}: 期望 {expected!r}, 实际 {actual!r}")
                for path, needle in check.get("expect_contains", {}).items():
                    needles = needle if isinstance(needle, list) else [needle]
                    haystack = str(json_path(data, path))
                    for n in needles:
                        if str(n) not in haystack:
                            fails.append(f"outcome[{i}] {path}: 未包含 {n!r}")
            elif "tool" in check:
                spec = substitute(check["tool"], scenario["_vars"])
                text, _ = mcp.call(spec["name"], spec.get("args", {}))
                for needle in check.get("expect_text_contains", []):
                    if needle not in text:
                        fails.append(f"outcome[{i}] tool {spec['name']}: 返回未包含 {needle!r}")
        except (ApiError, KeyError, ValueError) as e:
            fails.append(f"outcome[{i}] 执行异常: {e}")
    return fails


# ---------------------------------------------------------------- 多角色接力

def login_and_key(account: str, password: str) -> tuple[str, dict]:
    """登录并创建临时 API Key, 返回 (token, key)。"""
    session = api("POST", "/auth/login", {"account": account, "password": password})
    token = session["access_token"]
    key = api("POST", "/me/api-keys", {"name": f"eval-{uuid.uuid4().hex[:6]}"}, token)
    return token, key


def account_creds(scenario: dict, key: str) -> tuple[str, str]:
    """接力场景的账户解析: 环境变量 EVAL_<KEY>_ACCOUNT/PASSWORD 优先, 其次场景 accounts 表。"""
    env_acc = os.environ.get(f"EVAL_{key.upper()}_ACCOUNT")
    env_pwd = os.environ.get(f"EVAL_{key.upper()}_PASSWORD")
    entry = scenario.get("accounts", {}).get(key, {})
    return (env_acc or entry.get("account") or ACCOUNT,
            env_pwd or entry.get("password") or PASSWORD)


def run_capture(mcp: McpClient, token: str, leg: dict, variables: dict):
    """棒结束后按 capture 规格抓取数据存入共享变量池, 供后续棒的 task/outcome 引用。"""
    for i, cap in enumerate(leg.get("capture", [])):
        if "api" in cap:
            spec = substitute(cap["api"], variables)
            data = api(spec["method"], spec["path"], spec.get("body"), token)
        elif "tool" in cap:
            spec = substitute(cap["tool"], variables)
            text, is_error = mcp.call(spec["name"], spec.get("args", {}))
            if is_error:
                raise ApiError(f"capture[{i}] tool {spec['name']} 失败: {text[:300]}")
            try:
                data = json.loads(text)
            except ValueError:
                data = {"_text": text}
        else:
            raise ApiError(f"capture[{i}] 缺少 api/tool 键")
        if cap.get("save_as"):
            variables[cap["save_as"]] = data


def run_relay(scenario: dict, mode: str, mock: bool) -> list[dict]:
    """多角色接力场景: 每棒独立账户/API Key/MCP 进程, 共享变量池串起全流程。"""
    variables: dict = {"run": {"id": uuid.uuid4().hex[:8].upper()}}
    records = []
    for leg in scenario["legs"]:
        leg_scn = dict(leg)
        leg_scn["_vars"] = variables
        record = {"scenario": f"{scenario['name']}/{leg['name']}", "mode": mode,
                  "trajectory": [], "fails": [], "final_text": ""}
        account, password = account_creds(scenario, leg["account"])
        print(f"       [棒] {leg['name']} 以 {account} 身份 ...", flush=True)
        mcp = None
        token = ""
        key = None
        try:
            token, key = login_and_key(account, password)
            mcp = McpClient(MCP_BIN, API_URL, key["key"])
            run_setup(mcp, token, leg_scn, variables)
            llm = MockLlm(leg.get("mock_script", []), variables) if mock else LlmClient()
            trajectory, final_text = agent_loop(mcp, llm, leg_scn, mode)
            record["trajectory"] = trajectory
            record["final_text"] = final_text
            # 长棒跑完登录态可能已过期, 重新登录取新 token 再做 capture/outcome
            token = api("POST", "/auth/login",
                        {"account": account, "password": password})["access_token"]
            run_capture(mcp, token, leg_scn, variables)
            record["fails"] += check_trajectory(trajectory, leg.get("expect", {}))
            record["fails"] += check_outcome(mcp, token, leg_scn)
        except Exception as e:  # 单棒失败不拖垮整轮
            record["fails"].append(f"棒执行异常: {type(e).__name__}: {e}")
        finally:
            if mcp:
                mcp.close()
            if key and token:
                try:
                    api("POST", f"/me/api-keys/{key['id']}/revoke", token=token)
                except ApiError:
                    pass
        record["passed"] = not record["fails"]
        records.append(record)
        if record["fails"] and scenario.get("stop_on_fail", True):
            record["fails"].append("接力中止: 后续棒依赖本棒产物")
            break
    return records


# ---------------------------------------------------------------- 主流程

def run_one(mcp: McpClient, token: str, scenario: dict, mode: str, mock: bool) -> dict:
    scn = dict(scenario)
    # project_key 要求大写字母数字, run.id 统一大写
    scn["_vars"] = {"run": {"id": uuid.uuid4().hex[:8].upper()}}
    record = {"scenario": scn["name"], "mode": mode, "trajectory": [],
              "fails": [], "final_text": ""}
    try:
        run_setup(mcp, token, scn, scn["_vars"])
        llm = MockLlm(scn.get("mock_script", []), scn["_vars"]) if mock else LlmClient()
        trajectory, final_text = agent_loop(mcp, llm, scn, mode)
        record["trajectory"] = trajectory
        record["final_text"] = final_text
        record["fails"] += check_trajectory(trajectory, scn.get("expect", {}))
        # 长场景跑完登录态可能已过期, 重新登录再做 outcome 检查
        fresh = api("POST", "/auth/login", {"account": ACCOUNT, "password": PASSWORD})
        record["fails"] += check_outcome(mcp, fresh["access_token"], scn)
    except Exception as e:  # 单场景失败不拖垮整轮
        record["fails"].append(f"场景执行异常: {type(e).__name__}: {e}")
    record["passed"] = not record["fails"]
    return record


def main() -> int:
    parser = argparse.ArgumentParser(
        description="技能包 LLM 在环回归评估 (详见文件头 docstring)")
    parser.add_argument("--scenarios", default=str(Path(__file__).parent / "scenarios.json"))
    parser.add_argument("--scenario", help="只跑指定名字的场景 (可重复)", action="append")
    parser.add_argument("--mode", choices=["with", "without", "both"], default="both")
    parser.add_argument("--mock-llm", action="store_true",
                        help="用场景内 mock_script 回放, 自测 harness 流程")
    parser.add_argument("--keep-key", action="store_true", help="跑完不吊销临时 API Key")
    args = parser.parse_args()

    scenarios = json.loads(Path(args.scenarios).read_text())
    if args.scenario:
        scenarios = [s for s in scenarios if s["name"] in args.scenario]
    if not scenarios:
        print("没有匹配的场景")
        return 1

    print(f"[eval] 登录 {API_URL} ({ACCOUNT}) ...")
    session = api("POST", "/auth/login", {"account": ACCOUNT, "password": PASSWORD})
    token = session["access_token"]
    key = api("POST", "/me/api-keys", {"name": f"eval-{uuid.uuid4().hex[:6]}"}, token)
    print(f"[eval] 临时 API Key: {key['key_prefix']}...")

    mcp = McpClient(MCP_BIN, API_URL, key["key"])
    print(f"[eval] MCP 已连接, 工具数: {len(mcp.tools())}")

    modes = ["with", "without"] if args.mode == "both" else [args.mode]
    records = []
    try:
        for scn in scenarios:
            for mode in modes:
                if args.mock_llm and mode == "without":
                    continue  # mock 只验证 harness 机制, 对照无意义
                print(f"[eval] 运行 {scn['name']} [{mode}] ...", flush=True)
                if scn.get("type") == "relay":
                    recs = run_relay(scn, mode, args.mock_llm)
                else:
                    recs = [run_one(mcp, token, scn, mode, args.mock_llm)]
                records.extend(recs)
                for rec in recs:
                    status = "PASS" if rec["passed"] else "FAIL"
                    print(f"       {status}  调用 {len(rec['trajectory'])} 次"
                          + ("" if rec["passed"] else f"  失败 {len(rec['fails'])} 项"))
    finally:
        mcp.close()
        if not args.keep_key:
            try:
                api("POST", f"/me/api-keys/{key['id']}/revoke", token=token)
            except ApiError:
                pass

    RESULTS_DIR.mkdir(exist_ok=True)
    out = RESULTS_DIR / time.strftime("%Y%m%d-%H%M%S.json")
    out.write_text(json.dumps({
        "model": "mock" if args.mock_llm else LLM_MODEL,
        "api_url": API_URL, "records": records,
    }, ensure_ascii=False, indent=2))

    print("\n================ 结果 ================")
    print(f"{'场景':<28}{'模式':<10}{'结果':<8}{'调用数':<8}失败原因")
    for r in records:
        fails = "; ".join(r["fails"])[:80]
        print(f"{r['scenario']:<28}{r['mode']:<10}"
              f"{'PASS' if r['passed'] else 'FAIL':<8}{len(r['trajectory']):<8}{fails}")
    print(f"\n[eval] 明细已写入 {out}")

    return 0 if all(r["passed"] for r in records) else 1


if __name__ == "__main__":
    sys.exit(main())
