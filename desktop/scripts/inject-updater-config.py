#!/usr/bin/env python3
"""Inject Tauri updater config for signed release builds.

The committed tauri.conf.json intentionally has NO plugins.updater entry
(a placeholder pubkey would break unsigned/dev builds). When the release
owner configures signing in CI — repository variable
TAURI_UPDATER_PUBKEY plus secret TAURI_SIGNING_PRIVATE_KEY — this script
writes desktop/src-tauri/tauri.updater.conf.json, which the workflow
passes to `tauri build --config ...`, enabling signed updater artifacts
and the GitHub-releases latest.json endpoint.

Prints the extra CLI args (possibly empty) on stdout for $GITHUB_OUTPUT.
MIT (c) Gaurav Kumar Yadav, urmate.tech
"""
import json
import os
import sys

pubkey = os.environ.get("TAURI_UPDATER_PUBKEY", "").strip()
if not pubkey:
    print("")  # unsigned build: no updater config, no updater artifacts
    sys.exit(0)

repo = os.environ.get("GITHUB_REPOSITORY", "xgauravyaduvanshii/urmate-local-gateway")
config = {
    "bundle": {"createUpdaterArtifacts": True},
    "plugins": {
        "updater": {
            "endpoints": [
                f"https://github.com/{repo}/releases/latest/download/latest.json"
            ],
            "pubkey": pubkey,
            "windows": {"installMode": "passive"},
        }
    },
}
out = os.path.join(
    os.path.dirname(__file__), "..", "src-tauri", "tauri.updater.conf.json"
)
with open(out, "w") as f:
    json.dump(config, f, indent=2)
print("--config src-tauri/tauri.updater.conf.json", file=sys.stderr)
print("--config src-tauri/tauri.updater.conf.json")
