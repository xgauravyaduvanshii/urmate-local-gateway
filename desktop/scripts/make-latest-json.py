#!/usr/bin/env python3
"""Build the Tauri updater manifest (latest.json) from release artifacts.

Scans a directory of downloaded workflow artifacts for signed updater
bundles (`*.sig` files produced when TAURI_SIGNING_PRIVATE_KEY was set)
and maps them to Tauri platform keys:

  *.app.tar.gz[.sig]  -> darwin-aarch64 / darwin-x86_64 (by path/name hint)
  *.msi[.sig] / *-setup.exe[.sig] -> windows-x86_64
  *.AppImage[.sig]    -> linux-x86_64

Without signing secrets there are no .sig files; the manifest is still
written (empty platforms) so the updater endpoint never 404s — clients
simply see "no update". Unsigned artifacts are never advertised as
updates.

Usage: make-latest-json.py <artifacts-dir> <version-tag> <output-path>
Env:   GITHUB_REPOSITORY (owner/repo) for download URLs.
MIT (c) Gaurav Kumar Yadav, urmate.tech
"""
import datetime
import json
import os
import sys
import urllib.parse


def platform_for(path: str):
    name = os.path.basename(path)
    lower = path.lower()
    if name.endswith(".app.tar.gz"):
        if "x86_64" in lower or "intel" in lower:
            return "darwin-x86_64"
        return "darwin-aarch64"
    if name.endswith(".msi") or name.endswith("-setup.exe") or name.endswith(".nsis.zip"):
        return "windows-x86_64"
    if name.endswith(".AppImage"):
        return "linux-x86_64"
    return None


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    artifacts_dir, tag, output = sys.argv[1], sys.argv[2], sys.argv[3]
    repo = os.environ.get(
        "GITHUB_REPOSITORY", "xgauravyaduvanshii/urmate-local-gateway"
    )
    version = tag.lstrip("v")
    platforms = {}

    for root, _dirs, files in os.walk(artifacts_dir):
        for name in files:
            if not name.endswith(".sig"):
                continue
            bundle_name = name[: -len(".sig")]
            bundle_path = os.path.join(root, bundle_name)
            platform = platform_for(bundle_path)
            if platform is None or platform in platforms:
                continue
            with open(os.path.join(root, name)) as f:
                signature = f.read().strip()
            platforms[platform] = {
                "signature": signature,
                "url": (
                    f"https://github.com/{repo}/releases/download/"
                    f"{tag}/{urllib.parse.quote(bundle_name)}"
                ),
            }

    manifest = {
        "version": version,
        "notes": (
            f"Urmate Local Gateway {tag} — by Gaurav Kumar Yadav "
            "(https://urmate.tech). See the GitHub release for details."
        ),
        "pub_date": datetime.datetime.now(datetime.timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "platforms": platforms,
    }
    with open(output, "w") as f:
        json.dump(manifest, f, indent=2)
    if platforms:
        print(f"latest.json: {len(platforms)} signed platform(s): {sorted(platforms)}")
    else:
        print(
            "latest.json: no signed updater artifacts found "
            "(unsigned build); platforms left empty"
        )


if __name__ == "__main__":
    main()
