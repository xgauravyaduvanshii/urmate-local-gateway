#!/usr/bin/env python3
"""Gemini web sidecar for Urmate Local Gateway.

A clean-room, standard-library-only HTTP service that exposes a locally
configured Gemini web session through OpenAI- and Anthropic-compatible
endpoints. It binds to 127.0.0.1 by default (port 8767, override with
GEMINIWEB_PORT).

Configuration is read from ``config.json`` beside this script, or from the
path in ``GEMINIWEB_CONFIG``. Environment variables override file values.
The cookie and XSRF token are secrets: they are never logged and are
redacted from error messages and object representations.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Iterable, Mapping, Optional, Sequence

DEFAULT_PORT = 8767
DEFAULT_HOST = "127.0.0.1"
DEFAULT_MODEL = "gemini-auto"
GEMINI_ORIGIN = "https://gemini.google.com"
STREAM_GENERATE_PATH = (
    "/_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate"
)
MAX_REQUEST_BYTES = 10 * 1024 * 1024
USER_AGENT = (
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
)


# ---------------------------------------------------------------------------
# Errors
# ---------------------------------------------------------------------------


class GeminiWebError(Exception):
    """An error that maps cleanly onto an HTTP JSON error response."""

    status = 500
    error_type = "api_error"
    code = "gemini_web_error"

    def __init__(self, message: str) -> None:
        super().__init__(message)
        self.message = message


class ConfigError(GeminiWebError):
    status = 500
    error_type = "api_error"
    code = "config_error"


class CookieNotConfiguredError(GeminiWebError):
    status = 401
    error_type = "authentication_error"
    code = "cookie_not_configured"

    def __init__(self) -> None:
        super().__init__(
            "Gemini web cookie is not configured. Set \"cookie\" in "
            "config.json beside gemini_web_api.py (see config.example.json) "
            "or set the GEMINIWEB_COOKIE environment variable, then retry."
        )


class InvalidRequestError(GeminiWebError):
    status = 400
    error_type = "invalid_request_error"
    code = "invalid_request"


class UpstreamError(GeminiWebError):
    status = 502
    error_type = "api_error"
    code = "upstream_error"


RE_SYNC_HINT = (
    "Re-sync your gemini.google.com session with the Urmate extension "
    "(open gemini.google.com while signed in so the cookie, XSRF token "
    "and build label are captured together), or refresh \"cookie\", "
    "\"xsrf_token\" and \"gemini_bl\" in config.json, then retry."
)


class SessionExpiredError(GeminiWebError):
    """Upstream rejected the session even after an XSRF/bl refresh."""

    status = 401
    error_type = "authentication_error"
    code = "session_expired"

    def __init__(self, upstream_status: int) -> None:
        super().__init__(
            f"Gemini web rejected the synced session (HTTP "
            f"{upstream_status}) even after refreshing the XSRF token "
            f"and build label once. The cookie is most likely expired "
            f"or belongs to a different Google account than auth_user. "
            + RE_SYNC_HINT
        )


class NotFoundError(GeminiWebError):
    status = 404
    error_type = "invalid_request_error"
    code = "not_found"


# ---------------------------------------------------------------------------
# Models
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ModelSpec:
    """A Gemini web model: upstream mode id plus thinking level.

    ``mode`` is the numeric mode slot sent in the StreamGenerate payload.
    The current web picker (Auto / Helium / Neon / Carbon) does not
    publish mode numbers, so the slots below reuse the previously
    observed ones as a best-effort mapping; ``locked`` models are
    plan-gated in the web UI and may be rejected for accounts without
    the required plan.
    """

    id: str
    mode: int
    think: int = 0
    description: str = ""
    display_name: str = ""
    locked: bool = False
    plan_badge: str = ""
    aliases: tuple[str, ...] = ()

    @property
    def thinking_level(self) -> str:
        for name, value in THINKING_LEVELS.items():
            if value == self.think:
                return name
        return "custom"


# Thinking levels offered by the web picker, mapped onto the numeric
# ``think`` slot of the StreamGenerate payload. ``high`` keeps the value
# the previous Flash default used.
THINKING_LEVELS: dict[str, int] = {"low": 0, "medium": 2, "high": 4}

MODELS: dict[str, ModelSpec] = {
    spec.id: spec
    for spec in (
        ModelSpec("gemini-auto", mode=4, think=THINKING_LEVELS["medium"],
                  display_name="Auto",
                  description="Gemini Auto (web) — picks the model for you",
                  aliases=("auto",)),
        ModelSpec("gemini-helium", mode=1, think=THINKING_LEVELS["medium"],
                  display_name="Helium",
                  description="Gemini Helium (web) — everyday help",
                  plan_badge="Everyday help",
                  aliases=("helium", "gemini-3.6-flash",
                           "gemini-flash", "gemini-flash-lite")),
        ModelSpec("gemini-neon", mode=2, think=THINKING_LEVELS["high"],
                  display_name="Neon",
                  description="Gemini Neon (web) — deeper analysis",
                  locked=True, plan_badge="Deeper analysis · locked",
                  aliases=("neon", "gemini-3.5-flash-thinking",
                           "gemini-flash-thinking")),
        ModelSpec("gemini-carbon", mode=3, think=THINKING_LEVELS["high"],
                  display_name="Carbon",
                  description="Gemini Carbon (web) — code & complex tasks",
                  locked=True, plan_badge="Code & complex · locked",
                  aliases=("carbon", "gemini-3.1-pro", "gemini-pro")),
    )
}

# Every previously published model id keeps working as an alias of the
# current model it maps to.
MODEL_ALIASES: dict[str, str] = {
    alias: spec.id for spec in MODELS.values() for alias in spec.aliases
}

_THINK_SUFFIX = re.compile(
    r"^(?P<base>.+?)@(?:think|thinking|effort)="
    r"(?P<think>low|medium|high|\d+)$", re.IGNORECASE)


def _think_value(value: Any) -> Optional[int]:
    """Map a thinking/effort value (name or number) to the think slot."""
    if value is None:
        return None
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return int(value)
    text = str(value).strip().lower()
    if text in THINKING_LEVELS:
        return THINKING_LEVELS[text]
    if text in ("minimal", "none"):
        return THINKING_LEVELS["low"]
    if text in ("extra", "max", "xhigh"):
        return THINKING_LEVELS["high"]
    if text.isdigit():
        return int(text)
    return None


def extract_thinking_level(payload: Mapping[str, Any]) -> Optional[int]:
    """Thinking level from a request payload, in any common spelling.

    Honours OpenAI ``reasoning_effort`` / ``reasoning: {effort}`` and
    Anthropic-style ``effort`` / ``thinking: {type, budget_tokens}``.
    Returns ``None`` when the payload does not ask for a level.
    """
    for key in ("reasoning_effort", "effort", "thinking_level"):
        value = _think_value(payload.get(key))
        if value is not None:
            return value
    reasoning = payload.get("reasoning")
    if isinstance(reasoning, Mapping):
        value = _think_value(reasoning.get("effort"))
        if value is not None:
            return value
    output_config = payload.get("output_config")
    if isinstance(output_config, Mapping):
        value = _think_value(output_config.get("effort"))
        if value is not None:
            return value
    thinking = payload.get("thinking")
    if isinstance(thinking, Mapping):
        if thinking.get("type") == "disabled":
            return THINKING_LEVELS["low"]
        budget = thinking.get("budget_tokens")
        if isinstance(budget, (int, float)) and not isinstance(budget, bool):
            if budget <= 2048:
                return THINKING_LEVELS["low"]
            if budget <= 8192:
                return THINKING_LEVELS["medium"]
            return THINKING_LEVELS["high"]
        if thinking.get("type") in ("enabled", "adaptive"):
            return THINKING_LEVELS["medium"]
    return None


def resolve_model(model_id: Optional[str],
                  effort: Any = None) -> ModelSpec:
    """Resolve a model id (or legacy alias) to a current model.

    Examples: ``gemini-carbon``, ``gemini-3.1-pro`` (alias of Carbon),
    ``gemini-helium@think=high``, ``gemini-auto@think=0``. The optional
    ``effort`` argument (a thinking-level name/number, e.g. from
    ``reasoning_effort``) applies when no ``@think=`` suffix is present.
    A missing model id falls back to the default model.
    """
    if model_id is None or str(model_id).strip() == "":
        spec = MODELS[DEFAULT_MODEL]
        think_override = _think_value(effort)
    else:
        raw = str(model_id).strip()
        think_override = None
        match = _THINK_SUFFIX.match(raw)
        if match:
            raw = match.group("base")
            think_override = _think_value(match.group("think"))
        if think_override is None:
            think_override = _think_value(effort)
        spec = MODELS.get(raw) or MODELS.get(MODEL_ALIASES.get(raw, ""))
        if spec is None:
            known = ", ".join(MODELS)
            aliases = ", ".join(sorted(MODEL_ALIASES))
            raise InvalidRequestError(
                f"Unknown model {model_id!r}. Supported models: {known} "
                f"(legacy aliases: {aliases}). Append @think=low|medium|"
                "high to set the thinking level."
            )
    if think_override is not None and think_override != spec.think:
        spec = ModelSpec(
            id=spec.id, mode=spec.mode, think=think_override,
            description=spec.description, display_name=spec.display_name,
            locked=spec.locked, plan_badge=spec.plan_badge,
            aliases=spec.aliases)
    return spec


def model_metadata(spec: ModelSpec) -> dict[str, Any]:
    """OpenAI-style model entry plus picker metadata."""
    return {
        "id": spec.id,
        "object": "model",
        "created": 0,
        "owned_by": "gemini-web",
        "display_name": spec.display_name or spec.id,
        "description": spec.description,
        "locked": spec.locked,
        "plan_badge": spec.plan_badge,
        "thinking_levels": list(THINKING_LEVELS),
        "default_thinking_level": spec.thinking_level,
        "aliases": list(spec.aliases),
    }


# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Config:
    cookie: str = field(default="", repr=False)
    xsrf_token: str = field(default="", repr=False)
    gemini_bl: str = ""
    auth_user: str = ""

    @property
    def cookie_configured(self) -> bool:
        return bool(self.cookie.strip())

    @property
    def xsrf_configured(self) -> bool:
        return bool(self.xsrf_token.strip())

    def __repr__(self) -> str:  # never expose secrets
        return (
            "Config(cookie_configured=%r, xsrf_configured=%r, "
            "gemini_bl=%r, auth_user=%r)"
            % (self.cookie_configured, self.xsrf_configured,
               self.gemini_bl, self.auth_user)
        )


def _clean_cookie(value: Any) -> str:
    text = "" if value is None else str(value).strip()
    if text.lower().startswith("cookie:"):
        text = text.split(":", 1)[1].strip()
    return text


def load_config(
    config_path: Optional[str | Path] = None,
    environ: Optional[Mapping[str, str]] = None,
) -> Config:
    """Load configuration from file, then apply environment overrides.

    File keys: ``cookie``, ``xsrf_token``, ``gemini_bl``, ``auth_user``.
    Environment overrides: ``GEMINIWEB_COOKIE``, ``GEMINIWEB_XSRF_TOKEN``,
    ``GEMINIWEB_GEMINI_BL`` (or ``GEMINIWEB_BL``), ``GEMINIWEB_AUTH_USER``.
    The file path defaults to ``GEMINIWEB_CONFIG`` or ``config.json``
    beside this script. A missing file is not an error.
    """
    env = os.environ if environ is None else environ
    if config_path is not None:
        path = Path(config_path)
    elif env.get("GEMINIWEB_CONFIG"):
        path = Path(env["GEMINIWEB_CONFIG"])
    else:
        path = Path(__file__).resolve().with_name("config.json")

    data: dict[str, Any] = {}
    if path.is_file():
        try:
            parsed = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            raise ConfigError(
                f"Could not read Gemini web config file {path}: {exc}"
            ) from exc
        if not isinstance(parsed, dict):
            raise ConfigError(
                f"Gemini web config file {path} must contain a JSON object."
            )
        data = parsed

    def pick(*keys: str) -> Any:
        for key in keys:
            if key in data and data[key] is not None:
                return data[key]
        return ""

    cookie = _clean_cookie(pick("cookie"))
    xsrf_token = str(pick("xsrf_token", "xsrf", "at") or "").strip()
    gemini_bl = str(pick("gemini_bl", "bl") or "").strip()
    auth_user = str(pick("auth_user", "authuser") or "").strip()

    if "GEMINIWEB_COOKIE" in env:
        cookie = _clean_cookie(env["GEMINIWEB_COOKIE"])
    if "GEMINIWEB_XSRF_TOKEN" in env:
        xsrf_token = env["GEMINIWEB_XSRF_TOKEN"].strip()
    if "GEMINIWEB_GEMINI_BL" in env:
        gemini_bl = env["GEMINIWEB_GEMINI_BL"].strip()
    elif "GEMINIWEB_BL" in env:
        gemini_bl = env["GEMINIWEB_BL"].strip()
    if "GEMINIWEB_AUTH_USER" in env:
        auth_user = env["GEMINIWEB_AUTH_USER"].strip()

    if auth_user and not auth_user.isdigit():
        raise ConfigError(
            "auth_user must be a non-negative integer account index "
            "(for example \"0\" or \"1\"), or empty for the default account."
        )
    return Config(cookie=cookie, xsrf_token=xsrf_token,
                  gemini_bl=gemini_bl, auth_user=auth_user)


def _redact(text: str, config: Optional[Config]) -> str:
    """Remove configured secrets from text that may reach logs or clients."""
    if config is None:
        return text
    for secret in (config.cookie, config.xsrf_token,
                   parse_cookie_value(config.cookie, "SAPISID") or ""):
        if secret:
            text = text.replace(secret, "[redacted]")
    return text


# ---------------------------------------------------------------------------
# Cookie helpers / SAPISIDHASH
# ---------------------------------------------------------------------------


def parse_cookie_value(cookie: str, name: str) -> Optional[str]:
    """Return the value of cookie ``name`` from a Cookie header string."""
    if not cookie:
        return None
    for part in cookie.split(";"):
        part = part.strip()
        if "=" not in part:
            continue
        key, value = part.split("=", 1)
        if key.strip() == name:
            return value.strip().strip('"')
    return None


def sapisid_hash_header(cookie: str,
                        timestamp: Optional[int] = None) -> Optional[str]:
    """Build the ``Authorization: SAPISIDHASH ...`` header value.

    The hash is ``sha1("<timestamp> <SAPISID> https://gemini.google.com")``
    and the header value is ``SAPISIDHASH <timestamp>_<hex digest>``.
    Returns ``None`` when the cookie has no SAPISID entry.
    """
    sapisid = parse_cookie_value(cookie, "SAPISID")
    if not sapisid:
        return None
    ts = int(time.time()) if timestamp is None else int(timestamp)
    digest = hashlib.sha1(
        f"{ts} {sapisid} {GEMINI_ORIGIN}".encode("utf-8")
    ).hexdigest()
    return f"SAPISIDHASH {ts}_{digest}"


# ---------------------------------------------------------------------------
# Gemini web StreamGenerate protocol
# ---------------------------------------------------------------------------


def build_inner_payload(
    prompt: str,
    spec: ModelSpec,
    refs: Optional[Sequence[Any]] = None,
    request_uuid: Optional[str] = None,
) -> list[Any]:
    """Build the 102-slot inner payload for StreamGenerate.

    Only the slots the web client populates for a fresh text conversation
    are set; every other slot stays ``None``.
    """
    inner: list[Any] = [None] * 102
    inner[0] = [prompt, 0, None, list(refs) if refs else None, None, None, 0]
    inner[1] = ["en"]
    # Fresh conversation context: no conversation/response/candidate ids yet.
    inner[2] = ["", "", "", None, None, None, None, None, None, ""]
    inner[6] = [0]
    inner[7] = 1
    inner[10] = 1
    inner[11] = 0
    inner[17] = [[spec.think]]
    inner[18] = 0
    inner[27] = 1
    inner[30] = [4]
    inner[41] = [2]
    inner[53] = 0
    inner[59] = request_uuid or str(uuid.uuid4())
    inner[61] = []
    inner[68] = 1
    inner[79] = spec.mode
    return inner


def build_form_body(
    prompt: str,
    spec: ModelSpec,
    xsrf_token: str = "",
    refs: Optional[Sequence[Any]] = None,
    request_uuid: Optional[str] = None,
) -> str:
    """Encode the form body: ``f.req=[null, <inner json>]`` plus ``at``."""
    inner = build_inner_payload(prompt, spec, refs=refs,
                                request_uuid=request_uuid)
    form: dict[str, str] = {
        "f.req": json.dumps([None, json.dumps(inner, ensure_ascii=False)],
                            ensure_ascii=False),
    }
    if xsrf_token:
        form["at"] = xsrf_token
    return urllib.parse.urlencode(form)


def build_stream_generate_url(config: Config,
                              now_ms: Optional[int] = None) -> str:
    """Build the StreamGenerate URL for the configured account."""
    account_prefix = f"/u/{config.auth_user}" if config.auth_user else ""
    params: list[tuple[str, str]] = []
    if config.gemini_bl:
        params.append(("bl", config.gemini_bl))
    params.append(("hl", "en"))
    stamp_ms = int(time.time() * 1000) if now_ms is None else int(now_ms)
    params.append(("_reqid", str(stamp_ms % 1_000_000)))
    params.append(("rt", "c"))
    query = urllib.parse.urlencode(params)
    return f"{GEMINI_ORIGIN}{account_prefix}{STREAM_GENERATE_PATH}?{query}"


def build_headers(config: Config,
                  timestamp: Optional[int] = None) -> dict[str, str]:
    """Build upstream request headers. The cookie is never logged."""
    account_prefix = f"/u/{config.auth_user}" if config.auth_user else ""
    headers = {
        "Content-Type": "application/x-www-form-urlencoded;charset=UTF-8",
        "Origin": GEMINI_ORIGIN,
        "Referer": f"{GEMINI_ORIGIN}{account_prefix}/",
        "X-Same-Domain": "1",
        "User-Agent": USER_AGENT,
        "Accept": "*/*",
    }
    if config.cookie:
        headers["Cookie"] = config.cookie
    authorization = sapisid_hash_header(config.cookie, timestamp=timestamp)
    if authorization:
        headers["Authorization"] = authorization
    return headers


def _collect_texts(value: Any, out: list[str]) -> None:
    if isinstance(value, str):
        if value:
            out.append(value)
    elif isinstance(value, list):
        for item in value:
            _collect_texts(item, out)


def extract_frame_texts(frame: Any) -> list[str]:
    """Extract candidate texts from one parsed ``wrb.fr`` frame.

    A frame is ``[["wrb.fr", ..., "<inner json>", ...], ...]``; the inner
    document holds response parts at index 4, and each part carries its
    candidate texts at index 1.
    """
    texts: list[str] = []
    if not isinstance(frame, list) or not frame:
        return texts
    head = frame[0]
    if not isinstance(head, list) or len(head) < 3 or head[0] != "wrb.fr":
        return texts
    inner_raw = head[2]
    if isinstance(inner_raw, str):
        try:
            inner = json.loads(inner_raw)
        except json.JSONDecodeError:
            return texts
    else:
        inner = inner_raw
    if not isinstance(inner, list) or len(inner) <= 4:
        return texts
    parts = inner[4]
    if not isinstance(parts, list):
        return texts
    for part in parts:
        if isinstance(part, list) and len(part) > 1:
            _collect_texts(part[1], texts)
    return texts


def parse_stream_generate_response(body: str) -> str:
    """Return the final answer text from a StreamGenerate response body.

    The body is a sequence of length-prefixed JSON frames. Frames arrive
    cumulatively, so the longest candidate text across all frames is the
    final answer.
    """
    if "BardErrorInfo" in body:
        # Never echo the raw upstream body back to clients.
        raise UpstreamError(
            "Gemini web returned an error (BardErrorInfo). The synced "
            "session, XSRF token or build label may be stale, or the "
            "selected model may be locked for this account's plan. "
            + RE_SYNC_HINT
        )
    candidates: list[str] = []
    for line in body.splitlines():
        line = line.strip()
        if not line or line == ")]}'" or line.isdigit():
            continue
        try:
            frame = json.loads(line)
        except json.JSONDecodeError:
            continue
        candidates.extend(extract_frame_texts(frame))
    if not candidates:
        raise UpstreamError(
            "Gemini web returned no readable answer text. The synced "
            "session, XSRF token or build label may be stale. "
            + RE_SYNC_HINT
        )
    return max(candidates, key=len)


# The signed-in app page embeds fresh session tokens in its bootstrap
# data: ``SNlM0e`` is the XSRF token sent as ``at`` and ``cfb2h`` is the
# ``bl`` build label. Both rotate independently of the cookie, so a
# synced pair goes stale while the cookie is still valid — the usual
# cause of HTTP 401 from StreamGenerate.
_BOOTSTRAP_XSRF = re.compile(r'"SNlM0e"\s*:\s*"([^"]+)"')
_BOOTSTRAP_BL = re.compile(r'"cfb2h"\s*:\s*"([^"]+)"')


def extract_bootstrap_tokens(html: str) -> tuple[str, str]:
    """Return ``(xsrf_token, gemini_bl)`` from app-page HTML ('' if absent)."""
    xsrf = _BOOTSTRAP_XSRF.search(html or "")
    bl = _BOOTSTRAP_BL.search(html or "")
    return (xsrf.group(1) if xsrf else "", bl.group(1) if bl else "")


class GeminiWebClient:
    """Minimal client for the Gemini web StreamGenerate endpoint."""

    def __init__(self, config: Config, timeout: float = 120.0,
                 opener: Any = None) -> None:
        self.config = config
        self.timeout = timeout
        self._opener = opener or urllib.request.urlopen

    def _open(self, request: urllib.request.Request) -> bytes:
        with self._opener(request, timeout=self.timeout) as response:
            return response.read()

    def refresh_session_tokens(self) -> bool:
        """Re-read XSRF token + build label from the signed-in app page.

        Updates the in-memory config only (the synced config file stays
        owned by the gateway/extension). Returns True when at least one
        fresh token was found. Never raises and never logs token values.
        """
        account_prefix = (f"/u/{self.config.auth_user}"
                          if self.config.auth_user else "")
        headers = build_headers(self.config)
        headers["Accept"] = "text/html,application/xhtml+xml"
        headers.pop("Content-Type", None)
        request = urllib.request.Request(
            f"{GEMINI_ORIGIN}{account_prefix}/app",
            headers=headers, method="GET")
        try:
            html = self._open(request).decode("utf-8", "replace")
        except Exception:
            return False
        xsrf_token, gemini_bl = extract_bootstrap_tokens(html)
        if not xsrf_token and not gemini_bl:
            return False
        self.config = Config(
            cookie=self.config.cookie,
            xsrf_token=xsrf_token or self.config.xsrf_token,
            gemini_bl=gemini_bl or self.config.gemini_bl,
            auth_user=self.config.auth_user)
        return True

    def _generate_once(self, prompt: str, spec: ModelSpec) -> str:
        url = build_stream_generate_url(self.config)
        body = build_form_body(prompt, spec,
                               xsrf_token=self.config.xsrf_token)
        request = urllib.request.Request(
            url, data=body.encode("utf-8"),
            headers=build_headers(self.config), method="POST")
        raw = self._open(request)
        return parse_stream_generate_response(
            raw.decode("utf-8", "replace"))

    def generate(self, prompt: str, spec: ModelSpec) -> str:
        if not self.config.cookie_configured:
            raise CookieNotConfiguredError()
        # Missing XSRF/bl (e.g. synced with no Gemini tab open): fetch
        # fresh ones up front instead of failing the first request.
        if not self.config.xsrf_configured or not self.config.gemini_bl:
            self.refresh_session_tokens()
        for attempt in (1, 2):
            try:
                return self._generate_once(prompt, spec)
            except urllib.error.HTTPError as exc:
                # Drain/close without ever surfacing the raw body.
                try:
                    exc.close()
                except Exception:
                    pass
                if exc.code in (401, 403):
                    # Stale XSRF/bl is the common cause: refresh both
                    # from the app page and retry exactly once.
                    if attempt == 1 and self.refresh_session_tokens():
                        continue
                    raise SessionExpiredError(exc.code) from exc
                raise UpstreamError(
                    f"Gemini web request failed with HTTP {exc.code}. "
                    "Retry in a moment; if it persists, re-sync the "
                    "session with the Urmate extension.") from exc
            except UpstreamError as exc:
                raise UpstreamError(
                    _redact(exc.message, self.config)) from exc
            except (urllib.error.URLError, OSError) as exc:
                raise UpstreamError(
                    "Could not reach Gemini web: "
                    f"{_redact(str(exc), self.config)}") from exc
        raise UpstreamError("Gemini web request failed.")  # unreachable


def _timeout_from_env() -> float:
    raw = os.environ.get("GEMINIWEB_TIMEOUT", "").strip()
    if not raw:
        return 120.0
    try:
        value = float(raw)
    except ValueError:
        return 120.0
    return value if value > 0 else 120.0


def generate_text(prompt: str, model: str | ModelSpec,
                  config: Optional[Config] = None) -> str:
    """Generate one answer for ``prompt`` using the configured session."""
    spec = model if isinstance(model, ModelSpec) else resolve_model(model)
    cfg = config if config is not None else load_config()
    return GeminiWebClient(cfg, timeout=_timeout_from_env()).generate(
        prompt, spec)


# ---------------------------------------------------------------------------
# Message flattening and tool calling
# ---------------------------------------------------------------------------


def extract_text(content: Any) -> str:
    """Flatten OpenAI/Anthropic/Responses content into plain text."""
    if content is None:
        return ""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        pieces = [extract_text(item) for item in content]
        return "\n".join(piece for piece in pieces if piece)
    if isinstance(content, dict):
        kind = str(content.get("type", ""))
        if kind in ("text", "input_text", "output_text"):
            return str(content.get("text", ""))
        if kind in ("image_url", "input_image", "image"):
            return "[Image attachment omitted: this sidecar accepts text only.]"
        if kind == "tool_result":
            return extract_text(content.get("content"))
        if kind == "tool_use":
            return json.dumps(
                {"tool_use": {"name": content.get("name", ""),
                              "input": content.get("input", {})}},
                ensure_ascii=False,
            )
        if "text" in content:
            return str(content["text"])
        if "content" in content:
            return extract_text(content["content"])
        return json.dumps(content, ensure_ascii=False)
    return str(content)


_ROLE_LABELS = {
    "system": "System",
    "developer": "System",
    "user": "User",
    "assistant": "Assistant",
    "tool": "Tool result",
    "function": "Tool result",
}


def flatten_messages(messages: Any, system: Any = None) -> str:
    """Flatten a chat message list into a single Gemini web prompt.

    A lone user message is sent verbatim; anything richer becomes a
    labelled transcript so roles, system instructions, and tool results
    survive the trip through the single-prompt web endpoint.
    """
    if not isinstance(messages, list) or not messages:
        raise InvalidRequestError("messages must be a non-empty array.")
    normalized: list[dict[str, Any]] = []
    system_text = extract_text(system).strip()
    if system_text:
        normalized.append({"role": "system", "content": system_text})
    for message in messages:
        if not isinstance(message, dict):
            raise InvalidRequestError("Each message must be an object.")
        normalized.append(message)

    if len(normalized) == 1 and normalized[0].get("role") == "user":
        prompt = extract_text(normalized[0].get("content")).strip()
        if not prompt:
            raise InvalidRequestError("The user message is empty.")
        return prompt

    blocks: list[str] = []
    for message in normalized:
        role = str(message.get("role", "user"))
        label = _ROLE_LABELS.get(role, role.capitalize())
        if role in ("tool", "function"):
            name = message.get("name") or message.get("tool_call_id") or ""
            if name:
                label = f"Tool result ({name})"
        text = extract_text(message.get("content")).strip()
        tool_calls = message.get("tool_calls")
        if tool_calls:
            rendered = json.dumps({"tool_calls": tool_calls},
                                  ensure_ascii=False)
            text = f"{text}\n{rendered}".strip()
        if text:
            blocks.append(f"{label}:\n{text}")
    if not blocks:
        raise InvalidRequestError("No message content was provided.")
    blocks.append("Respond as the assistant to the latest message above.")
    return "\n\n".join(blocks)


def responses_input_to_messages(payload: Mapping[str, Any]) -> list[dict[str, Any]]:
    """Convert a Responses API ``input`` value into chat messages."""
    raw_input = payload.get("input")
    if isinstance(raw_input, str):
        return [{"role": "user", "content": raw_input}]
    if not isinstance(raw_input, list) or not raw_input:
        raise InvalidRequestError(
            "input must be a string or a non-empty array of items.")
    messages: list[dict[str, Any]] = []
    for item in raw_input:
        if not isinstance(item, dict):
            raise InvalidRequestError("Each input item must be an object.")
        kind = str(item.get("type", "message"))
        if kind == "function_call":
            messages.append({
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": item.get("call_id") or item.get("id", ""),
                    "type": "function",
                    "function": {
                        "name": item.get("name", ""),
                        "arguments": item.get("arguments", "{}"),
                    },
                }],
            })
        elif kind == "function_call_output":
            messages.append({
                "role": "tool",
                "tool_call_id": item.get("call_id", ""),
                "content": item.get("output", ""),
            })
        elif "role" in item:
            messages.append({"role": item["role"],
                             "content": item.get("content", "")})
        elif kind in ("input_text", "text"):
            messages.append({"role": "user",
                             "content": item.get("text", "")})
        else:
            messages.append({"role": "user", "content": extract_text(item)})
    return messages


@dataclass(frozen=True)
class ToolSpec:
    name: str
    description: str = ""
    parameters: Mapping[str, Any] = field(
        default_factory=lambda: {"type": "object", "properties": {}})


def normalize_tools(tools: Any) -> list[ToolSpec]:
    """Normalize OpenAI, Responses, and Anthropic tool definitions."""
    normalized: list[ToolSpec] = []
    if not isinstance(tools, list):
        return normalized
    for tool in tools:
        if not isinstance(tool, dict):
            continue
        fn: Mapping[str, Any] = tool
        if isinstance(tool.get("function"), dict):
            fn = tool["function"]
        elif tool.get("type") not in (None, "function", "custom"):
            continue  # hosted tools (web search etc.) are not supported
        name = str(fn.get("name", "")).strip()
        if not name:
            continue
        parameters = fn.get("parameters") or fn.get("input_schema") or {
            "type": "object", "properties": {}}
        if not isinstance(parameters, dict):
            parameters = {"type": "object", "properties": {}}
        normalized.append(ToolSpec(
            name=name,
            description=str(fn.get("description", "") or ""),
            parameters=parameters,
        ))
    return normalized


def tool_choice_directive(tool_choice: Any) -> tuple[bool, Optional[str]]:
    """Return ``(tools_enabled, forced_tool_name)`` for a tool_choice."""
    if tool_choice is None or tool_choice == "auto":
        return True, None
    if tool_choice == "none":
        return False, None
    if tool_choice in ("required", "any"):
        return True, None
    if isinstance(tool_choice, dict):
        if tool_choice.get("type") == "none":
            return False, None
        fn = tool_choice.get("function")
        if isinstance(fn, dict) and fn.get("name"):
            return True, str(fn["name"])
        if tool_choice.get("name"):
            return True, str(tool_choice["name"])
        if tool_choice.get("type") in ("any", "required", "tool",
                                       "function"):
            return True, None
    return True, None


def build_tool_instruction(tools: Sequence[ToolSpec],
                           forced_name: Optional[str] = None,
                           must_call: bool = False) -> str:
    """Instruction asking the model to emit machine-readable tool calls."""
    catalogue = [
        {"name": tool.name, "description": tool.description,
         "parameters": tool.parameters}
        for tool in tools
    ]
    lines = [
        "You can call the following tools:",
        json.dumps(catalogue, ensure_ascii=False),
        "",
        "If a tool call is needed, reply with ONLY a JSON object in "
        "exactly this shape, with no markdown fences and no other text:",
        '{"tool_calls": [{"name": "<tool name>", '
        '"arguments": {<arguments matching the tool parameters>}}]}',
        "You may include multiple entries in the tool_calls array. "
        "If no tool call is needed, reply with a normal text answer.",
    ]
    if forced_name:
        lines.append(f"You must call the tool named {forced_name!r} now.")
    elif must_call:
        lines.append("You must call at least one tool now.")
    return "\n".join(lines)


def append_tool_instruction(prompt: str, tools: Sequence[ToolSpec],
                            forced_name: Optional[str] = None,
                            must_call: bool = False) -> str:
    if not tools:
        return prompt
    return prompt + "\n\n" + build_tool_instruction(
        tools, forced_name=forced_name, must_call=must_call)


def _normalize_arguments(value: Any) -> dict[str, Any]:
    if isinstance(value, dict):
        return value
    if isinstance(value, str):
        stripped = value.strip()
        if not stripped:
            return {}
        try:
            parsed = json.loads(stripped)
        except json.JSONDecodeError:
            return {"value": value}
        if isinstance(parsed, dict):
            return parsed
        return {"value": parsed}
    if value is None:
        return {}
    return {"value": value}


def parse_tool_calls(text: str,
                     tools: Optional[Sequence[ToolSpec]] = None,
                     ) -> list[dict[str, Any]]:
    """Parse ``{"tool_calls": [...]}`` out of a model reply.

    Accepts a bare JSON object, a fenced code block, or a JSON object
    embedded in surrounding text. Each result is
    ``{"name": str, "arguments": dict}``. Calls naming tools that were
    not offered are dropped when ``tools`` is given.
    """
    if not text:
        return []
    allowed = {tool.name for tool in tools} if tools else None
    candidates: list[Any] = []
    stripped = text.strip()
    fence = re.match(r"^```(?:json)?\s*(.*?)\s*```$", stripped, re.DOTALL)
    if fence:
        stripped = fence.group(1).strip()
    try:
        candidates.append(json.loads(stripped))
    except json.JSONDecodeError:
        decoder = json.JSONDecoder()
        for match in re.finditer(r"\{", stripped):
            try:
                parsed, _ = decoder.raw_decode(stripped[match.start():])
            except json.JSONDecodeError:
                continue
            if isinstance(parsed, dict) and "tool_calls" in parsed:
                candidates.append(parsed)
                break
    calls: list[dict[str, Any]] = []
    for candidate in candidates:
        if not isinstance(candidate, dict):
            continue
        raw_calls = candidate.get("tool_calls")
        if not isinstance(raw_calls, list):
            continue
        for entry in raw_calls:
            if not isinstance(entry, dict):
                continue
            fn = entry.get("function") if isinstance(
                entry.get("function"), dict) else entry
            name = str(fn.get("name") or entry.get("tool") or "").strip()
            if not name:
                continue
            if allowed is not None and name not in allowed:
                continue
            arguments = fn.get("arguments", entry.get("input",
                                                      entry.get("args")))
            calls.append({"name": name,
                          "arguments": _normalize_arguments(arguments)})
    return calls


def prepare_prompt(prompt: str, payload: Mapping[str, Any],
                   ) -> tuple[str, list[ToolSpec]]:
    """Attach the tool instruction for a request payload, if any."""
    enabled, forced_name = tool_choice_directive(payload.get("tool_choice"))
    tools = normalize_tools(payload.get("tools")) if enabled else []
    must_call = payload.get("tool_choice") in ("required", "any") or (
        isinstance(payload.get("tool_choice"), dict)
        and payload["tool_choice"].get("type") in ("any", "required"))
    return append_tool_instruction(
        prompt, tools, forced_name=forced_name,
        must_call=bool(must_call)), tools


# ---------------------------------------------------------------------------
# HTTP service
# ---------------------------------------------------------------------------


def _chunk_text(text: str, size: int = 80) -> Iterable[str]:
    """Split text into SSE-sized deltas, preferring word boundaries."""
    remaining = text
    while remaining:
        if len(remaining) <= size:
            yield remaining
            return
        cut = remaining.rfind(" ", 0, size)
        if cut < size // 2:
            cut = size
        else:
            cut += 1  # keep the trailing space with this chunk
        yield remaining[:cut]
        remaining = remaining[cut:]


def _new_id(prefix: str) -> str:
    return f"{prefix}_{uuid.uuid4().hex[:24]}"


class GeminiWebHandler(BaseHTTPRequestHandler):
    server_version = "GeminiWebSidecar/1.0"
    protocol_version = "HTTP/1.1"

    # -- plumbing ------------------------------------------------------

    def log_message(self, format: str, *args: Any) -> None:
        # Only method/path/status are logged; headers (and therefore the
        # cookie) are never written to the log.
        if os.environ.get("GEMINIWEB_QUIET") == "1":
            return
        sys.stderr.write("%s - %s\n" % (self.address_string(),
                                        format % args))

    def _send_json(self, status: int, payload: Mapping[str, Any]) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _send_sse_headers(self) -> None:
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

    def _send_sse(self, data: Any, event: Optional[str] = None) -> None:
        lines = []
        if event:
            lines.append(f"event: {event}")
        if isinstance(data, str):
            lines.append(f"data: {data}")
        else:
            lines.append("data: " + json.dumps(data, ensure_ascii=False))
        self.wfile.write(("\n".join(lines) + "\n\n").encode("utf-8"))
        self.wfile.flush()

    def _send_error(self, exc: GeminiWebError,
                    anthropic: bool = False) -> None:
        if anthropic:
            error_type = exc.error_type
            if exc.status == 404:
                error_type = "not_found_error"
            self._send_json(exc.status, {
                "type": "error",
                "error": {"type": error_type, "message": exc.message},
            })
        else:
            self._send_json(exc.status, {
                "error": {
                    "message": exc.message,
                    "type": exc.error_type,
                    "code": exc.code,
                    "param": None,
                },
            })

    def _read_json_body(self) -> dict[str, Any]:
        length_header = self.headers.get("Content-Length")
        if length_header is None:
            raise InvalidRequestError("A JSON request body is required.")
        try:
            length = int(length_header)
        except ValueError:
            raise InvalidRequestError("Invalid Content-Length header.")
        if length > MAX_REQUEST_BYTES:
            raise InvalidRequestError("Request body is too large.")
        raw = self.rfile.read(length) if length > 0 else b""
        if not raw:
            raise InvalidRequestError("A JSON request body is required.")
        try:
            payload = json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise InvalidRequestError(
                f"Request body is not valid JSON: {exc}") from exc
        if not isinstance(payload, dict):
            raise InvalidRequestError("Request body must be a JSON object.")
        return payload

    def _config_or_401(self) -> Config:
        config = load_config()
        if not config.cookie_configured:
            raise CookieNotConfiguredError()
        return config

    # -- routing -------------------------------------------------------

    def do_GET(self) -> None:
        path = urllib.parse.urlparse(self.path).path.rstrip("/") or "/"
        try:
            if path == "/health":
                config = load_config()
                self._send_json(200, {
                    "ok": True,
                    "cookie_configured": config.cookie_configured,
                    "xsrf_configured": config.xsrf_configured,
                    "default_model": DEFAULT_MODEL,
                    "models": list(MODELS),
                })
            elif path == "/v1/models":
                self._send_json(200, {
                    "object": "list",
                    "data": [model_metadata(spec)
                             for spec in MODELS.values()],
                })
            elif path == "/":
                self._send_json(200, {
                    "service": "gemini-web-sidecar",
                    "endpoints": [
                        "GET /health",
                        "GET /v1/models",
                        "POST /v1/chat/completions",
                        "POST /v1/responses",
                        "POST /v1/messages",
                    ],
                })
            else:
                raise NotFoundError(f"No such endpoint: GET {path}")
        except GeminiWebError as exc:
            self._send_error(exc)
        except BrokenPipeError:
            pass

    def do_POST(self) -> None:
        path = urllib.parse.urlparse(self.path).path.rstrip("/") or "/"
        anthropic = path == "/v1/messages"
        try:
            payload = self._read_json_body()
            if path == "/v1/chat/completions":
                self._handle_chat_completions(payload)
            elif path == "/v1/responses":
                self._handle_responses(payload)
            elif path == "/v1/messages":
                self._handle_messages(payload)
            else:
                raise NotFoundError(f"No such endpoint: POST {path}")
        except GeminiWebError as exc:
            self._send_error(exc, anthropic=anthropic)
        except BrokenPipeError:
            pass
        except Exception as exc:  # last-resort guard; never leak secrets
            self._send_error(
                GeminiWebError(f"Internal error: {type(exc).__name__}"),
                anthropic=anthropic)

    # -- OpenAI chat completions ---------------------------------------

    def _handle_chat_completions(self, payload: dict[str, Any]) -> None:
        config = self._config_or_401()
        spec = resolve_model(payload.get("model"),
                             effort=extract_thinking_level(payload))
        prompt = flatten_messages(payload.get("messages"))
        prompt, tools = prepare_prompt(prompt, payload)
        answer = generate_text(prompt, spec, config)
        calls = parse_tool_calls(answer, tools) if tools else []
        completion_id = _new_id("chatcmpl")
        created = int(time.time())

        if payload.get("stream"):
            self._send_sse_headers()
            base = {"id": completion_id, "object": "chat.completion.chunk",
                    "created": created, "model": spec.id}
            self._send_sse({**base, "choices": [{
                "index": 0, "delta": {"role": "assistant"},
                "finish_reason": None}]})
            if calls:
                self._send_sse({**base, "choices": [{
                    "index": 0,
                    "delta": {"tool_calls": [
                        {
                            "index": index,
                            "id": _new_id("call"),
                            "type": "function",
                            "function": {
                                "name": call["name"],
                                "arguments": json.dumps(
                                    call["arguments"], ensure_ascii=False),
                            },
                        }
                        for index, call in enumerate(calls)
                    ]},
                    "finish_reason": None}]})
                finish = "tool_calls"
            else:
                for chunk in _chunk_text(answer):
                    self._send_sse({**base, "choices": [{
                        "index": 0, "delta": {"content": chunk},
                        "finish_reason": None}]})
                finish = "stop"
            self._send_sse({**base, "choices": [{
                "index": 0, "delta": {}, "finish_reason": finish}]})
            self._send_sse("[DONE]")
            return

        if calls:
            message: dict[str, Any] = {
                "role": "assistant",
                "content": None,
                "tool_calls": [
                    {
                        "id": _new_id("call"),
                        "type": "function",
                        "function": {
                            "name": call["name"],
                            "arguments": json.dumps(
                                call["arguments"], ensure_ascii=False),
                        },
                    }
                    for call in calls
                ],
            }
            finish = "tool_calls"
        else:
            message = {"role": "assistant", "content": answer}
            finish = "stop"
        self._send_json(200, {
            "id": completion_id,
            "object": "chat.completion",
            "created": created,
            "model": spec.id,
            "choices": [{"index": 0, "message": message,
                         "finish_reason": finish}],
            "usage": {"prompt_tokens": 0, "completion_tokens": 0,
                      "total_tokens": 0},
        })

    # -- OpenAI Responses ----------------------------------------------

    def _handle_responses(self, payload: dict[str, Any]) -> None:
        config = self._config_or_401()
        spec = resolve_model(payload.get("model"),
                             effort=extract_thinking_level(payload))
        messages = responses_input_to_messages(payload)
        prompt = flatten_messages(messages,
                                  system=payload.get("instructions"))
        prompt, tools = prepare_prompt(prompt, payload)
        answer = generate_text(prompt, spec, config)
        calls = parse_tool_calls(answer, tools) if tools else []
        response_id = _new_id("resp")
        created = int(time.time())

        output: list[dict[str, Any]] = []
        if calls:
            for call in calls:
                output.append({
                    "type": "function_call",
                    "id": _new_id("fc"),
                    "call_id": _new_id("call"),
                    "name": call["name"],
                    "arguments": json.dumps(call["arguments"],
                                            ensure_ascii=False),
                    "status": "completed",
                })
        else:
            output.append({
                "type": "message",
                "id": _new_id("msg"),
                "role": "assistant",
                "status": "completed",
                "content": [{"type": "output_text", "text": answer,
                             "annotations": []}],
            })
        response_obj = {
            "id": response_id,
            "object": "response",
            "created_at": created,
            "status": "completed",
            "model": spec.id,
            "output": output,
            "usage": {"input_tokens": 0, "output_tokens": 0,
                      "total_tokens": 0},
        }

        if payload.get("stream"):
            self._send_sse_headers()
            self._send_sse({"type": "response.created",
                            "response": {**response_obj, "output": [],
                                         "status": "in_progress"}},
                           event="response.created")
            for index, item in enumerate(output):
                self._send_sse({"type": "response.output_item.added",
                                "output_index": index, "item": item},
                               event="response.output_item.added")
                if item["type"] == "message":
                    for chunk in _chunk_text(answer):
                        self._send_sse(
                            {"type": "response.output_text.delta",
                             "output_index": index, "content_index": 0,
                             "item_id": item["id"], "delta": chunk},
                            event="response.output_text.delta")
                    self._send_sse(
                        {"type": "response.output_text.done",
                         "output_index": index, "content_index": 0,
                         "item_id": item["id"], "text": answer},
                        event="response.output_text.done")
                else:
                    self._send_sse(
                        {"type": "response.function_call_arguments.delta",
                         "output_index": index, "item_id": item["id"],
                         "delta": item["arguments"]},
                        event="response.function_call_arguments.delta")
                    self._send_sse(
                        {"type": "response.function_call_arguments.done",
                         "output_index": index, "item_id": item["id"],
                         "arguments": item["arguments"]},
                        event="response.function_call_arguments.done")
                self._send_sse({"type": "response.output_item.done",
                                "output_index": index, "item": item},
                               event="response.output_item.done")
            self._send_sse({"type": "response.completed",
                            "response": response_obj},
                           event="response.completed")
            return

        self._send_json(200, response_obj)

    # -- Anthropic messages --------------------------------------------

    def _handle_messages(self, payload: dict[str, Any]) -> None:
        config = self._config_or_401()
        spec = resolve_model(payload.get("model"),
                             effort=extract_thinking_level(payload))
        prompt = flatten_messages(payload.get("messages"),
                                  system=payload.get("system"))
        prompt, tools = prepare_prompt(prompt, payload)
        answer = generate_text(prompt, spec, config)
        calls = parse_tool_calls(answer, tools) if tools else []
        message_id = _new_id("msg")

        content: list[dict[str, Any]] = []
        if calls:
            for call in calls:
                content.append({
                    "type": "tool_use",
                    "id": _new_id("toolu"),
                    "name": call["name"],
                    "input": call["arguments"],
                })
            stop_reason = "tool_use"
        else:
            content.append({"type": "text", "text": answer})
            stop_reason = "end_turn"

        if payload.get("stream"):
            self._send_sse_headers()
            self._send_sse({
                "type": "message_start",
                "message": {
                    "id": message_id, "type": "message",
                    "role": "assistant", "model": spec.id, "content": [],
                    "stop_reason": None, "stop_sequence": None,
                    "usage": {"input_tokens": 0, "output_tokens": 0},
                },
            }, event="message_start")
            for index, block in enumerate(content):
                if block["type"] == "text":
                    self._send_sse({
                        "type": "content_block_start", "index": index,
                        "content_block": {"type": "text", "text": ""},
                    }, event="content_block_start")
                    for chunk in _chunk_text(block["text"]):
                        self._send_sse({
                            "type": "content_block_delta", "index": index,
                            "delta": {"type": "text_delta", "text": chunk},
                        }, event="content_block_delta")
                else:
                    self._send_sse({
                        "type": "content_block_start", "index": index,
                        "content_block": {
                            "type": "tool_use", "id": block["id"],
                            "name": block["name"], "input": {}},
                    }, event="content_block_start")
                    self._send_sse({
                        "type": "content_block_delta", "index": index,
                        "delta": {
                            "type": "input_json_delta",
                            "partial_json": json.dumps(
                                block["input"], ensure_ascii=False)},
                    }, event="content_block_delta")
                self._send_sse({"type": "content_block_stop",
                                "index": index},
                               event="content_block_stop")
            self._send_sse({
                "type": "message_delta",
                "delta": {"stop_reason": stop_reason,
                          "stop_sequence": None},
                "usage": {"output_tokens": 0},
            }, event="message_delta")
            self._send_sse({"type": "message_stop"}, event="message_stop")
            return

        self._send_json(200, {
            "id": message_id,
            "type": "message",
            "role": "assistant",
            "model": spec.id,
            "content": content,
            "stop_reason": stop_reason,
            "stop_sequence": None,
            "usage": {"input_tokens": 0, "output_tokens": 0},
        })


def make_server(host: str = DEFAULT_HOST,
                port: int = DEFAULT_PORT) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer((host, port), GeminiWebHandler)
    server.daemon_threads = True
    return server


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Gemini web sidecar for Urmate Local Gateway")
    parser.add_argument(
        "--port", type=int,
        default=int(os.environ.get("GEMINIWEB_PORT", DEFAULT_PORT)),
        help="Port to listen on (default: GEMINIWEB_PORT or 8767)")
    parser.add_argument(
        "--config", default=None,
        help="Path to config.json (default: GEMINIWEB_CONFIG or "
             "config.json beside this script)")
    args = parser.parse_args(argv)
    if args.config:
        os.environ["GEMINIWEB_CONFIG"] = args.config
    config = load_config()
    server = make_server(DEFAULT_HOST, args.port)
    print(f"Gemini web sidecar listening on http://{DEFAULT_HOST}:{args.port} "
          f"(cookie_configured={config.cookie_configured}, "
          f"xsrf_configured={config.xsrf_configured})", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("Shutting down.", flush=True)
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
