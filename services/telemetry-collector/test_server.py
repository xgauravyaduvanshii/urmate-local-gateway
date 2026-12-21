"""Offline tests: python3 -m unittest discover -s services/telemetry-collector -v"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
from server import validate  # noqa: E402


class ValidateTests(unittest.TestCase):
    def test_accepts_aggregate_event(self):
        clean, err = validate({"event": "app_start", "version": "0.3.0", "os": "linux"})
        self.assertIsNone(err)
        self.assertEqual(clean["event"], "app_start")
        self.assertIn("received_at", clean)

    def test_rejects_unknown_event_and_fields(self):
        self.assertIsNotNone(validate({"event": "prompt_sent"})[1])
        self.assertIsNotNone(validate({"event": "app_start", "hostname": "x"})[1])

    def test_rejects_secret_shaped_fields(self):
        for field in ("api_key", "token", "prompt", "file_path", "email"):
            clean, err = validate({"event": "app_start", field: "x"})
            self.assertIsNone(clean, field)
            self.assertIsNotNone(err, field)

    def test_rejects_long_and_nested_values(self):
        self.assertIsNotNone(validate({"event": "app_start", "os": "x" * 100})[1])
        self.assertIsNotNone(validate({"event": "app_start", "os": {"a": 1}})[1])


if __name__ == "__main__":
    unittest.main()
