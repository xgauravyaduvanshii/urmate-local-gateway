#!/usr/bin/env python3
"""Tests for make-latest-json.py (updater manifest generation).

Run: python3 -m unittest desktop/scripts/test_make_latest_json.py
MIT (c) Gaurav Kumar Yadav, urmate.tech
"""
import importlib.util
import json
import os
import tempfile
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "make_latest_json", os.path.join(_HERE, "make-latest-json.py")
)
make_latest_json = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(make_latest_json)


class BundleRankTest(unittest.TestCase):
    def test_nsis_preferred_over_msi(self):
        self.assertLess(
            make_latest_json.bundle_rank("Urmate.Local.Gateway_0.3.9_x64-setup.exe"),
            make_latest_json.bundle_rank("Urmate.Local.Gateway_0.3.9_x64_en-US.msi"),
        )
        self.assertLess(
            make_latest_json.bundle_rank("app.nsis.zip"),
            make_latest_json.bundle_rank("app.msi"),
        )


class ManifestTest(unittest.TestCase):
    def _manifest(self, bundle_names):
        with tempfile.TemporaryDirectory() as tmp:
            for name in bundle_names:
                with open(os.path.join(tmp, name + ".sig"), "w") as f:
                    f.write(f"sig-for-{name}")
            out = os.path.join(tmp, "latest.json")
            import sys
            argv = sys.argv
            try:
                sys.argv = ["make-latest-json.py", tmp, "v0.3.9", out]
                make_latest_json.main()
            finally:
                sys.argv = argv
            with open(out) as f:
                return json.load(f)

    def test_windows_updater_gets_per_user_nsis_not_msi(self):
        # Both signed bundles present: the in-app updater must be
        # offered the per-user NSIS installer, never the per-machine
        # MSI (unelevated update -> "Access denied (os error 5)").
        manifest = self._manifest([
            "Urmate.Local.Gateway_0.3.9_x64_en-US.msi",
            "Urmate.Local.Gateway_0.3.9_x64-setup.exe",
        ])
        windows = manifest["platforms"]["windows-x86_64"]
        self.assertTrue(windows["url"].endswith("-setup.exe"), windows)
        self.assertIn("-setup.exe", windows["signature"])

    def test_msi_still_used_when_no_nsis(self):
        manifest = self._manifest(["Urmate.Local.Gateway_0.3.9_x64_en-US.msi"])
        windows = manifest["platforms"]["windows-x86_64"]
        self.assertTrue(windows["url"].endswith(".msi"), windows)


if __name__ == "__main__":
    unittest.main()
