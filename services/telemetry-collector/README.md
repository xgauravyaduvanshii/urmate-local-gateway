# Telemetry collector (opt-in)

Tiny stdlib-Python collector for **opt-in, aggregate-only** usage events.
MIT © Gaurav Kumar Yadav · https://urmate.tech

- The gateway sends **nothing** unless the user explicitly enables telemetry
  (`ulg telemetry on`); default is off, and turning it off stops collection
  immediately.
- Accepted payload: an allow-listed event name plus coarse dimensions
  (version, OS/arch, bucketed counts, a random install id). Anything else —
  prompts, completions, keys, paths, emails, free text — is rejected with
  422 and never stored. See `ALLOWED_EVENTS` / `ALLOWED_FIELDS` in
  `server.py`; tests pin the rejection behaviour.
- Storage is append-only JSONL on the operator's disk. No third-party
  analytics, no IP logging.

```bash
python3 server.py --port 20210 --data ./telemetry.jsonl
curl -X POST http://127.0.0.1:20210/v1/events \
  -d '{"event":"app_start","version":"0.3.0","os":"linux"}'
curl http://127.0.0.1:20210/stats
python3 -m unittest discover -s services/telemetry-collector -v
```

Self-hosting note: bind loopback or put it behind your own reverse proxy
with TLS; the collector itself does no auth because payloads are anonymous
aggregates, but rate-limit at the proxy if exposed.
