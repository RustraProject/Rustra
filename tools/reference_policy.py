"""Check that the isolated comparison dependency cannot enter a Rustra graph."""

import tomllib
import unittest
from contextlib import redirect_stderr
from copy import deepcopy
from io import StringIO

from repository import ROOT, check_advisory_regressions


class GraphPolicy(unittest.TestCase):
    external = "fixtures/reference/summer/Cargo.lock"

    def setUp(self):
        self.lock = tomllib.loads((ROOT / self.external).read_text(encoding="utf-8"))

    def test_external_notice_is_visible(self):
        log = StringIO()
        with redirect_stderr(log):
            self.assertEqual(list(check_advisory_regressions(self.lock, self.external)), [])
        self.assertIn("RUSTSEC-2026-0543", log.getvalue())

    def test_scope_and_integrity(self):
        chrono = next(p for p in self.lock["package"] if p["name"] == "chrono")
        for manifest in ["Cargo.lock", "fixtures/reference/Cargo.lock", "fixtures/web/Cargo.lock"]:
            self.assertTrue(list(check_advisory_regressions({"package": [chrono]}, manifest)))
        for key in ["checksum", "version"]:
            edited = deepcopy(self.lock)
            next(p for p in edited["package"] if p["name"] == "chrono")[key] = "changed"
            self.assertTrue(list(check_advisory_regressions(edited, self.external)))
        self.lock["package"].append({"name": "rustra-core", "version": "0.1.0"})
        with redirect_stderr(StringIO()):
            self.assertTrue(list(check_advisory_regressions(self.lock, self.external)))

    def test_rustra_graphs(self):
        for manifest in ["Cargo.lock", "fixtures/reference/Cargo.lock"]:
            lock = tomllib.loads((ROOT / manifest).read_text(encoding="utf-8"))
            self.assertEqual(list(check_advisory_regressions(lock, manifest)), [])


if __name__ == "__main__":
    unittest.main()
