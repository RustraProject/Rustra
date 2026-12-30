"""Regression checks for the benchmark itself. No service credentials needed."""

import hashlib
import json
import socket
import tempfile
import unittest
from contextlib import ExitStack
from http.client import HTTPConnection
from pathlib import Path
from unittest.mock import Mock, patch

from perf_bodies import PAYLOAD, receive
from perf_common import latency
from perf_focus import LANES, WORKERS
from perf_focus_report import diagnostics, missed_windows, verify_config
from perf_focus_report import report as focus_report
from perf_hosted import METHODS, select_http, select_wal
from perf_hosted_report import report as hosted_report
from perf_interleave import BLOCKS, TARGETS, order
from perf_lab import CLIENT, DATABASE, activity, self_counts, validate_stages
from perf_lab import SERVER as SERVER_CPUS
from perf_lab_host import (
    SERVER,
    WORKLOAD,
    clone_per_request,
    database,
    slow_statements,
    variants,
)
from perf_lab_report import report as lab_report
from perf_lab_report import valid_window, validate_matrix, validate_statements
from perf_report import body_results, compare, control_results, five, report
from perf_run import (
    CASES,
    check,
    expected,
    lane,
    modes,
    recorded,
    stable,
    timing_components,
    verify_state,
)
from perf_soak import audit, growing, idle


class Harness(unittest.TestCase):
    def test_hosted_archive_matches_workflow_payload(self):
        root = Path(__file__).resolve().parents[1] / "docs/evidence/P18.09"
        data = {
            p.name: p.read_text(encoding="utf-8")
            for p in sorted(root.iterdir())
            if p.suffix in {".jsonl", ".json", ".txt"}
        }
        self.assertEqual(len(data), 17)
        payload = json.dumps(data, separators=(",", ":")).encode()
        self.assertEqual(
            hashlib.sha256(payload).hexdigest(),
            "d77f7100adb5ba1c52ef02a17318cdef6c722a30e0ccf271cb41af1df2c70f65",
        )

    def test_hosted_dispatch_requires_all_trials_and_both_widths(self):
        source = SERVER.read_text(encoding="utf-8")
        control = clone_per_request(source)
        self.assertIn("router.borrow_mut()", source)
        self.assertIn("Service::call(&mut router.clone()", control)
        self.assertNotIn("RefCell", control)
        with self.assertRaises(ValueError):
            clone_per_request(control)
        rows = [
            {
                "kind": kind,
                "target": target,
                "clients": width,
                "trial": trial,
                "p99_us": latency,
                "success_rps": 100,
                "errors": 0,
                "stable": True,
            }
            for kind in ("paced", "throughput")
            for trial in range(1, 6)
            for width in (1, 4)
            for target, latency in (
                ("raw", 100),
                ("framework", 107),
                ("candidate", 101),
            )
        ]
        self.assertEqual(select_http(rows), "candidate")
        with self.assertRaises(ValueError):
            select_http(rows[:-1])
        rows[0]["stable"] = False
        self.assertEqual(select_http(rows), "framework")
        rows[0]["stable"] = True
        for r in rows:
            if r["target"] == "candidate" and r["clients"] == 1:
                r["success_rps"] = 94
        self.assertEqual(select_http(rows), "framework")

    def test_hosted_wal_requires_stable_write_and_commit_gains(self):
        rows = [
            {
                "kind": kind,
                "trial": trial,
                "method": method,
                "errors": 0,
                "stable": True,
                "p99_us": value,
                "stages": {"commit": {"p99_us": value}},
            }
            for kind in ("paced", "sql")
            for trial in range(1, 6)
            for method, value in zip(METHODS, (100, 90), strict=True)
        ]
        self.assertEqual(select_wal(rows), "open_datasync")
        rows[1]["stable"] = False
        self.assertEqual(select_wal(rows), "fdatasync")
        rows[1]["stable"] = True
        for row in rows:
            row["stages"]["commit"]["p99_us"] = 100
        self.assertEqual(select_wal(rows), "fdatasync")
        with self.assertRaises(ValueError), database("lab", Mock(), sync="off"):
            pass

    def test_published_tables_match_archived_measurements(self):
        evidence = Path(__file__).resolve().parents[1] / "docs/evidence"
        for name, render, options in [
            ("P18", report, {}),
            ("P18.07", report, {}),
            ("P18.08", lab_report, {"partial": True}),
            ("P18.08b", lab_report, {}),
            ("P18.08c", focus_report, {"partial": True}),
            ("P18.09", hosted_report, {}),
        ]:
            with self.subTest(archive=name):
                folder = evidence / name
                expected = (folder / "results.md").read_text(encoding="utf-8")
                self.assertEqual(expected, expected.rstrip() + "\n")
                self.assertEqual(render(folder, **options), expected)

    def test_percentiles_are_nearest_rank_per_trial(self):
        self.assertEqual(
            latency(list(range(100, 0, -1))), {"p50_us": 50, "p95_us": 95, "p99_us": 99}
        )
        with self.assertRaises(ValueError):
            latency([])

    def test_contract_counts_expected_denials_only(self):
        self.assertEqual(sum(expected("auth", i)[0] == 403 for i in range(100)), 25)
        self.assertEqual(
            sum(expected("tx", i)[1] == b"rolled_back" for i in range(100)), 25
        )
        for actual in [(200, b""), (500, b""), (403, b"denied")]:
            with self.assertRaises(ValueError):
                check(actual, (403, b""))
        self.assertFalse(check((403, b""), (403, b"")))
        self.assertTrue(check((201, b""), (201, b"")))

    def test_target_decisions_require_complete_nonzero_samples(self):
        rows = [{"kind": "build", "trial": i, "us": 100} for i in range(1, 6)]
        self.assertEqual(len(five(rows, "build")), 5)
        for incomplete in [rows[:-1], rows + rows[:1]]:
            with self.assertRaises(ValueError):
                five(incomplete, "build")
        self.assertEqual(compare(rows, [{"us": 0}], "us", 10), "inconclusive")
        self.assertEqual(compare([{"us": 110}], rows, "us", 10), "+10.00% pass")
        self.assertEqual(compare([{"us": 94}], rows, "us", 5, False), "-6.00% miss")
        self.assertEqual(compare(rows, rows, "us", 5, valid=False), "inconclusive")

    def test_recheck_does_not_replace_the_original_failure(self):
        keys = {"case": "tx", "trial": 3, "clients": 4, "target": "raw"}
        rows = [
            {**keys, "kind": "paced", "errors": 1},
            {**keys, "kind": "recheck", "errors": 0},
        ]
        self.assertEqual(recorded(rows, "paced", keys)["errors"], 1)
        self.assertEqual(recorded(rows, "recheck", keys)["errors"], 0)
        self.assertIsNone(recorded(rows, "paced", {**keys, "clients": 1}))

    def test_timeout_drops_only_the_failed_request(self):
        # Keep the first socket silent. Only the next connection has a reply.
        with ExitStack() as stack:
            pairs = [socket.socketpair() for _ in range(2)]
            for pair in pairs:
                for sock in pair:
                    stack.enter_context(sock)
                    sock.settimeout(1)
            sender, receiver = pairs[0]
            sender.settimeout(0.03)
            second, peer = pairs[1]
            peer.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nrolled_back")
            sockets = iter((sender, second))

            class LocalClient(HTTPConnection):
                def connect(self):
                    self.sock = next(sockets)

            client = LocalClient("localhost")
            _, ok, errors, _, first, faults, _ = lane(client, "tx", 2, 1, 4, 24, 0)
            client.close()
            self.assertEqual((ok, errors, faults), (1, 1, {"TimeoutError": 1}))
            self.assertIn("TimeoutError", first)
            for sock, path in [(receiver, b"commit"), (peer, b"rollback")]:
                with sock.makefile("rb") as wire:
                    request = wire.read()
                self.assertTrue(
                    request.startswith(b"POST /tx/" + path + b" HTTP/1.1\r\n")
                )
                self.assertEqual(request.count(b"POST "), 1)

    def test_body_checks_payload_and_framing(self):
        client = Mock()
        response = client.getresponse.return_value
        response.status = 200
        response.getheader.return_value = str(len(PAYLOAD))
        response.read.return_value = PAYLOAD
        receive(client, "large")
        with self.assertRaises(ValueError):
            receive(client, "stream")
        response.getheader.return_value = "chunked"
        receive(client, "stream")
        response.read.return_value = PAYLOAD[:-1] + b"!"
        with self.assertRaises(ValueError):
            receive(client, "stream")

    def test_body_report_requires_complete_trials_and_valid_throughput(self):
        config = {
            "kind": "configuration",
            "bytes": 2**20,
            "chunk": 16384,
            "seconds": 3,
            "warmup": 1,
        }
        samples = [
            {
                "trial": trial,
                "target": name,
                "case": case,
                "clients": width,
                "count": 9,
                "mib_s": 3,
                "kind": "transfer",
            }
            for trial in range(1, 6)
            for name in ("raw", "framework", "coalesced")
            for case in ("large", "stream")
            for width in (1, 4)
        ]
        rows = [config, *samples, {"kind": "passed"}]
        self.assertIn("stream", body_results(rows)[-2])
        with self.assertRaises(ValueError):
            body_results(rows[:-1])
        samples[0]["mib_s"] = 42
        with self.assertRaises(ValueError):
            body_results(rows)

    def test_interleaving_balances_positions_and_requires_both_controls(self):
        rows = [
            {
                "blocks": BLOCKS,
                "targets": list(TARGETS),
                "warmup": 1,
                "seconds": 1,
                "control_tolerance_pct": 5,
            }
        ]
        for trial in range(1, 6):
            schedule = [order(trial, block) for block in range(BLOCKS)]
            for position in zip(*schedule, strict=True):
                for label in TARGETS:
                    self.assertEqual(position.count(label), 2)
            for width in (1, 4):
                for block, names in enumerate(schedule):
                    for position, label in enumerate(names):
                        count = 106 if label == "repeat" else 100
                        rows.append(
                            {
                                "kind": "block",
                                "target": label,
                                "block": block,
                                "trial": trial,
                                "clients": width,
                                "position": position,
                                "success": count,
                                "success_rps": count,
                                "seconds": 1,
                                "errors": 0,
                                "exit": 0,
                            }
                        )
        rows.append({"kind": "passed"})
        self.assertTrue(control_results(rows)[-2].endswith(" 5 |"))
        rows[1]["target"] = "repeat"
        with self.assertRaises(ValueError):
            control_results(rows)

    def test_round_trip_pairs_samples_before_ranking(self):
        self.assertEqual(
            timing_components([95, 90], [90, 1]),
            {"dispatch_p99_us": 90, "roundtrip_p99_us": 89},
        )
        for total, dispatch in [([1], [2]), ([1, 2], [1])]:
            with self.assertRaises(ValueError):
                timing_components(total, dispatch)

    def test_lab_variants_preserve_the_framework_contract(self):
        old, direct, previous_tx = variants(
            clone_per_request(SERVER.read_text(encoding="utf-8")),
            WORKLOAD.read_text(encoding="utf-8"),
        )
        self.assertIn("set_nodelay", old)
        self.assertIn("TowerToHyperService", old)
        self.assertIn("ServiceExt::oneshot", direct)
        self.assertIn("ConnectInfo(peer)", direct)
        self.assertIn("ConnectInfo(peer)", old)
        self.assertEqual(previous_tx.count("INSERT INTO"), 2)
        self.assertIn("stock>0", previous_tx)
        self.assertNotIn("WITH reserved", previous_tx)
        with self.assertRaises(ValueError):
            variants("", "")

    def test_profile_excludes_inclusive_call_cost(self):
        counters = self_counts(
            [
                "fn=(1) route",
                "0 400",
                "cfn=(2) handler",
                "calls=1 0",
                "0 900",
                "fn=(2)",
                "0 900",
                "fn=(1)",
                "+1 50",
            ]
        )
        self.assertEqual(dict(counters), {"route": 450, "handler": 900})

    def test_activity_sampling_rejects_an_empty_watch(self):
        self.assertEqual(
            activity(["wait=active,IO/WALSync", "wait=idle", "wait=IO/WALSync"]),
            {"active": 1, "IO/WALSync": 2, "idle": 1},
        )
        with self.assertRaises(RuntimeError):
            activity(["no results"])

    def test_transaction_samples_require_expected_outcome_and_time(self):
        rows = [[int(i % 4 == 3), 1000, 2000, 3000, 6000] for i in range(1024)]
        self.assertEqual(validate_stages(rows)["total"]["p99_us"], 6)
        for replacement in [
            [],
            [[1, 1000, 2000, 3000, 6000]],
            [[0, 1000, 2000, 3000, 5000]],
        ]:
            with self.assertRaises(ValueError):
                validate_stages(replacement + rows[1:])

    def test_profiled_sql_window_checks_state_and_error_count(self):
        row = {
            "case": "tx",
            "count": 1008,
            "success": 1008,
            "errors": 0,
            "elapsed_s": 42,
            "lagged": 0,
            "stable": True,
            "db": "0|756|756|999244|0",
        }
        self.assertTrue(valid_window(row, 1008, 42))
        for bad in [{"errors": 1}, {"db": "0|756|755|999244|0"}, {"lagged": 12}]:
            with self.assertRaises(ValueError):
                valid_window(row | bad, 1008, 42)

    def test_statement_counts_distinguish_mixed_and_isolated_transactions(self):
        group = {
            k: {"calls": n}
            for k, n in {
                "BEGIN": 4,
                "COMMIT": 3,
                "ROLLBACK": 1,
                "UPDATE": 4,
                "INSERT": 8,
            }.items()
        }
        validate_statements(group, 4)
        with self.assertRaises(ValueError):
            validate_statements(group, 4, mixed=True)
        group["INSERT"]["calls"] = 12
        validate_statements(group, 4, mixed=True)
        group["ROLLBACK"]["calls"] = 0
        with self.assertRaises(ValueError):
            validate_statements(group, 4, mixed=True)

    def test_error_retention_never_qualifies_as_a_stable_window(self):
        row = {
            "case": "write",
            "count": 1008,
            "errors": 1,
            "success": 1007,
            "elapsed_s": 42,
            "lagged": 0,
            "stable": False,
            "faults": {"TimeoutError": 1},
            "db": "1008|0|0|1000000|0",
        }
        with self.assertRaises(ValueError):
            valid_window(row, 1008, 42)
        self.assertFalse(valid_window(row, 1008, 42, include_failures=True))
        with self.assertRaises(ValueError):
            valid_window(row | {"stable": True}, 1008, 42, include_failures=True)

    def test_partial_matrix_requires_a_fifth_plaintext_trial_and_cannot_pass_as_full(
        self,
    ):
        rows = [
            {
                "kind": "configuration",
                "check": False,
                "cases": {k: list(v) for k, v in CASES.items()},
                "postgres": "17.12",
                "interfaces": ["lo"],
                "workers": 2,
                "pool": 8,
                "warmup": 2,
                "server_cpus": sorted(SERVER_CPUS),
                "client_cpus": sorted(CLIENT),
                "postgres_cpus": sorted(DATABASE),
            },
            {"kind": "preflight", "cases": list(CASES)},
        ]
        for trial in range(1, 5):
            for case in CASES:
                for mode in modes(case):
                    for width in (1, 4):
                        rows.append(
                            {
                                "kind": "paced",
                                "trial": trial,
                                "case": case,
                                "target": mode,
                                "clients": width,
                            }
                        )
        with self.assertRaisesRegex(ValueError, "complete matrix"):
            validate_matrix(rows, False, partial=True)
        for mode in modes("hello"):
            for width in (1, 4):
                rows.append(
                    {
                        "kind": "paced",
                        "trial": 5,
                        "case": "hello",
                        "target": mode,
                        "clients": width,
                    }
                )
        with self.assertRaisesRegex(ValueError, "complete matrix"):
            validate_matrix(rows, False)
        with self.assertRaisesRegex(ValueError, "closed observer"):
            validate_matrix(rows, False, partial=True)

    def test_batched_counts_require_each_guarded_statement(self):
        group = {
            k: {"calls": n}
            for k, n in {"BEGIN": 4, "COMMIT": 3, "ROLLBACK": 1, "WITH": 4}.items()
        }
        validate_statements(group, 4, batched=True)
        with self.assertRaises(ValueError):
            validate_statements(group, 4, batched=True, mixed=True)
        group["INSERT"] = {"calls": 4}
        validate_statements(group, 4, batched=True, mixed=True)
        group["WITH"]["calls"] = 3
        with self.assertRaises(ValueError):
            validate_statements(group, 4, batched=True, mixed=True)

    def test_focus_configuration_keeps_durability_and_cpu_sets(self):
        config = {
            "phase": "trials",
            "revision": "P18.08c",
            "build_profile": "release",
            "interfaces": ["lo"],
            "server_cpus": sorted(SERVER_CPUS),
            "client_cpus": sorted(CLIENT),
            "postgres_cpus": sorted(DATABASE),
            "workers": 2,
            "pool": 8,
            "postgres": "17.12",
            "mutations": "reserved-cte",
            "sync": "on|on|on|fdatasync",
            "wal": "separate",
            "warmup": 2,
            "cases": {key: list(value) for key, value in CASES.items()},
            "worker_cpus": list(WORKERS),
            "lane_cpus": list(LANES),
        }
        verify_config(config, "trials")
        for bad in [
            {"sync": "on|off|on|fdatasync"},
            {"wal": "default"},
            {"worker_cpus": [2, 2]},
            {"lane_cpus": [2, 3, 4, 5]},
            {"postgres_cpus": [2, 3]},
            {"pool": 2},
        ]:
            with self.assertRaises(ValueError):
                verify_config(config | bad, "trials")

    def test_placement_comparison_requires_matching_windows(self):
        rows = [{"kind": "configuration"}]
        for trial in range(1, 6):
            for pinned in (False, True):
                for target in modes("hello"):
                    rows.append(
                        {
                            "kind": "paced",
                            "case": "hello",
                            "target": target,
                            "pinned": pinned,
                            "clients": 4,
                            "trial": trial,
                            "count": 2000,
                            "success": 2000,
                            "errors": 0,
                            "elapsed_s": 10.0,
                            "lagged": 0,
                            "stable": True,
                            "p99_us": 420,
                            "dispatch_p99_us": 80,
                            "roundtrip_p99_us": 365,
                        }
                    )
        rows.append({"kind": "passed"})
        self.assertIn("Fixed workers", diagnostics(rows)[-2])
        for bad in [
            {"trial": 2},
            {"pinned": True},
            {"clients": 1},
            {"success": 1999},
            {"lagged": 20},
        ]:
            with self.assertRaises(ValueError):
                diagnostics([rows[0], rows[1] | bad, *rows[2:]])

    @patch("perf_lab_host.docker")
    def test_lab_mount_is_opt_in_and_disposable_on_failure(self, docker):
        def launch_args():
            return next(c.args for c in docker.call_args_list if c.args[0] == "run")

        with database("example", Mock()):
            self.assertNotIn("--mount", launch_args())
        docker.assert_called_with("rm", "-f", "example-pg")
        docker.reset_mock()
        with tempfile.TemporaryDirectory() as root:
            base = Path(root).resolve()
            sentinel = base / "keep"
            sentinel.write_bytes(b"untouched")
            with (
                self.assertRaisesRegex(RuntimeError, "interrupted"),
                database("example", Mock(), base),
            ):
                (folder,) = base.glob("rustra-wal-*")
                self.assertTrue(folder.is_dir())
                args = launch_args()
                self.assertIn(f"type=bind,source={folder},target=/wal", args)
                self.assertIn("POSTGRES_INITDB_WALDIR=/wal/segments", args)
                for option in (
                    "fsync=on",
                    "synchronous_commit=on",
                    "full_page_writes=on",
                ):
                    self.assertIn(option, args)
                raise RuntimeError("interrupted")
            docker.assert_called_with("rm", "-f", "example-pg")
            self.assertEqual(list(base.iterdir()), [sentinel])
            self.assertEqual(sentinel.read_bytes(), b"untouched")
            docker.reset_mock()
            with self.assertRaises(ValueError), database("example", Mock(), sentinel):
                self.fail("A file cannot be used as a temporary WAL parent")
            docker.assert_not_called()

    def test_slow_log_discards_statement_content_and_unrecognized_events(self):
        prefix = "2026-12-29 15:06:35.757 UTC [760] LOG:  duration: "
        lines = [
            "100.000 ms  execute sqlx_s_1: WITH reserved AS (SELECT 'sensitive')",
            "108.110 ms  statement: COMMIT",
            "99.999 ms  statement: ROLLBACK",
            "103.000 ms  statement: UNKNOWN_VERB",
            "122.500 ms  statement: SELECTED 'sensitive'",
        ]
        rows = list(slow_statements("\n".join(prefix + s for s in lines)))
        self.assertEqual(
            rows,
            [
                {"utc": "2026-12-29 15:06:35.757", "duration": 100.0, "op": "WITH"},
                {"utc": "2026-12-29 15:06:35.757", "duration": 108.11, "op": "COMMIT"},
            ],
        )

    def test_slow_commits_match_half_open_utc_intervals(self):
        example = {
            "stable": False,
            "trial": 1,
            "case": "tx",
            "target": "framework",
            "clients": 1,
            "lagged": 14,
            "p99_us": 200000,
            "dispatch_p99_us": 170000,
            "roundtrip_p99_us": 190000,
            "observation": {
                "activity": {"IO/WalSync": 2},
                "start_utc_us": 1000000,
                "end_utc_us": 2000000,
                "wal_delta": {"sync_ms": 340.1},
                "io_stall_us": {"full": 0},
            },
        }
        log = [
            {"utc": f"1970-01-01 00:00:0{s}.000", "op": op, "duration": d}
            for s, op, d in [
                (0, "COMMIT", 200),
                (1, "COMMIT", 122),
                (1, "WITH", 301),
                (2, "COMMIT", 150),
            ]
        ]
        self.assertTrue(
            missed_windows([example], log)[-2].endswith(" 2 | 0 | 1 | 122 |")
        )
        self.assertTrue(missed_windows([example], [])[-2].endswith(" 0 | — |"))
        self.assertEqual(len(missed_windows([example | {"stable": True}], log)), 2)

    def test_detects_partial_commit(self):
        verify_state(Mock(return_value="0|3|3|999997|0"), "tx", 4)
        for row in ("0|3|2|999997|0", "0|3|3|999996|0", "0|3|3|999997|1"):
            with self.assertRaises(ValueError):
                verify_state(Mock(return_value=row), "tx", 4)

    def test_unstable_schedule_is_not_a_pass(self):
        self.assertTrue(stable(1000, 0, 10, 10, 0))
        self.assertFalse(stable(999, 0, 10, 10, 0))
        self.assertFalse(stable(1000, 0, 10, 10, 10))
        self.assertFalse(stable(1000, 0, 11, 10, 0))
        self.assertFalse(stable(1000, 1, 10, 10, 0))

    def test_soak_resource_limits_and_drain(self):
        base = {"tasks": 1, "queue": 0, "connections": 0, "rss": 80000}
        audit(base)
        for key in base:
            with self.assertRaises(RuntimeError):
                audit(base | {key: 2**40})
        for key in ("tasks", "queue", "connections"):
            self.assertFalse(idle(base | {key: 4}, base))
        self.assertEqual(growing([base] * 12), [])
        self.assertEqual(growing([base | {"rss": n} for n in range(12)]), ["rss"])


if __name__ == "__main__":
    unittest.main()
