"""Exercise isolated brokers with a real publisher crash and PostgreSQL inbox."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import queue
import secrets
import socket
import subprocess
import threading
import time

from postgres import ROOT, temporary_postgres

TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
BIN = TARGET / "debug" / ("messaging.exe" if os.name == "nt" else "messaging")
IMAGES = {"nats": ("nats:2.11.8-alpine", 4222), "rabbitmq": ("rabbitmq:4.1.4-alpine", 5672),
          "kafka": ("apache/kafka:3.9.1", 9092)}


def docker(*args, env=None, timeout=60):
    return subprocess.check_output(["docker", *args], env=env, text=True, timeout=timeout).strip()


def ready(name, ident, port):
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline:
        if docker("inspect", "-f", "{{.State.Status}}", ident) == "exited":
            raise RuntimeError(name + " exited during startup")
        try:
            if name == "nats":
                with socket.create_connection(("127.0.0.1", port), timeout=2) as conn:
                    if conn.recv(512).startswith(b"INFO "):
                        return
            if name == "rabbitmq":
                with socket.create_connection(("127.0.0.1", port), timeout=2) as conn:
                    conn.sendall(b"AMQP\x00\x00\x09\x01")
                    if conn.recv(1) == b"\x01":
                        return
            if name == "kafka":
                with socket.create_connection(("127.0.0.1", port), timeout=2):
                    pass
                result = subprocess.run(["docker", "exec", ident, "/opt/kafka/bin/kafka-topics.sh",
                                         "--bootstrap-server", "localhost:29092", "--create", "--if-not-exists",
                                         "--topic", "orders.created", "--partitions", "1",
                                         "--replication-factor", "1", "--config", "retention.bytes=268435456"],
                                        capture_output=True, timeout=70)
                if result.returncode == 0:
                    return
        except (OSError, subprocess.TimeoutExpired):
            pass
        time.sleep(0.5)
    raise TimeoutError(name + " failed readiness")


@contextmanager
def broker(name, password):
    image, internal = IMAGES[name]
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    settings, command = {}, []
    host = f"127.0.0.1:{port}"
    endpoint = "nats://" + host
    if name == "nats":
        command = ["-js", "-sd", "/data"]
    elif name == "rabbitmq":
        endpoint = str(port)
        settings.update(RABBITMQ_DEFAULT_USER="orders", RABBITMQ_DEFAULT_PASS=password)
    elif name == "kafka":
        endpoint = host
        settings.update(KAFKA_NODE_ID="1", KAFKA_PROCESS_ROLES="broker,controller",
                        KAFKA_CONTROLLER_QUORUM_VOTERS="1@localhost:9093",
                        KAFKA_LISTENERS="CLIENT://:9092,CONTROLLER://:9093,INTERNAL://:29092",
                        KAFKA_ADVERTISED_LISTENERS=f"CLIENT://{host},INTERNAL://localhost:29092",
                        KAFKA_LISTENER_SECURITY_PROTOCOL_MAP="CLIENT:PLAINTEXT,CONTROLLER:PLAINTEXT,INTERNAL:PLAINTEXT",
                        KAFKA_INTER_BROKER_LISTENER_NAME="INTERNAL", KAFKA_CONTROLLER_LISTENER_NAMES="CONTROLLER",
                        KAFKA_OFFSETS_TOPIC_REPLICATION_FACTOR="1", KAFKA_AUTO_CREATE_TOPICS_ENABLE="false",
                        KAFKA_LOG_DIRS="/tmp/rustra-kraft", KAFKA_HEAP_OPTS="-Xms256m -Xmx512m")
    network = docker("network", "create", "rustra-msg-" + secrets.token_hex(8))
    try:
        args = ["run", "-d", "--network", network, "-p", f"{host}:{internal}"]
        for key in settings:
            args += ["-e", key]
        ident = docker(*args, image, *command, env=dict(os.environ, **settings), timeout=1200)
        try:
            ready(name, ident, port)
            yield ident, port, endpoint
        finally:
            docker("rm", "-f", "-v", ident)
    finally:
        docker("network", "rm", network)


def interrupt_publisher(env):
    child = subprocess.Popen([BIN, "crash"], env=env, stdout=subprocess.PIPE)
    line = queue.Queue()
    threading.Thread(target=lambda: line.put(child.stdout.readline()), daemon=True).start()
    try:
        if line.get(timeout=40).strip() != b"CONFIRMED" or child.poll() is not None:
            raise RuntimeError("No confirmation from worker")
        child.kill()
        if child.wait(timeout=10) == 0:
            raise RuntimeError("Publisher did not stop at crash barrier")
        print("Worker killed at broker confirmation barrier", flush=True)
    finally:
        if child.poll() is None:
            child.kill()
        child.wait(timeout=10)
        child.stdout.close()


def audit(pg, name):
    """Check durable state after all worker processes have exited."""
    def query(statement):
        return docker("exec", pg, "psql", "-XAt", "-v", "ON_ERROR_STOP=1",
                      "-U", "postgres", "-d", "rustra", "-c", statement)

    totals = query("""
        SELECT (SELECT sum(pending) FROM rustra_queues),
               (SELECT count(*) FROM rustra_outbox WHERE queue='orders' AND state='sent'),
               (SELECT sum(attempts) FROM rustra_outbox WHERE queue='orders'),
               (SELECT count(*) FROM rustra_inbox WHERE subscriber='ledger' AND state='applied'),
               (SELECT count(*) FROM rustra_inbox WHERE subscriber='ledger' AND state='dead'),
               (SELECT count(*) FROM rustra_inbox WHERE state='pending'),
               (SELECT count(*) FROM rustra_dead_letters WHERE reason='id_conflict'),
               (SELECT count(*) FROM effects)
    """)
    assert totals == "0|3|5|5|2|0|1|5", totals
    if name == "kafka":
        offset = query("SELECT next_offset FROM rustra_offsets WHERE queue='orders' "
                       "AND subscriber='ledger' AND partition_id=0")
        assert offset == "9", offset
        print("Kafka partition 0 next offset is 9", flush=True)
    print("Durable counts verified after shutdown, no pending inbox or outbox rows", flush=True)


def exercise(name):
    print("Checking", name, flush=True)
    password = secrets.token_hex(24)
    with temporary_postgres() as (pg, base, env), broker(name, password) as (ident, port, url):
        env["RUSTRA_TEST_PASSWORD"] = password
        env.update(RUSTRA_TEST_DATABASE_URL=base + "/rustra",
                   RUSTRA_TEST_TRANSPORT=name, RUSTRA_TEST_BROKER=url)

        def run(mode):
            subprocess.run([BIN, mode], env=env, check=True, timeout=120)

        run("setup")
        interrupt_publisher(env)
        run("recover")
        docker("stop", "-t", "20", ident)
        run("offline")
        docker("start", ident)
        ready(name, ident, port)
        run("resume")
        audit(pg, name)
    print(name, "passed", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--broker", choices=list(IMAGES))
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "-p", "messaging"], cwd=ROOT, timeout=1500, check=True)
    for name in [args.broker] if args.broker else IMAGES:
        exercise(name)


if __name__ == "__main__":
    main()
