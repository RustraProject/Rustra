"""P17 loopback contracts. All databases and mailboxes are disposable."""

import json
import os
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

from background import read, ready, service, smtp_ready
from postgres import ROOT, run, temporary_postgres
from reference_support import (
    EXE,
    MANIFEST,
    SUMMER,
    directory,
    eventually,
    process,
    request,
    sql,
)

BIN = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "debug"


def binary(name):
    return BIN / (name + EXE)


def command(key, sku="book", qty=1):
    return {"request_id": key, "sku": sku, "quantity": qty}


def projected(url, key, state, rev):
    def matches():
        row, _ = request(url + "/orders/" + key, 200)
        return row["state"] == state and row["revision"] == rev

    eventually(matches)
    item, headers = request(url + "/orders/" + key, 200)
    assert headers["x-cache"] == "hit"
    return item


def local(url, db):
    path = url + "/orders"
    original = command("local", qty=2)
    trace = "4bf92f3577b34da6a3ce929d0e0e4736"
    placed, headers = request(
        path, 201, original, headers={"traceparent": "00-" + trace + "-00f067aa0ba902b7-01"}
    )
    assert placed["trace_id"] == headers["x-trace-id"] == trace
    assert projected(url, "local", "confirmed", 1) == placed
    assert request(path, 200, original)[0] == placed
    assert request(path, 409, command("local"))[0] == b"idempotency_conflict"
    assert request(path, 409, command("empty", qty=4))[0] == b"out_of_stock"
    request(path, 422, command("bad", qty=-1))
    assert db("SELECT available FROM stock WHERE sku='book'") == "3"
    assert db("SELECT count(*) FROM purchases") == "1"
    assert db("SELECT count(*) FROM rustra_outbox WHERE queue='orders'") == "1"
    # Fail the outbox insert after the stock change. Both writes must roll back.
    eventually(lambda: db("SELECT sum(pending) FROM rustra_queues") == "0")
    db(
        "ALTER TABLE rustra_outbox ADD CONSTRAINT exercise_failure CHECK (queue <> 'orders') NOT VALID"
    )
    request(path, 503, command("rollback"))
    assert db("SELECT available FROM stock WHERE sku='book'") == "3"
    assert db("SELECT count(*) FROM purchases WHERE request_id='rollback'") == "0"
    db("ALTER TABLE rustra_outbox DROP CONSTRAINT exercise_failure")
    with ThreadPoolExecutor(max_workers=8) as pool:

        def duplicate(_):
            row, _ = request(path, 200, original)
            return row

        assert list(pool.map(duplicate, range(8))) == [placed] * 8

        # A single unit and two racing customers. Exactly one winner.
        def last_unit(key):
            from urllib.error import HTTPError
            from urllib.request import Request

            from reference_support import HTTP

            req = Request(
                path, json.dumps(command(key, "pen")).encode(), {"Content-Type": "application/json"}
            )
            try:
                with HTTP.open(req, timeout=8) as response:
                    return response.status
            except HTTPError as e:
                return e.code

        assert sorted(pool.map(last_unit, ["left", "right"])) == [201, 409]
    assert db("SELECT available FROM stock WHERE sku='pen'") == "0"
    assert db("SELECT count(*) FROM purchases WHERE sku='pen'") == "1"
    print("Local transaction, concurrency, stock exhaustion, rollback and trace passed", flush=True)


def orders():
    app = binary("order-service")
    with (
        temporary_postgres() as (main_db, base, env),
        temporary_postgres() as (stock_db, remote, _),
        service("axllent/mailpit:v1.27.8", [1025, 8025], env, command=["--smtp-disable-rdns"]) as (
            smtp,
            api,
        ),
    ):
        ready(api, "/api/v1/messages")
        smtp_ready(smtp)
        run(
            BIN / "examples" / ("rollback" + EXE),
            env=dict(env, DATABASE_URL=base + "/rustra"),
            timeout=20,
        )

        def db(stmt):
            return sql(main_db, "rustra", stmt)

        def stock(stmt):
            return sql(stock_db, "rustra", stmt)

        def messages():
            return json.loads(read(api, "/api/v1/messages"))["messages"]

        @contextmanager
        def system(*flags):
            peer_env = dict(env, DATABASE_URL=remote + "/rustra")
            with process(app, ["inventory", *flags], peer_env) as (peer, child):
                settings = dict(
                    env,
                    DATABASE_URL=base + "/rustra",
                    INVENTORY_URL=peer,
                    RUSTRA_MAIL_PORT=str(smtp),
                )
                with process(app, ["serve"], settings) as (url, _):
                    yield url, child, peer

        with system("--interrupt-reserve") as (url, peer, _):
            local(url, db)
            accepted = request(url + "/sagas", 202, command("recovered", qty=2))[0]
            assert accepted["state"] == "pending"
            assert peer.wait(timeout=15) == 74
            assert stock("SELECT state FROM reservations WHERE request_id='recovered'") == "held"
            assert stock("SELECT available FROM remote_stock WHERE sku='book'") == "3"
            assert db("SELECT state FROM purchases WHERE request_id='recovered'") == "pending"

        with system("--interrupt-release") as (url, peer, _):
            projected(url, "recovered", "confirmed", 3)
            assert (
                request(url + "/sagas", 200, command("recovered", qty=2))[0]["state"] == "confirmed"
            )
            request(url + "/orders", 409, command("recovered", qty=2))
            assert stock("SELECT available FROM remote_stock WHERE sku='book'") == "3"
            assert (
                stock("SELECT state FROM reservations WHERE request_id='recovered'") == "committed"
            )
            request(url + "/sagas", 202, command("sold", qty=10))
            projected(url, "sold", "sold_out", 2)
            request(url + "/sagas", 202, command("denied", "withdrawn"))
            assert peer.wait(timeout=15) == 74
            assert db("SELECT state FROM purchases WHERE request_id='denied'") == "compensating"
            assert stock("SELECT available FROM remote_stock WHERE sku='withdrawn'") == "2"
            assert stock("SELECT state FROM reservations WHERE request_id='denied'") == "released"

        with system() as (url, _, peer):
            projected(url, "denied", "cancelled", 4)
            assert stock("SELECT available FROM remote_stock WHERE sku='withdrawn'") == "2"
            request(peer + "/stock/release", 204, command("denied", "withdrawn"))
            request(peer + "/stock/reserve", 409, command("recovered", qty=3))
            assert stock("SELECT available FROM remote_stock WHERE sku='withdrawn'") == "2"
            assert db("SELECT count(*) FROM order_view") == "5"
            eventually(lambda: db("SELECT sum(pending) FROM rustra_queues") == "0")
            eventually(lambda: len(messages()) == 5)
            assert sorted(m["Subject"] for m in messages()) == sorted(
                ["Order confirmed"] * 3 + ["Reservation released", "Out of stock"]
            )
            assert db("SELECT count(*) FROM rustra_outbox WHERE queue='orders'") == "11"
            assert db("SELECT count(*) FROM rustra_dead_letters") == "0"
            # Replay confirmed events including older versions. No stale projection or second notice.
            db(
                "BEGIN; UPDATE rustra_queues SET pending=11 WHERE queue='orders'; "
                "UPDATE rustra_outbox SET state='pending',attempts=0,due=now() WHERE queue='orders'; COMMIT;"
            )
            eventually(lambda: db("SELECT sum(pending) FROM rustra_queues") == "0")
            projected(url, "denied", "cancelled", 4)
            assert db("SELECT count(*) FROM rustra_outbox WHERE queue='order_mail'") == "5"
            assert len(messages()) == 5
            html = request(url + "/dashboard", 200)[0]
            assert b"confirmed</th><td>3" in html and b"cancelled</th><td>1" in html
            assert b"/orders/{id}" in request(url + "/metrics", 200)[0]
            print(
                "Saga interruptions after reserve and release, recovery, 11 event replays, "
                "5 mail captures, projection, cache, metrics and dashboard passed",
                flush=True,
            )


def examples():
    for name in ["hello", "adoption"]:
        with process(binary(name), ["127.0.0.1:0"], os.environ) as (url, _):
            if name == "hello":
                assert request(url + "/hello", 200)[0] == b"Hello, Rustra!"
                assert request(url + "/health/live", 200)[0] == b"ok"
            else:
                assert request(url + "/legacy", 200)[0] == b"legacy"
                assert request(url + "/v2/hello", 200)[0] == b"Hello, Rustra!"
                request(url + "/hello", 404)
            print(name, "passed", flush=True)
    spec = None
    with tempfile.TemporaryDirectory() as work:
        for name in ["users-rustra", "users-axum", "users-summer"]:
            _, document = directory(binary(name))
            if spec is None:
                spec = document
            assert document == spec
            (Path(work) / f"{name}.json").write_text(json.dumps(document), encoding="utf-8")
        run(
            binary("rustra"),
            "api",
            "check",
            "--baseline",
            Path(work) / "users-rustra.json",
            "--current",
            Path(work) / "users-summer.json",
            timeout=30,
        )
    orders()


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run without -O to enable assertions")
    build_env = dict(os.environ, CARGO_TARGET_DIR=str(BIN.parent))
    run(
        "cargo", "build", "--locked", "-p", "hello", "-p", "rustra-cli", timeout=2400, env=build_env
    )
    for project in (MANIFEST, SUMMER):
        run(
            "cargo",
            "build",
            "--locked",
            "--workspace",
            "--manifest-path",
            project,
            timeout=2400,
            env=build_env,
        )
    run(
        "cargo",
        "build",
        "--locked",
        "--example",
        "rollback",
        "--manifest-path",
        MANIFEST,
        "-p",
        "order-service",
        env=build_env,
        timeout=2400,
    )
    examples()
