#!/usr/bin/env python3
"""ChatGPT web sidecar for Urmate Local Gateway.

Clean-room, standard-library-only service exposing the user's own
chatgpt.com session through OpenAI Chat/Responses and Anthropic Messages
endpoints. Binds 127.0.0.1:8768 (CHATGPTWEB_PORT). Config from
CHATGPTWEB_CONFIG or config.json beside this script: {"cookie": "...",
"device_id": "...", "language": "en-US"}. Secrets are never logged.
Protocol: GET /api/auth/session (access token) -> POST
/backend-api/sentinel/chat-requirements (proof-of-work) -> POST
/backend-api/conversation (SSE).
Owner: Gaurav Kumar Yadav — urmate.tech, MIT.
"""
from __future__ import annotations
import argparse, base64, hashlib, json, os, random, re, time, urllib.error, urllib.request, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PORT = int(os.environ.get("CHATGPTWEB_PORT", "8768"))

# Current picker (verified from the chatgpt.com model menu, Dec 2026):
# Latest (default) plus GPT-6.2 Astra/Sol, GPT-6.1 Terra, GPT-6 Luna,
# and older GPT-6 Sol, GPT-6.1 Sol, GPT-6 Astra, GPT-5.6 Sol/Terra/Luna.
# Effort levels include Extra High. Every previously published id keeps
# working as an alias; plan gating is enforced upstream.
EFFORT_LEVELS = ["low", "medium", "high", "extra-high"]
MODEL_CATALOG = [
    {"id": "latest", "display_name": "Latest", "plan_badge": "Default",
     "default": True, "aliases": ["auto", "chatgpt-auto", "default"]},
    {"id": "gpt-6.2-astra", "display_name": "GPT-6.2 Astra",
     "plan_badge": "Plus", "thinking": True,
     "aliases": ["gpt-5.2-thinking", "o4-mini", "gpt-6-2-astra"]},
    {"id": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol",
     "plan_badge": "Plus", "aliases": ["gpt-5.2", "gpt-4o", "gpt-6-2-sol"]},
    {"id": "gpt-6.1-terra", "display_name": "GPT-6.1 Terra",
     "plan_badge": "Plus", "aliases": ["gpt-5.1", "gpt-4.1", "gpt-6-1-terra"]},
    {"id": "gpt-6-luna", "display_name": "GPT-6 Luna",
     "plan_badge": "Free",
     "aliases": ["gpt-5.2-mini", "gpt-4o-mini", "gpt-6-0-luna"]},
    {"id": "gpt-6-sol", "display_name": "GPT-6 Sol",
     "plan_badge": "Older", "aliases": ["gpt-5", "gpt-6-0-sol"]},
    {"id": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol",
     "plan_badge": "Older", "aliases": ["gpt-6-1-sol"]},
    {"id": "gpt-6-astra", "display_name": "GPT-6 Astra",
     "plan_badge": "Older", "thinking": True, "aliases": ["gpt-6-0-astra"]},
    {"id": "gpt-5.6-sol", "display_name": "GPT-5.6 Sol",
     "plan_badge": "Older", "aliases": ["gpt-5-6-sol"]},
    {"id": "gpt-5.6-terra", "display_name": "GPT-5.6 Terra",
     "plan_badge": "Older", "aliases": ["gpt-5-6-terra"]},
    {"id": "gpt-5.6-luna", "display_name": "GPT-5.6 Luna",
     "plan_badge": "Older", "aliases": ["gpt-5-mini", "gpt-5-6-luna"]},
]
for _spec in MODEL_CATALOG:
    _spec.setdefault("default", False)
    _spec.setdefault("thinking", False)
    _spec["verified"] = True
    _spec["effort_levels"] = list(EFFORT_LEVELS)
MODELS = [spec["id"] for spec in MODEL_CATALOG]
DEFAULT_MODEL = MODELS[0]  # latest
MODEL_ALIASES = {alias: spec["id"] for spec in MODEL_CATALOG
                 for alias in spec["aliases"]}
_SPECS = {spec["id"]: spec for spec in MODEL_CATALOG}

def normalize_effort(value):
    """Canonical reasoning-effort level, or '' when unset/unknown."""
    text = str(value or "").strip().lower()
    if text in EFFORT_LEVELS:
        return text
    return {"minimal": "low", "none": "low", "extra": "extra-high",
            "extra_high": "extra-high", "extrahigh": "extra-high",
            "max": "extra-high", "xhigh": "extra-high"}.get(text, "")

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
            return "low" if budget <= 2048 else "medium" if budget <= 8192 else "extra-high"
    return ""

def resolve_model(model_id=None, effort=""):
    """Resolve a model id/legacy alias plus optional effort.

    Accepts an ``@effort=low|medium|high|extra-high`` suffix (``@think=`` too).
    Returns ``{id, upstream_id, effort, spec}``; unknown ids pass
    through unchanged (as before) so newer upstream models still work.
    """
    raw = str(model_id or "").strip() or DEFAULT_MODEL
    suffix_effort = ""
    match = re.match(r"^(.+?)@(?:effort|think)=([a-z-]+)$", raw, re.I)
    if match:
        raw, suffix_effort = match.group(1), normalize_effort(match.group(2))
    canonical = raw if raw in _SPECS else MODEL_ALIASES.get(raw, raw)
    spec = _SPECS.get(canonical)
    return {"id": canonical, "upstream_id": canonical,
            "effort": suffix_effort or normalize_effort(effort),
            "spec": spec}

def model_metadata(spec):
    return {"id": spec["id"], "object": "model", "owned_by": "chatgptweb",
            "display_name": spec["display_name"],
            "plan_badge": spec["plan_badge"], "default": spec["default"],
            "thinking": spec["thinking"], "verified": spec["verified"],
            "effort_levels": spec["effort_levels"],
            "aliases": list(spec["aliases"])}
UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"

class ApiError(Exception):
    def __init__(self, status, message, code="chatgpt_web_error"):
        self.status, self.message, self.code = status, message, code

def load_config():
    p = Path(os.environ.get("CHATGPTWEB_CONFIG", Path(__file__).with_name("config.json")))
    cfg = {}
    if p.is_file():
        try: cfg = json.loads(p.read_text())
        except Exception: cfg = {}
    return {
        "cookie": os.environ.get("CHATGPTWEB_COOKIE", cfg.get("cookie", "")),
        "device_id": os.environ.get("CHATGPTWEB_DEVICE_ID", cfg.get("device_id", "")),
        "language": cfg.get("language", "en-US"),
    }

def proof_token(seed, difficulty):
    """Sentinel proof-of-work: sha3-512(seed+base64(config)) prefix <= difficulty."""
    config = [random.choice([3008, 4010, 6000]), time.strftime("%a %b %d %Y %H:%M:%S GMT%z"),
              4294705152, 0, UA, "https://chatgpt.com/", "en", "en-US", 4294705152,
              "plugins−[object PluginArray]", "_reactListeningcfilawjnerp", "alert"]
    for i in range(500000):
        config[3] = i
        base = base64.b64encode(json.dumps(config, separators=(",", ":")).encode()).decode()
        if hashlib.sha3_512((seed + base).encode()).hexdigest()[:len(difficulty)] <= difficulty:
            return "gAAAAAB" + base
    raise ApiError(502, "Could not solve ChatGPT proof-of-work challenge.")

# --- Assistant-text sanitization -------------------------------------------
# chatgpt.com sometimes mixes internal render/tool markup into the assistant
# text stream (generative-UI payloads such as ADIL.render(__dil.jsx(...)),
# genui/modelDataBindings objects, {"key":"body:0"} node fragments) and can
# repeat the greeting line. That markup is for the web UI, not API clients,
# so it is stripped from extracted text in every format, streaming included.
# Fenced code blocks and {"tool_calls": ...} payloads are left untouched:
# there the same strings are intentional content.

_GREETING_RE = re.compile(
    r"^(?:hi|hello|hey|namaste|greetings|"
    r"good\s+(?:morning|afternoon|evening|day))\b", re.I)
_CALL_RE = re.compile(r"\b(?:ADIL|__dil)\s*\.\s*(?:render|jsx)\b\s*(\()?")
_BODY_KEY_RE = re.compile(r"""["']key["']\s*:\s*["']body:\d+["']""")
_GENUI_RE = re.compile(r"(?<![\w-])(?:(?i:genui)|modelDataBindings)(?![\w-])")
# Suffixes that may still grow into internal markup; streaming holds these
# back until the next delta decides what they are.
_MARKER_PREFIXES = ("ADIL.render(", "ADIL.jsx(", "__dil.jsx(", "__dil.render(",
                    "genui", "modelDataBindings", '"genui"', "'genui'",
                    '"modelDataBindings"', '{"key":"body:', '{"key": "body:',
                    "{'key':'body:", '"key":"body:', '"key": "body:')

def _balanced_end(text, start):
    """Index just past the bracket construct opening at ``start``.

    Quote-aware; an unbalanced construct runs to the end of the text (it is
    either still streaming in or truncated internal markup either way).
    """
    pairs = {"{": "}", "[": "]", "(": ")"}
    stack, quote, escaped = [], "", False
    for i in range(start, len(text)):
        c = text[i]
        if quote:
            if escaped: escaped = False
            elif c == "\\": escaped = True
            elif c == quote: quote = ""
        elif c in "\"'`": quote = c
        elif c in pairs: stack.append(pairs[c])
        elif c in "}])":
            if stack and c == stack[-1]:
                stack.pop()
                if not stack: return i + 1
            elif not stack:
                return i
    return len(text)

def _enclosing_start(text, pos):
    """Start of the innermost {/[ enclosing ``pos``, or None.

    Only double quotes count as string delimiters here: apostrophes in
    prose before a payload must not hide the enclosing object.
    """
    stack, quote, escaped = [], False, False
    for i in range(pos):
        c = text[i]
        if quote:
            if escaped: escaped = False
            elif c == "\\": escaped = True
            elif c == '"': quote = False
        elif c == '"': quote = True
        elif c in "{[(": stack.append((c, i))
        elif c in "}])" and stack and "}])".index(c) == "{[(".index(stack[-1][0]):
            stack.pop()
    if stack and stack[-1][0] in "{[":
        return stack[-1][1]
    return None

def _in_json_string(text, pos):
    """True when ``pos`` sits inside a larger JSON string value, where
    markup-looking words are quoted content rather than live markup."""
    quote_at, escaped = -1, False
    for i in range(pos):
        c = text[i]
        if quote_at >= 0:
            if escaped: escaped = False
            elif c == "\\": escaped = True
            elif c == '"': quote_at = -1
        elif c == '"': quote_at = i
    if quote_at < 0:
        return False
    before = text[:quote_at].rstrip()
    if not before or before[-1] not in ":{[,":
        return False  # a prose quote, not a JSON string
    end = quote_at + 1
    while end < len(text):
        if text[end] == "\\": end += 1
        elif text[end] == '"': break
        end += 1
    # A string holding exactly the marker ({"type":"genui"}) is markup;
    # a string holding a sentence that mentions it is content.
    return bool(text[quote_at + 1:pos].strip() or text[pos:end].strip()
                not in ("genui", "modelDataBindings"))

def _markup_span(text):
    """Earliest (start, end) internal-markup span in ``text``, or None."""
    candidates = []
    for m in _CALL_RE.finditer(text):
        if _in_json_string(text, m.start()):
            continue
        end = _balanced_end(text, m.end() - 1) if m.group(1) else m.end()
        candidates.append((m.start(), end))
    for m in _BODY_KEY_RE.finditer(text):
        if _in_json_string(text, m.start()):
            continue
        start = _enclosing_start(text, m.start())
        if start is None:
            candidates.append((m.start(), m.end()))
        else:
            candidates.append((start, _balanced_end(text, start)))
    for m in _GENUI_RE.finditer(text):
        if _in_json_string(text, m.start()):
            continue
        start = m.start()
        if start and text[start - 1] in "\"'":
            start -= 1  # opening quote of a "genui" key/value
        rest = text[m.end():]
        key = re.match(r"""["']?\s*[:=]\s*""", rest)
        value_char = rest[key.end():key.end() + 1] if key else ""
        if key and value_char and value_char in "{[(\"'":
            # "genui": {...} / modelDataBindings: [...] — drop the pair,
            # keeping any sibling fields of the enclosing object.
            value_at = m.end() + key.end()
            if text[value_at] in "{[(":
                end = _balanced_end(text, value_at)
            else:
                end = value_at + 1
                while end < len(text) and text[end] != text[value_at]:
                    end += 2 if text[end] == "\\" else 1
                end = min(end + 1, len(text))
            if text[end:end + 1] == ",":
                end += 1
            candidates.append((start, end))
            continue
        enclosing = _enclosing_start(text, m.start())
        if enclosing is not None:
            # {"type":"genui", ...} — the whole object is the payload.
            candidates.append((enclosing, _balanced_end(text, enclosing)))
        elif rest[:1] and rest[:1] in "{[(":
            candidates.append((start, _balanced_end(text, m.end())))
        elif not text[:m.start()].strip() or text[:m.start()].rstrip().endswith("\n"):
            line_end = text.find("\n", m.end())
            line = text[m.start():line_end if line_end >= 0 else len(text)]
            if re.search(r"[:={\[(\]]", line):
                candidates.append((start, m.start() + len(line)))
        # Otherwise it is a prose mention ("the genui feature ..."): keep.
    if not candidates:
        return None
    return min(candidates, key=lambda span: (span[0], -span[1]))

def _cleanup_remnants(text):
    """Tidy punctuation orphaned by markup removal (only called then)."""
    for _ in range(3):  # each pass can orphan the next fragment
        text = re.sub(r"""["'][\w-]+["']\s*:\s*(?=[}\]])""", "", text)
        text = re.sub(r"\{\s*\}|\[\s*\]", "", text)
        text = re.sub(r"([{\[])\s*,", r"\1", text)
        text = re.sub(r",\s*([}\]])", r"\1", text)
        text = re.sub(r",\s*,", ",", text)
    lines = [line for line in text.split("\n")
             if not re.fullmatch(r"\s*[\]\}\)\],;:]+\s*", line)
             and not re.fullmatch(r"\s*(?:const|let|var)\s+\w+\s*=\s*;?\s*", line)
             and not re.fullmatch(r"\s*(?:ADIL|__dil)(?:\.\w+)*;?\s*", line)]
    text = "\n".join(lines)
    text = re.sub(r"(?<=\S)[ \t]{2,}(?=\S)", " ", text)
    text = re.sub(r" +([,.!?;:])", r"\1", text)
    text = re.sub(r"[ \t]+\n", "\n", text)
    return re.sub(r"\n{3,}", "\n\n", text)

def _is_greeting(text):
    """A greeting line/phrase, not merely a sentence starting "Hello …"
    ("Hello world is a program." is content and is never deduped)."""
    m = _GREETING_RE.match(text)
    if not m or len(text) > 160:
        return False
    rest = text[m.end():].lstrip()
    return not rest or rest[0] in "!,.…" or bool(re.match(
        r"(?:there|everyone|everybody|friends?|folks|guys|all|you|how|"
        r"welcome)\b|[A-Z][\w'-]*(?:\s*[!,.]|\s+(?:how|welcome)\b)",
        rest, re.I))

def _dedupe_greetings(text):
    """Drop exact repeats of a greeting line/sentence. Returns (text, hit)."""
    hit = False
    while True:  # "Hello! How can I help? Hello! How can I help? Answer"
        stripped = text.lstrip()
        repeat = None
        for end in re.finditer(r"[.!?](?=\s|$)", stripped[:200]):
            candidate = stripped[:end.end()]
            rest = stripped[end.end():]
            sep = re.match(r"\s+", rest)
            if sep and _is_greeting(candidate) \
                    and rest[sep.end():].startswith(candidate):
                repeat = (candidate, sep.group(0),
                          rest[sep.end() + len(candidate):])
        if repeat is None:
            break
        candidate, sep, tail = repeat  # longest repeated greeting wins
        joiner = "\n" if "\n" in sep else " "
        text = candidate + (joiner + tail.lstrip() if tail.strip() else "")
        hit = True
    kept, seen, previous, nonempty = [], set(), "", 0
    for line in text.split("\n"):
        stripped = line.strip()
        if stripped and _is_greeting(stripped) \
                and (stripped == previous
                     or (nonempty < 3 and stripped in seen)):
            hit = True
            continue
        kept.append(line)
        if stripped:
            if _is_greeting(stripped):
                seen.add(stripped)
            previous, nonempty = stripped, nonempty + 1
    return "\n".join(kept), hit

def _salvage_prose(removed):
    """Readable strings from removed markup, for when the markup carried
    the whole reply and stripping it would leave an empty response."""
    skip = {"div", "span", "p", "section", "article", "button", "a", "ul",
            "ol", "li", "strong", "em", "code", "pre", "h1", "h2", "h3",
            "genui", "modelDataBindings", "className", "children", "key"}
    out = []
    for span in removed:
        for literal in re.findall(
                r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|`(?:\\.|[^`\\])*`',
                span):
            s = literal[1:-1].replace("\\n", "\n").replace("\\\"", '"') \
                .replace("\\'", "'").replace("\\\\", "\\").strip()
            if len(s) < 2 or not any(c.isalpha() for c in s) or s in skip \
                    or s in out or "ADIL" in s or "__dil" in s \
                    or re.fullmatch(r"body:\d+|#[0-9a-fA-F]+|https?://\S+|"
                                    r"[\w-]+(?:[./][\w-]+)+|[\w-]+:[\w-]+|"
                                    r"[a-z]+(?:-[a-z]+)+", s) \
                    or (" " not in s and not s[0].isupper()) \
                    or (" " not in s and re.search(r"[a-z][A-Z]", s)):
                continue  # tag/class/id/key/URL, not prose
            out.append(s)
    text = re.sub(r" +([,.!?;:])", r"\1", " ".join(out))
    return _dedupe_greetings(text)[0].strip()

def _protected_spans(text):
    """Fenced code blocks and {"tool_calls": ...} payloads: verbatim."""
    spans, fence_at, fence_mark, offset = [], None, "", 0
    for line in text.splitlines(keepends=True):
        stripped = line.strip()
        mark = stripped[:3] if stripped[:3] in ("```", "~~~") else ""
        if fence_at is None and mark:
            fence_at, fence_mark = offset, mark
        elif fence_at is not None and mark == fence_mark:
            spans.append((fence_at, offset + len(line)))
            fence_at = None
        offset += len(line)
    if fence_at is not None:
        spans.append((fence_at, len(text)))
    for m in re.finditer(r'\{\s*"tool_calls"\s*:', text):
        spans.append((m.start(), _balanced_end(text, m.start())))
    merged = []
    for start, end in sorted(spans):
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(merged[-1][1], end))
        else:
            merged.append((start, end))
    return merged

def sanitize_assistant_text(text, final=True):
    """Assistant text with internal render/tool markup stripped and exact
    repeated greetings deduped. ``final=False`` is for mid-stream text: a
    reply that is markup-so-far stays empty instead of salvaging prose
    that later real text would supersede."""
    if not text:
        return ""
    parts, removed, changed, pos = [], [], False, 0
    for start, end in _protected_spans(text) + [(len(text), len(text))]:
        segment, spans = text[pos:start], []
        while True:
            span = _markup_span(segment)
            if span is None:
                break
            spans.append(segment[span[0]:span[1]])
            segment = segment[:span[0]] + segment[span[1]:]
        if spans:
            segment = _cleanup_remnants(segment)
        segment, deduped = _dedupe_greetings(segment)
        parts.append(segment)
        removed.extend(spans)
        changed = changed or bool(spans) or deduped
        if start < len(text):
            parts.append(text[start:end])
            pos = end
    result = "".join(parts)
    if changed:
        result = result.strip()
    if removed and not any(c.isalnum() for c in result):
        return _salvage_prose(removed) if final else ""
    return result

def _safe_stream_prefix(clean):
    """Longest prefix of mid-stream ``clean`` that later deltas cannot
    retract: trailing whitespace, a partial markup marker, or a partial
    repeat of the greeting line are held back until they resolve."""
    end = len(clean.rstrip())
    for _ in range(4):
        held = end
        for marker in _MARKER_PREFIXES:
            for size in range(min(len(marker), end), 0, -1):
                suffix = clean[end - size:end]
                if not marker.startswith(suffix):
                    continue
                if (suffix[0].isalnum() or suffix[0] == "_") and end > size \
                        and (clean[end - size - 1].isalnum()
                             or clean[end - size - 1] == "_"):
                    continue  # inside a word, e.g. the "m" of "them"
                held = min(held, end - size)
                break
        # An unbalanced {/[ may yet become a genui/body payload object
        # ({"type":… only reveals itself once "genui" arrives); hold it
        # until it closes. Legit JSON is merely delayed, then emitted.
        stack, quote, escaped = [], False, False
        for i, c in enumerate(clean[:end]):
            if quote:
                if escaped: escaped = False
                elif c == "\\": escaped = True
                elif c == '"': quote = False
            elif c == '"': quote = True
            elif c in "{[": stack.append(i)
            elif c in "}]" and stack: stack.pop()
        if stack:
            held = min(held, stack[0])
        last_line = clean[:end].rsplit("\n", 1)[-1]
        if re.fullmatch(r"\s*(?:c|co|con|cons|const|l|le|let|v|va|var|"
                        r"(?:const|let|var)\s+[\w$]*\s*=?)\s*", last_line):
            held = min(held, end - len(last_line))
        lines = [line.strip() for line in clean[:end].split("\n") if line.strip()]
        if len(lines) >= 2 and _is_greeting(lines[-2]) \
                and lines[-2].startswith(lines[-1]) and lines[-1] != lines[-2]:
            held = min(held, clean[:end].rfind("\n") + 1)
        for cand in re.finditer(r"[.!?](?=\s|$)", clean[:min(end, 200)]):
            candidate, rest = clean[:cand.end()], clean[cand.end():end]
            sep = re.match(r"\s+", rest)
            if sep and _is_greeting(candidate):
                tail = rest[sep.end():]
                if tail and "\n" not in tail and tail != candidate \
                        and candidate.startswith(tail):
                    held = min(held, cand.end())
        new_end = len(clean[:held].rstrip())
        if new_end == end:
            break
        end = new_end
    return clean[:end]

class Client:
    def __init__(self):
        self.cfg = load_config(); self._token = ""; self._token_at = 0
    def _req(self, method, path, body=None, headers=None, stream=False):
        h = {"User-Agent": UA, "Cookie": self.cfg["cookie"], "Content-Type": "application/json",
             "Oai-Language": self.cfg["language"]}
        if self.cfg["device_id"]: h["Oai-Device-Id"] = self.cfg["device_id"]
        h.update(headers or {})
        req = urllib.request.Request("https://chatgpt.com" + path, method=method,
            data=json.dumps(body).encode() if body is not None else None, headers=h)
        try:
            return urllib.request.urlopen(req, timeout=180)
        except urllib.error.HTTPError as e:
            raise ApiError(502 if e.code >= 500 else e.code,
                           f"chatgpt.com returned HTTP {e.code}. Session may be expired; re-sync cookies via the extension.")
        except Exception as e:
            raise ApiError(502, f"Could not reach chatgpt.com: {e}")
    def token(self):
        if not self.cfg["cookie"]:
            raise ApiError(401, "ChatGPT cookie is not configured. Sync chatgpt.com cookies with the Urmate extension, then retry.", "cookie_not_configured")
        if self._token and time.time() - self._token_at < 600: return self._token
        with self._req("GET", "/api/auth/session") as r:
            data = json.loads(r.read() or b"{}")
        if not data.get("accessToken"):
            raise ApiError(401, "No ChatGPT access token in session. Sign in at chatgpt.com and re-sync cookies.", "no_access_token")
        self._token, self._token_at = data["accessToken"], time.time()
        return self._token
    def headers(self):
        return {"Authorization": "Bearer " + self.token()}
    def chat(self, model, prompt, on_delta=None, effort=""):
        resolved = resolve_model(model, effort)
        model = resolved["upstream_id"]
        h = self.headers()
        with self._req("POST", "/backend-api/sentinel/chat-requirements", {}, h) as r:
            reqs = json.loads(r.read() or b"{}")
        pow_ = reqs.get("proofofwork") or {}
        if pow_.get("required"):
            h["Openai-Sentinel-Proof-Token"] = proof_token(pow_["seed"], pow_["difficulty"])
        if reqs.get("token"):
            h["Openai-Sentinel-Chat-Requirements-Token"] = reqs["token"]
        body = {"action": "next", "model": model or DEFAULT_MODEL,
                "messages": [{"id": str(uuid.uuid4()), "author": {"role": "user"},
                              "content": {"content_type": "text", "parts": [prompt]},
                              "create_time": time.time()}],
                "conversation_mode": {"kind": "primary_assistant"},
                "parent_message_id": "client-created-root",
                "enable_message_followups": False, "supports_buffering": True,
                "supported_encodings": ["v1"],
                "suggestions": ["reason"] if (re.match(r"^o\d", model or "")
                    or (resolved["spec"] or {}).get("thinking")) else []}
        if resolved["effort"]:
            # Best-effort: only sent when explicitly requested.
            body["reasoning_effort"] = resolved["effort"]
        # ``raw`` is the untouched upstream text (snapshot deltas are
        # diffed against it); clients only ever see sanitized text, and
        # streamed deltas are held back while they could still turn out
        # to be internal markup or a repeated greeting.
        raw, emitted = "", ""
        with self._req("POST", "/backend-api/conversation", body, {**h, "Accept": "text/event-stream"}) as r:
            for line_bytes in r:
                line = line_bytes.decode("utf-8", "ignore").strip()
                if not line.startswith("data:"): continue
                data = line[5:].strip()
                if not data or data == "[DONE]": continue
                try: obj = json.loads(data)
                except Exception: continue
                delta = extract_delta(obj, raw)
                if delta:
                    raw += delta
                    if on_delta:
                        safe = _safe_stream_prefix(
                            sanitize_assistant_text(raw, final=False))
                        if safe.startswith(emitted) and len(safe) > len(emitted):
                            on_delta(safe[len(emitted):])
                            emitted = safe
        text = sanitize_assistant_text(raw)
        if on_delta and text.startswith(emitted) and len(text) > len(emitted):
            on_delta(text[len(emitted):])
        return text

def extract_delta(obj, current=""):
    """Delta text from a conversation SSE event (patch or full message).

    Only the assistant's final text counts: patches to metadata/genui or
    other paths, non-text content, tool recipients, and analysis/commentary
    channels are internal and must not leak into API responses.
    """
    if not isinstance(obj, dict):
        return ""
    if "message" in obj:
        msg = obj.get("message") or {}
        if not isinstance(msg, dict):
            return ""
        content = msg.get("content") or {}
        if not isinstance(content, dict) \
                or content.get("content_type") not in ("text", "multimodal_text") \
                or (msg.get("author") or {}).get("role") != "assistant" \
                or msg.get("recipient") not in (None, "all") \
                or msg.get("channel") not in (None, "final"):
            return ""
        parts = content.get("parts") or []
        full = "".join(part for part in parts if isinstance(part, str))
        return full[len(current):] if full.startswith(current) else ""
    path, value = obj.get("p"), obj.get("v")
    if isinstance(path, str) and path:
        if not re.search(r"(?:^|/)message/content/parts/\d+$", path) \
                or not isinstance(value, str):
            return ""
        if obj.get("o") == "replace":  # full snapshot, not an append
            return value[len(current):] if value.startswith(current) else ""
        return value
    if isinstance(value, str):
        return value
    if isinstance(value, list):
        return "".join(extract_delta(item, current) for item in value)
    if isinstance(value, dict):
        return extract_delta(value, current)
    return ""

def prompt_from_messages(messages):
    parts = []
    for m in messages or []:
        c = m.get("content", "")
        if isinstance(c, list):
            c = "".join(x.get("text", "") for x in c if isinstance(x, dict) and x.get("type") in ("text", "input_text"))
        if c: parts.append((m.get("role", "user"), str(c)))
    if len(parts) == 1: return parts[0][1]
    return "\n".join(f"[{r}] {t}" for r, t in parts)

def tool_instruction(tools):
    if not tools: return ""
    names = []
    for t in tools:
        f = t.get("function") or t
        if f.get("name"): names.append(f"{f['name']}: {str(f.get('description',''))[:200]} schema={json.dumps(f.get('parameters') or f.get('input_schema') or {})[:400]}")
    return ("\n\nYou may call tools. To call, reply with ONLY JSON: "
            '{"tool_calls":[{"name":"<name>","arguments":{...}}]}\nTools:\n' + "\n".join(names))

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
                        "function": {"name": c["name"], "arguments": args if isinstance(args, str) else json.dumps(args)}})
    return out or None

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send_json(self, status, obj):
        b = json.dumps(obj).encode()
        self.send_response(status); self.send_header("Content-Type", "application/json")
        self.send_header("Access-Control-Allow-Origin", "*"); self.send_header("Content-Length", str(len(b)))
        self.end_headers(); self.wfile.write(b)
    def error_json(self, e):
        self.send_json(e.status, {"error": {"message": e.message, "type": "api_error", "code": e.code}})
    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"{}") if n else {}
    def do_GET(self):
        if self.path in ("/health", "/healthz"):
            cfg = load_config()
            return self.send_json(200, {"ok": True, "feature": "chatgptweb", "cookie_configured": bool(cfg["cookie"]), "default_model": DEFAULT_MODEL, "models": MODELS})
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            return self.send_json(200, {"object": "list", "data": [model_metadata(spec) for spec in MODEL_CATALOG]})
        return self.error_json(ApiError(404, "Not found."))
    def do_POST(self):
        try:
            body = self.body(); client = Client()
            resolved = resolve_model(body.get("model"), extract_effort(body))
            model, effort = resolved["id"], resolved["effort"]
            if self.path.rstrip("/") in ("/v1/chat/completions", "/chat/completions"):
                prompt = prompt_from_messages(body.get("messages")) + tool_instruction(body.get("tools"))
                if body.get("stream"):
                    return self.stream_chat(client, model, prompt, effort)
                text = sanitize_assistant_text(client.chat(model, prompt, effort=effort))
                calls = parse_tool_calls(text) if body.get("tools") else None
                msg = {"role": "assistant", "content": None if calls else text}
                if calls: msg["tool_calls"] = calls
                return self.send_json(200, {"id": "chatcmpl-" + uuid.uuid4().hex[:12], "object": "chat.completion",
                    "created": int(time.time()), "model": model,
                    "choices": [{"index": 0, "message": msg, "finish_reason": "tool_calls" if calls else "stop"}],
                    "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}})
            if self.path.rstrip("/") == "/v1/responses":
                inp = body.get("input")
                prompt = inp if isinstance(inp, str) else prompt_from_messages(inp if isinstance(inp, list) else [])
                if body.get("instructions"): prompt = body["instructions"] + "\n" + prompt
                text = sanitize_assistant_text(client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort))
                calls = parse_tool_calls(text) if body.get("tools") else None
                output = ([{"type": "function_call", "call_id": c["id"], "name": c["function"]["name"],
                            "arguments": c["function"]["arguments"]} for c in calls] if calls else
                          [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]}])
                return self.send_json(200, {"id": "resp_" + uuid.uuid4().hex[:12], "object": "response",
                    "model": model, "output": output, "output_text": "" if calls else text, "status": "completed"})
            if self.path.rstrip("/") == "/v1/messages":
                prompt = prompt_from_messages(body.get("messages"))
                if body.get("system"): prompt = str(body["system"]) + "\n" + prompt
                text = sanitize_assistant_text(client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort))
                calls = parse_tool_calls(text) if body.get("tools") else None
                content = ([{"type": "tool_use", "id": c["id"], "name": c["function"]["name"],
                             "input": json.loads(c["function"]["arguments"] or "{}")} for c in calls] if calls else
                           [{"type": "text", "text": text}])
                return self.send_json(200, {"id": "msg_" + uuid.uuid4().hex[:12], "type": "message", "role": "assistant",
                    "model": model, "content": content, "stop_reason": "tool_use" if calls else "end_turn",
                    "usage": {"input_tokens": 0, "output_tokens": 0}})
            return self.error_json(ApiError(404, "Not found."))
        except ApiError as e: return self.error_json(e)
        except Exception as e: return self.error_json(ApiError(500, str(e)))
    def stream_chat(self, client, model, prompt, effort=""):
        self.send_response(200); self.send_header("Content-Type", "text/event-stream")
        self.send_header("Access-Control-Allow-Origin", "*"); self.end_headers()
        cid = "chatcmpl-" + uuid.uuid4().hex[:12]
        def emit(delta, finish=None):
            chunk = {"id": cid, "object": "chat.completion.chunk", "created": int(time.time()), "model": model,
                     "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode()); self.wfile.flush()
        try:
            emit({"role": "assistant"})
            client.chat(model, prompt, on_delta=lambda d: emit({"content": d}), effort=effort)
            emit({}, "stop")
        except ApiError as e:
            emit({"content": f"[Error: {e.message}]"}, "stop")
        self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--port", type=int, default=PORT)
    ap.add_argument("--host", default="127.0.0.1"); a = ap.parse_args()
    print(f"ChatGPT Web sidecar on http://{a.host}:{a.port}", flush=True)
    ThreadingHTTPServer((a.host, a.port), Handler).serve_forever()
