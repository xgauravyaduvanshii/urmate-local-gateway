#!/usr/bin/env python3
"""Claude Web sidecar for Urmate Local Gateway.

Clean-room service exposing the user's own claude.ai session through
OpenAI Chat/Responses and Anthropic Messages endpoints. Binds
127.0.0.1:8769 (CLAUDEWEB_PORT). Config from CLAUDEWEB_CONFIG or
config.json beside this script: {"cookie": "...", "timezone":
"Asia/Kolkata", "proxy": "", "org_id": ""}. The cookie may also come
from CLAUDEWEB_COOKIE; the proxy from CLAUDEWEB_PROXY / HTTPS_PROXY.
Secrets are never logged.

Protocol (cookie auth): GET /api/organizations -> organization id,
POST /api/organizations/{org}/chat_conversations {name, uuid} creates a
chat, POST .../chat_conversations/{chat}/completion
{prompt, timezone, model, attachments: [], files: []} streams SSE
events of type "completion" carrying text deltas, and the chat is
DELETEd afterwards so the account history stays clean.

claude.ai sits behind Cloudflare bot checks: plain urllib requests are
often challenged (HTTP 403). The `curl_cffi` package is therefore used
with Chrome TLS impersonation, which passes those checks far more
reliably. It is NOT assumed to be installed (a clean Windows machine
has no curl_cffi, which used to mean a bare HTTP 403): on first start
the sidecar auto-installs it, consent-free and local-only, into a
private vendor directory — from wheels bundled beside this script
(`wheels/`, staged into the desktop installer) when present, otherwise
from PyPI — via `pip install --target <vendor dir> curl_cffi`. Nothing
is installed system-wide. The install runs in a background thread so
the sidecar binds its port immediately (the gateway kills a sidecar
that does not listen within 8s); the first chat request waits for the
install to finish instead of falling back to urllib and hitting
Cloudflare. If the install fails (e.g. no network) the sidecar still
works via urllib and reports a clear, actionable error. Set
CLAUDEWEB_NO_AUTO_INSTALL=1 to opt out. An optional proxy (config
"proxy" or CLAUDEWEB_PROXY / HTTPS_PROXY) is honoured by both
transports and by the pip install.

Owner: Gaurav Kumar Yadav — urmate.tech, MIT.
"""
from __future__ import annotations
import argparse, importlib, json, os, re, shutil, subprocess, sys
import threading, time, urllib.error, urllib.request, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

# --- curl_cffi transport bootstrap -------------------------------------
# State is reported on /health as counts/status only (never paths,
# never pip output, which could echo a proxy URL).
_CURL_LOCK = threading.Lock()
_curl_requests = None          # curl_cffi.requests module, once loaded
_curl_state = "missing"        # available|missing|installing|failed|disabled
_curl_source = "none"          # system|vendor|bundled-wheels|pypi|none
_curl_detail = ""              # short status category, e.g. "pip-exit-1"
_curl_thread = None
_curl_attempted = False        # one auto-install attempt per process

def _env_seconds(name, default, lo, hi):
    try:
        return max(lo, min(hi, float(os.environ.get(name, default))))
    except (TypeError, ValueError):
        return float(default)

def _script_dir():
    return Path(__file__).resolve().parent

def _vendor_candidates():
    """Private dirs curl_cffi may live in / be installed into, in order.

    CLAUDEWEB_VENDOR_DIR wins. Next the config dir's ``vendor/`` (the
    gateway sets CLAUDEWEB_CONFIG under ~/.urmate-gateway/claudeweb/,
    which is user-writable and survives app updates — the install dir
    may be read-only, e.g. a signed macOS bundle). Last, ``vendor/``
    beside this script, which is where a standalone run installs.
    """
    out = []
    env_dir = os.environ.get("CLAUDEWEB_VENDOR_DIR", "").strip()
    if env_dir:
        out.append(Path(env_dir))
    config = os.environ.get("CLAUDEWEB_CONFIG", "").strip()
    if config:
        out.append(Path(config).expanduser().parent / "vendor")
    out.append(_script_dir() / "vendor")
    seen, unique = set(), []
    for p in out:
        key = str(p)
        if key not in seen:
            seen.add(key); unique.append(p)
    return unique

def _bundled_wheels():
    """(dir, wheel_count) for wheels staged beside the script, else
    (None, 0). CLAUDEWEB_WHEELS_DIR overrides the location."""
    env_dir = os.environ.get("CLAUDEWEB_WHEELS_DIR", "").strip()
    wheels = Path(env_dir) if env_dir else _script_dir() / "wheels"
    try:
        count = sum(1 for _ in wheels.glob("*.whl")) if wheels.is_dir() else 0
    except OSError:
        count = 0
    return (wheels, count) if count else (None, 0)

def _purge_curl_modules():
    for name in [n for n in sys.modules
                 if n == "curl_cffi" or n.startswith("curl_cffi.")]:
        sys.modules.pop(name, None)

def _import_curl():
    """curl_cffi.requests or None; purges partial imports on failure."""
    try:
        from curl_cffi import requests as module
        return module
    except Exception:
        _purge_curl_modules()
        return None

def _try_existing_curl():
    """Import curl_cffi from the system or a previous vendor install.
    Import-time only: never installs (importing this module, e.g. in
    tests, must not touch the network or disk)."""
    global _curl_requests, _curl_state, _curl_source
    module = _import_curl()
    if module is not None:
        _curl_requests, _curl_state, _curl_source = module, "available", "system"
        return True
    for candidate in _vendor_candidates():
        if not (candidate / "curl_cffi").is_dir():
            continue
        sys.path.insert(0, str(candidate))
        importlib.invalidate_caches()
        module = _import_curl()
        if module is not None:
            _curl_requests = module
            _curl_state, _curl_source = "available", "vendor"
            return True
        # Wrong-platform/stale vendor copy: do not let it shadow a
        # fresh install into another candidate dir.
        try: sys.path.remove(str(candidate))
        except ValueError: pass
    return False

def _writable_dir(path):
    try:
        path.mkdir(parents=True, exist_ok=True)
        probe = path / ".write-probe"
        probe.write_text("ok")
        probe.unlink()
        return True
    except OSError:
        return False

def _pip_env():
    env = dict(os.environ)
    env["PIP_DISABLE_PIP_VERSION_CHECK"] = "1"
    env["PIP_NO_INPUT"] = "1"
    # A configured proxy may be the only way out; hand it to pip via
    # the environment (not argv, where it would show in process lists).
    try:
        proxy = load_config().get("proxy", "")
    except Exception:
        proxy = ""
    if proxy and not (env.get("HTTPS_PROXY") or env.get("https_proxy")):
        env["HTTPS_PROXY"] = env["https_proxy"] = proxy
    return env

def _run_pip(args, runner, timeout):
    """Run one pip command; return (ok, status_category). Raw pip
    output is deliberately discarded — it can echo index/proxy URLs."""
    cmd = [sys.executable, "-m", "pip"] + args
    try:
        result = runner(cmd, capture_output=True, text=True,
                        timeout=timeout, env=_pip_env())
    except subprocess.TimeoutExpired:
        return False, "timeout"
    except OSError:
        return False, "spawn-error"
    if result.returncode == 0:
        return True, "ok"
    output = (getattr(result, "stderr", "") or "") + \
             (getattr(result, "stdout", "") or "")
    if "No module named pip" in output:
        return False, "no-pip"
    return False, f"pip-exit-{result.returncode}"

def _pip_install(target, wheels_dir, runner, timeout):
    """pip install --target <target> curl_cffi (offline from
    wheels_dir when given). Bootstraps pip via ensurepip once if the
    interpreter has none. Returns (ok, status_category)."""
    args = ["install", "--target", str(target), "--no-input",
            "--disable-pip-version-check"]
    if wheels_dir is not None:
        args += ["--no-index", "--find-links", str(wheels_dir)]
    args.append(os.environ.get("CLAUDEWEB_CURL_SPEC", "curl_cffi"))
    ok, detail = _run_pip(args, runner, timeout)
    if ok or detail != "no-pip":
        return ok, detail
    # Interpreter without pip (some Windows installs): bootstrap it
    # into the user site, then retry the install exactly once.
    try:
        boot = runner([sys.executable, "-m", "ensurepip", "--upgrade"],
                      capture_output=True, text=True,
                      timeout=timeout, env=_pip_env())
    except (subprocess.TimeoutExpired, OSError):
        return False, "no-pip"
    if boot.returncode != 0:
        return False, "no-pip"
    return _run_pip(args, runner, timeout)

def _default_importer(target):
    sys.path.insert(0, str(target))
    importlib.invalidate_caches()
    module = _import_curl()
    if module is None:
        try: sys.path.remove(str(target))
        except ValueError: pass
    return module

def _install_worker(runner, importer, candidates, wheels):
    global _curl_requests, _curl_state, _curl_source, _curl_detail
    started = time.time()
    timeout = _env_seconds("CLAUDEWEB_CURL_INSTALL_TIMEOUT", 180, 10, 900)
    wheels_dir, wheel_count = wheels
    target = next((c for c in candidates if _writable_dir(c)), None)
    if target is None:
        with _CURL_LOCK:
            _curl_state, _curl_detail = "failed", "no-writable-vendor-dir"
        print("[claudeweb] curl_cffi auto-install failed: "
              "no writable vendor dir; using urllib fallback", flush=True)
        return
    attempts = []
    if wheels_dir is not None:
        attempts.append(("bundled-wheels", wheels_dir))
    attempts.append(("pypi", None))
    detail = "unknown"
    for source, source_wheels in attempts:
        print(f"[claudeweb] curl_cffi missing; installing into local "
              f"vendor dir from {source}"
              + (f" ({wheel_count} bundled wheels)" if source_wheels else "")
              + " ...", flush=True)
        ok, detail = _pip_install(target, source_wheels, runner, timeout)
        if not ok:
            print(f"[claudeweb] curl_cffi install from {source} failed "
                  f"({detail})", flush=True)
            continue
        module = importer(target)
        if module is not None:
            with _CURL_LOCK:
                _curl_requests = module
                _curl_state, _curl_source, _curl_detail = \
                    "available", source, "ok"
            print(f"[claudeweb] curl_cffi ready via {source} "
                  f"({time.time() - started:.0f}s); Chrome impersonation on",
                  flush=True)
            return
        detail = "import-failed"
        print("[claudeweb] curl_cffi installed but import failed; "
              "removing partial vendor copy", flush=True)
        # A broken/partial copy must not shadow the next attempt or a
        # future start. Only known package dirs inside our target.
        for name in ("curl_cffi",):
            shutil.rmtree(target / name, ignore_errors=True)
        for dist_info in target.glob("curl_cffi-*.dist-info"):
            shutil.rmtree(dist_info, ignore_errors=True)
    with _CURL_LOCK:
        _curl_state, _curl_detail = "failed", detail
    print(f"[claudeweb] curl_cffi auto-install failed ({detail}); "
          f"using urllib fallback — claude.ai may return HTTP 403. "
          f"Check network/proxy and restart the sidecar to retry, or "
          f"install manually: pip install curl_cffi", flush=True)

def ensure_curl_cffi(wait_seconds=0, runner=None, importer=None,
                     candidates=None, wheels=None):
    """Make sure the impersonation transport is loaded.

    Starts the one-per-process background auto-install if curl_cffi is
    missing, then waits up to ``wait_seconds`` for it. Returns True
    when curl_cffi is usable. Never raises.
    """
    global _curl_state, _curl_detail, _curl_thread, _curl_attempted
    if _curl_requests is not None:
        return True
    if os.environ.get("CLAUDEWEB_NO_AUTO_INSTALL", "").strip() in \
            ("1", "true", "yes"):
        with _CURL_LOCK:
            if _curl_requests is None:
                _curl_state, _curl_detail = "disabled", "opted-out"
        return False
    with _CURL_LOCK:
        if _curl_requests is not None:
            return True
        if _curl_thread is None and not _curl_attempted:
            _curl_attempted = True
            _curl_state, _curl_detail = "installing", ""
            _curl_thread = threading.Thread(
                target=_install_worker,
                args=(runner or subprocess.run,
                      importer or _default_importer,
                      candidates if candidates is not None
                      else _vendor_candidates(),
                      wheels if wheels is not None else _bundled_wheels()),
                name="claudeweb-curl-install", daemon=True)
            _curl_thread.start()
        thread = _curl_thread
    if thread is not None and wait_seconds > 0:
        thread.join(wait_seconds)
    return _curl_requests is not None

def curl_status():
    """Health-report view: status/source categories only."""
    return {"curl_cffi_available": _curl_requests is not None,
            "curl_cffi_status": _curl_state,
            "curl_cffi_source": _curl_source}

_try_existing_curl()

PORT = int(os.environ.get("CLAUDEWEB_PORT", "8769"))

# Current claude.ai picker. ``id`` is the gateway-facing model id;
# ``upstream_id`` is the model string sent to claude.ai (hyphenated
# version, best-effort — the web picker does not publish API ids, and
# plan gating is enforced upstream). ``plan_badge`` is display metadata
# for pickers, not an entitlement check.
EFFORT_LEVELS = ["low", "medium", "high", "extra", "max"]
MODEL_CATALOG = [
    {"id": "claude-sonnet-5.6", "display_name": "Sonnet 5.6",
     "family": "sonnet", "version": "5.6", "plan_badge": "Pro",
     "default": True, "aliases": ["claude-sonnet-4", "claude-3-7-sonnet",
     "claude-3.7-sonnet", "claude-3-5-sonnet", "claude-3.5-sonnet",
     "claude-sonnet-5-6"]},
    {"id": "claude-haiku-5.5", "display_name": "Haiku 5.5",
     "family": "haiku", "version": "5.5", "plan_badge": "Free",
     "aliases": ["claude-3-5-haiku", "claude-3.5-haiku",
     "claude-haiku-5-5"]},
    {"id": "claude-fable-5.2", "display_name": "Fable 5.2",
     "family": "fable", "version": "5.2", "plan_badge": "Max",
     "aliases": ["claude-fable-5-2"]},
    {"id": "claude-fable-5.1", "display_name": "Fable 5.1",
     "family": "fable", "version": "5.1", "plan_badge": "Max",
     "aliases": ["claude-fable-5-1"]},
    {"id": "claude-fable-5", "display_name": "Fable 5",
     "family": "fable", "version": "5", "plan_badge": "Max",
     "aliases": []},
    {"id": "claude-opus-5.6", "display_name": "Opus 5.6",
     "family": "opus", "version": "5.6", "plan_badge": "Max",
     "aliases": ["claude-opus-4", "claude-opus-5-6"]},
    {"id": "claude-opus-5.5", "display_name": "Opus 5.5",
     "family": "opus", "version": "5.5", "plan_badge": "Max",
     "aliases": ["claude-opus-5-5"]},
    {"id": "claude-opus-5", "display_name": "Opus 5",
     "family": "opus", "version": "5", "plan_badge": "Max",
     "aliases": []},
    {"id": "claude-opus-4.8", "display_name": "Opus 4.8",
     "family": "opus", "version": "4.8", "plan_badge": "Max",
     "aliases": ["claude-opus-4-8"]},
    {"id": "claude-opus-4.7", "display_name": "Opus 4.7",
     "family": "opus", "version": "4.7", "plan_badge": "Max",
     "aliases": ["claude-opus-4-7"]},
    {"id": "claude-opus-4.6", "display_name": "Opus 4.6",
     "family": "opus", "version": "4.6", "plan_badge": "Pro",
     "aliases": ["claude-opus-4-6"]},
    {"id": "claude-opus-3", "display_name": "Opus 3",
     "family": "opus", "version": "3", "plan_badge": "Pro",
     "aliases": ["claude-3-opus"]},
]
for _spec in MODEL_CATALOG:
    _spec.setdefault("default", False)
    _spec["upstream_id"] = _spec["id"].replace(".", "-")
    _spec["effort_levels"] = list(EFFORT_LEVELS)
MODELS = [spec["id"] for spec in MODEL_CATALOG]
DEFAULT_MODEL = MODELS[0]  # claude-sonnet-5.6
MODEL_ALIASES = {alias: spec["id"] for spec in MODEL_CATALOG
                 for alias in spec["aliases"]}
_SPECS = {spec["id"]: spec for spec in MODEL_CATALOG}

def normalize_effort(value):
    """Canonical effort level name, or '' when unset/unknown."""
    text = str(value or "").strip().lower()
    if text in EFFORT_LEVELS:
        return text
    return {"minimal": "low", "none": "low", "xhigh": "extra",
            "extra-high": "extra", "maximum": "max"}.get(text, "")

def extract_effort(payload):
    """Effort from reasoning_effort / reasoning.effort / effort /
    output_config.effort / thinking budget, in that order."""
    if not isinstance(payload, dict):
        return ""
    for key in ("reasoning_effort", "effort"):
        effort = normalize_effort(payload.get(key))
        if effort:
            return effort
    for key in ("reasoning", "output_config"):
        nested = payload.get(key)
        if isinstance(nested, dict):
            effort = normalize_effort(nested.get("effort"))
            if effort:
                return effort
    thinking = payload.get("thinking")
    if isinstance(thinking, dict):
        if thinking.get("type") == "disabled":
            return "low"
        budget = thinking.get("budget_tokens")
        if isinstance(budget, (int, float)):
            return ("low" if budget <= 2048 else "medium" if budget <= 8192
                    else "high" if budget <= 32768 else "extra")
    return ""

def resolve_model(model_id=None, effort=""):
    """Resolve a model id/legacy alias plus optional effort.

    Accepts an ``@effort=low|medium|high|extra|max`` suffix (``@think=``
    too). Returns ``{id, upstream_id, effort, spec}``; unknown ids pass
    through unchanged (as before) so newer upstream models still work.
    """
    raw = str(model_id or "").strip() or DEFAULT_MODEL
    suffix_effort = ""
    match = re.match(r"^(.+?)@(?:effort|think)=([a-z-]+)$", raw, re.I)
    if match:
        raw, suffix_effort = match.group(1), normalize_effort(match.group(2))
    canonical = raw if raw in _SPECS else MODEL_ALIASES.get(raw, raw)
    spec = _SPECS.get(canonical)
    return {"id": canonical,
            "upstream_id": spec["upstream_id"] if spec else canonical,
            "effort": suffix_effort or normalize_effort(effort),
            "spec": spec}

def model_metadata(spec):
    return {"id": spec["id"], "object": "model", "owned_by": "claudeweb",
            "display_name": spec["display_name"], "family": spec["family"],
            "version": spec["version"], "plan_badge": spec["plan_badge"],
            "default": spec["default"],
            "effort_levels": spec["effort_levels"],
            "aliases": list(spec["aliases"])}
BASE = "https://claude.ai"
# Default UA is Windows Chrome: most desktop installs are Windows and
# cf_clearance is bound to the UA that earned it. The extension syncs
# the real browser UA (config "user_agent") which always wins.
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")

def impersonate_target(ua):
    """curl_cffi impersonate profile closest to the UA's Chrome major."""
    m = re.search(r"Chrome/(\d+)", ua or "")
    major = int(m.group(1)) if m else 131
    for known in (136, 133, 131, 128, 124, 123, 120, 119, 116):
        if major >= known:
            return f"chrome{known}"
    return "chrome116"

def ua_headers(ua):
    m = re.search(r"Chrome/(\d+)", ua or "")
    major = m.group(1) if m else "131"
    platform = ('"Windows"' if "Windows" in ua else
                '"macOS"' if "Macintosh" in ua else '"Linux"')
    return {"sec-ch-ua": f'"Chromium";v="{major}", "Google Chrome";v="{major}", "Not.A/Brand";v="99"',
            "sec-ch-ua-mobile": "?0", "sec-ch-ua-platform": platform}
CLOUDFLARE_HINT = ("claude.ai blocked the request (Cloudflare check or expired "
                   "session). Re-sync claude.ai cookies via the extension "
                   "and/or set a proxy (CLAUDEWEB_PROXY).")

def diagnostics():
    """Names/status only — never cookie or token values."""
    cfg = load_config()
    names = sorted({p.split("=", 1)[0].strip() for p in cfg["cookie"].split(";")
                    if "=" in p})
    return {**curl_status(), "curl_cffi_detail": _curl_detail,
            "cookie_names": names,
            "cf_clearance_present": "cf_clearance" in names,
            "session_key_present": "sessionKey" in names,
            "user_agent_synced": bool(cfg["user_agent"] != UA),
            "impersonate": impersonate_target(cfg["user_agent"])}

def cloudflare_hint():
    """Actionable 401/403 hint matching the transport state."""
    d = diagnostics()
    diag = (f" [diagnostics: transport={d['curl_cffi_status']}/"
            f"{d['curl_cffi_source']}, impersonate={d['impersonate']}, "
            f"cf_clearance={'yes' if d['cf_clearance_present'] else 'NO'}, "
            f"sessionKey={'yes' if d['session_key_present'] else 'NO'}, "
            f"browser UA synced={'yes' if d['user_agent_synced'] else 'NO'}]")
    if _curl_requests is not None:
        return CLOUDFLARE_HINT + diag
    if _curl_state == "installing":
        return ("claude.ai blocked the request (Cloudflare check). The "
                "Chrome-impersonation transport (curl_cffi) is still "
                "auto-installing locally; retry in a minute. " +
                CLOUDFLARE_HINT + diag)
    if _curl_state == "disabled":
        return ("claude.ai blocked the request (Cloudflare check) and the "
                "curl_cffi auto-install is disabled "
                "(CLAUDEWEB_NO_AUTO_INSTALL). Install it manually with "
                "`pip install curl_cffi` or unset that variable and "
                "restart the sidecar. " + CLOUDFLARE_HINT + diag)
    return ("claude.ai blocked the request (Cloudflare check) and the "
            "Chrome-impersonation transport (curl_cffi) is unavailable: "
            f"its local auto-install failed ({_curl_detail or _curl_state}), "
            "usually no network/proxy access to PyPI. Check the "
            "connection and restart the sidecar to retry, or install "
            "manually with `pip install curl_cffi`. " + CLOUDFLARE_HINT + diag)

class ApiError(Exception):
    def __init__(self, status, message, code="claude_web_error"):
        self.status, self.message, self.code = status, message, code

def load_config():
    p = Path(os.environ.get("CLAUDEWEB_CONFIG",
                            Path(__file__).with_name("config.json")))
    cfg = {}
    if p.is_file():
        try: cfg = json.loads(p.read_text())
        except Exception: cfg = {}
    proxy = (os.environ.get("CLAUDEWEB_PROXY") or cfg.get("proxy", "")
             or os.environ.get("HTTPS_PROXY")
             or os.environ.get("https_proxy", ""))
    return {
        "cookie": os.environ.get("CLAUDEWEB_COOKIE", cfg.get("cookie", "")),
        "timezone": os.environ.get("CLAUDEWEB_TIMEZONE",
                                   cfg.get("timezone", "Asia/Kolkata")),
        "proxy": proxy,
        "org_id": os.environ.get("CLAUDEWEB_ORG_ID", cfg.get("org_id", "")),
        "user_agent": os.environ.get("CLAUDEWEB_USER_AGENT", cfg.get("user_agent", "")) or UA,
    }

def extract_delta(obj):
    """Text delta from one completion SSE event ('' when not text)."""
    if not isinstance(obj, dict):
        return ""
    if obj.get("type") == "completion" and isinstance(obj.get("completion"), str):
        return obj["completion"]
    delta = obj.get("delta")
    if isinstance(delta, dict) and isinstance(delta.get("text"), str):
        return delta["text"]
    if isinstance(obj.get("text"), str) and obj.get("type") in ("text", "delta"):
        return obj["text"]
    return ""

def pick_org_id(data):
    """First organization uuid/id from a GET /api/organizations payload."""
    orgs = data if isinstance(data, list) else (data or {}).get("organizations") or []
    for org in orgs:
        if isinstance(org, dict) and (org.get("uuid") or org.get("id")):
            return str(org.get("uuid") or org.get("id"))
    return ""

def prompt_from_messages(messages):
    parts = []
    for m in messages or []:
        if not isinstance(m, dict): continue
        c = m.get("content", "")
        if isinstance(c, list):
            c = "".join(x.get("text", "") for x in c
                        if isinstance(x, dict)
                        and x.get("type") in ("text", "input_text"))
        if c: parts.append((m.get("role", "user"), str(c)))
    if len(parts) == 1: return parts[0][1]
    return "\n".join(f"[{r}] {t}" for r, t in parts)

def tool_instruction(tools):
    if not tools: return ""
    names = []
    for t in tools:
        f = t.get("function") or t
        if f.get("name"):
            names.append(f"{f['name']}: {str(f.get('description',''))[:200]} "
                         f"schema={json.dumps(f.get('parameters') or f.get('input_schema') or {})[:400]}")
    return ("\n\nYou may call tools. To call, reply with ONLY JSON: "
            '{"tool_calls":[{"name":"<name>","arguments":{...}}]}\nTools:\n'
            + "\n".join(names))

def parse_tool_calls(text):
    m = re.search(r"\{.*\}", text or "", re.S)
    if not m: return None
    try: obj = json.loads(m.group(0))
    except Exception: return None
    calls = obj.get("tool_calls")
    if not isinstance(calls, list) or not calls: return None
    out = []
    for c in calls:
        if isinstance(c, dict) and c.get("name"):
            args = c.get("arguments") or {}
            out.append({"id": "call_" + uuid.uuid4().hex[:12], "type": "function",
                        "function": {"name": c["name"],
                                     "arguments": args if isinstance(args, str)
                                     else json.dumps(args)}})
    return out or None

class _Response:
    """Uniform read/iterate wrapper over curl_cffi and urllib responses."""
    def __init__(self, raw, is_curl):
        self.raw, self.is_curl = raw, is_curl
    def __enter__(self): return self
    def __exit__(self, *a): self.close()
    def close(self):
        try: self.raw.close()
        except Exception: pass
    def read_all(self):
        if self.is_curl:
            return self.raw.content or b""
        return self.raw.read() or b""
    def iter_lines(self):
        if self.is_curl:
            for line in self.raw.iter_lines():
                yield line.decode("utf-8", "ignore") if isinstance(line, bytes) else str(line)
        else:
            for raw in self.raw:
                yield raw.decode("utf-8", "ignore")

class Client:
    def __init__(self):
        self.cfg = load_config()
        self._org_id = self.cfg["org_id"]
    def _headers(self, extra=None):
        h = {"User-Agent": self.cfg["user_agent"], "Cookie": self.cfg["cookie"],
             **ua_headers(self.cfg["user_agent"]),
             "Content-Type": "application/json", "Accept": "application/json",
             "Accept-Language": "en-US,en;q=0.9",
             "Origin": BASE, "Referer": BASE + "/",
             "anthropic-client-platform": "web_claude_ai",
             "anthropic-client-version": "1.0.0",
             "x-app-locale": "en-US"}
        h.update(extra or {})
        return h
    def _http_error(self, code):
        if code in (401, 403):
            raise ApiError(code, f"claude.ai returned HTTP {code}. {cloudflare_hint()}",
                           "claude_session_blocked")
        raise ApiError(502 if code >= 500 else code,
                       f"claude.ai returned HTTP {code}. Session may be "
                       "expired; re-sync cookies via the extension.")
    def _req(self, method, path, body=None, headers=None, stream=False):
        url = BASE + path
        h = self._headers(headers)
        if _curl_requests is None:
            ensure_curl_cffi(wait_seconds=_env_seconds(
                "CLAUDEWEB_CURL_WAIT_SECONDS", 120, 0, 600))
        if _curl_requests is not None:
            try:
                raw = _curl_requests.request(
                    method, url, headers=h,
                    data=json.dumps(body) if body is not None else None,
                    impersonate=impersonate_target(self.cfg["user_agent"]),
                    timeout=180, stream=stream,
                    proxies=({"http": self.cfg["proxy"],
                              "https": self.cfg["proxy"]}
                             if self.cfg["proxy"] else None))
            except Exception as e:
                raise ApiError(502, f"Could not reach claude.ai: {e}")
            if raw.status_code >= 400:
                code = raw.status_code
                try: raw.close()
                except Exception: pass
                self._http_error(code)
            return _Response(raw, True)
        req = urllib.request.Request(
            url, method=method,
            data=json.dumps(body).encode() if body is not None else None,
            headers=h)
        opener = urllib.request.build_opener(
            urllib.request.ProxyHandler(
                {"http": self.cfg["proxy"], "https": self.cfg["proxy"]}
                if self.cfg["proxy"] else {}))
        try:
            return _Response(opener.open(req, timeout=180), False)
        except urllib.error.HTTPError as e:
            self._http_error(e.code)
        except Exception as e:
            raise ApiError(502, f"Could not reach claude.ai: {e}. "
                                f"{cloudflare_hint()}")
    def org_id(self):
        if not self.cfg["cookie"]:
            raise ApiError(401, "Claude cookie is not configured. Sync "
                                "claude.ai cookies with the Urmate extension, "
                                "then retry.", "cookie_not_configured")
        if self._org_id: return self._org_id
        with self._req("GET", "/api/organizations") as r:
            data = json.loads(r.read_all() or b"[]")
        self._org_id = pick_org_id(data)
        if not self._org_id:
            raise ApiError(401, "No claude.ai organization found for this "
                                "session. Sign in at claude.ai and re-sync "
                                "cookies.", "no_organization")
        return self._org_id
    def chat(self, model, prompt, on_delta=None, effort=""):
        resolved = resolve_model(model, effort)
        org = self.org_id()
        chat_uuid = str(uuid.uuid4())
        with self._req("POST", f"/api/organizations/{org}/chat_conversations",
                       {"name": "", "uuid": chat_uuid}) as r:
            created = json.loads(r.read_all() or b"{}")
        chat_id = str(created.get("uuid") or created.get("id") or chat_uuid)
        body = {"prompt": prompt, "timezone": self.cfg["timezone"],
                "model": resolved["upstream_id"], "attachments": [],
                "files": []}
        if resolved["effort"]:
            # Best-effort: only sent when explicitly requested, so the
            # default request shape is unchanged.
            body["effort"] = resolved["effort"]
        text = ""
        try:
            with self._req("POST",
                           f"/api/organizations/{org}/chat_conversations/"
                           f"{chat_id}/completion",
                           body, {"Accept": "text/event-stream"},
                           stream=True) as r:
                for raw in r.iter_lines():
                    line = raw.strip()
                    if not line.startswith("data:"): continue
                    data = line[5:].strip()
                    if not data or data == "[DONE]": continue
                    try: obj = json.loads(data)
                    except Exception: continue
                    if isinstance(obj, dict) and obj.get("error"):
                        err = obj["error"]
                        msg = err.get("message") if isinstance(err, dict) else str(err)
                        raise ApiError(502, f"claude.ai completion error: {msg}")
                    delta = extract_delta(obj)
                    if delta:
                        text += delta
                        if on_delta: on_delta(delta)
        finally:
            try:  # Best effort: keep the account history clean.
                with self._req("DELETE",
                               f"/api/organizations/{org}/chat_conversations/"
                               f"{chat_id}") as r:
                    r.read_all()
            except Exception:
                pass
        return text

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send_json(self, status, obj):
        b = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers(); self.wfile.write(b)
    def error_json(self, e):
        self.send_json(e.status, {"error": {"message": e.message,
                                            "type": "api_error",
                                            "code": e.code}})
    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"{}") if n else {}
    def do_GET(self):
        if self.path in ("/health", "/healthz"):
            cfg = load_config()
            return self.send_json(200, {
                "ok": True, "feature": "claudeweb",
                "cookie_configured": bool(cfg["cookie"]),
                "proxy_configured": bool(cfg["proxy"]),
                **diagnostics(),
                "default_model": DEFAULT_MODEL,
                "models": MODELS})
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            return self.send_json(200, {"object": "list", "data": [
                model_metadata(spec) for spec in MODEL_CATALOG]})
        return self.error_json(ApiError(404, "Not found."))
    def do_POST(self):
        try:
            body = self.body(); client = Client()
            resolved = resolve_model(body.get("model"),
                                     extract_effort(body))
            model, effort = resolved["id"], resolved["effort"]
            if self.path.rstrip("/") in ("/v1/chat/completions", "/chat/completions"):
                prompt = (prompt_from_messages(body.get("messages"))
                          + tool_instruction(body.get("tools")))
                if body.get("stream"):
                    return self.stream_chat(client, model, prompt, effort)
                text = client.chat(model, prompt, effort=effort)
                calls = parse_tool_calls(text) if body.get("tools") else None
                msg = {"role": "assistant", "content": None if calls else text}
                if calls: msg["tool_calls"] = calls
                return self.send_json(200, {
                    "id": "chatcmpl-" + uuid.uuid4().hex[:12],
                    "object": "chat.completion", "created": int(time.time()),
                    "model": model,
                    "choices": [{"index": 0, "message": msg,
                                 "finish_reason": "tool_calls" if calls else "stop"}],
                    "usage": {"prompt_tokens": 0, "completion_tokens": 0,
                              "total_tokens": 0}})
            if self.path.rstrip("/") == "/v1/responses":
                inp = body.get("input")
                prompt = inp if isinstance(inp, str) else prompt_from_messages(
                    inp if isinstance(inp, list) else [])
                if body.get("instructions"):
                    prompt = body["instructions"] + "\n" + prompt
                text = client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort)
                calls = parse_tool_calls(text) if body.get("tools") else None
                output = ([{"type": "function_call", "call_id": c["id"],
                            "name": c["function"]["name"],
                            "arguments": c["function"]["arguments"]}
                           for c in calls] if calls else
                          [{"type": "message", "role": "assistant",
                            "content": [{"type": "output_text", "text": text}]}])
                return self.send_json(200, {
                    "id": "resp_" + uuid.uuid4().hex[:12], "object": "response",
                    "model": model, "output": output,
                    "output_text": "" if calls else text, "status": "completed"})
            if self.path.rstrip("/") == "/v1/messages":
                prompt = prompt_from_messages(body.get("messages"))
                if body.get("system"):
                    system = body["system"]
                    if isinstance(system, list):
                        system = "".join(x.get("text", "") for x in system
                                         if isinstance(x, dict))
                    prompt = str(system) + "\n" + prompt
                text = client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort)
                calls = parse_tool_calls(text) if body.get("tools") else None
                content = ([{"type": "tool_use", "id": c["id"],
                             "name": c["function"]["name"],
                             "input": json.loads(c["function"]["arguments"] or "{}")}
                            for c in calls] if calls else
                           [{"type": "text", "text": text}])
                return self.send_json(200, {
                    "id": "msg_" + uuid.uuid4().hex[:12], "type": "message",
                    "role": "assistant", "model": model, "content": content,
                    "stop_reason": "tool_use" if calls else "end_turn",
                    "usage": {"input_tokens": 0, "output_tokens": 0}})
            return self.error_json(ApiError(404, "Not found."))
        except ApiError as e: return self.error_json(e)
        except Exception as e: return self.error_json(ApiError(500, str(e)))
    def stream_chat(self, client, model, prompt, effort=""):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        cid = "chatcmpl-" + uuid.uuid4().hex[:12]
        def emit(delta, finish=None):
            chunk = {"id": cid, "object": "chat.completion.chunk",
                     "created": int(time.time()), "model": model,
                     "choices": [{"index": 0, "delta": delta,
                                  "finish_reason": finish}]}
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
            self.wfile.flush()
        try:
            emit({"role": "assistant"})
            client.chat(model, prompt, on_delta=lambda d: emit({"content": d}), effort=effort)
            emit({}, "stop")
        except ApiError as e:
            emit({"content": f"[Error: {e.message}]"}, "stop")
        self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()

if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=PORT)
    ap.add_argument("--host", default="127.0.0.1")
    a = ap.parse_args()
    server = ThreadingHTTPServer((a.host, a.port), Handler)
    print(f"Claude Web sidecar on http://{a.host}:{a.port} "
          f"(curl_cffi: {_curl_state}/{_curl_source})", flush=True)
    # Bind first, install in the background: the gateway kills a
    # sidecar that does not listen within 8s, and pip takes longer.
    ensure_curl_cffi()
    server.serve_forever()
