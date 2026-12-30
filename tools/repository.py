"""Check the GitHub file set without changing the index or exposing file contents."""
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SPDX = "MIT OR Apache-2.0"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def inventory():
    data = git("ls-files", "-z", "--cached", "--others", "--exclude-standard")
    return {entry.decode("utf-8") for entry in data.split(b"\0") if entry}


def check_advisory_regressions(lock, path=""):
    """Keep Rustra graphs free of chrono. Audit the external comparison separately."""
    external = path == "fixtures/reference/summer/Cargo.lock"
    names = {p["name"] for p in lock["package"]}
    if external and (not {"summer", "users-summer"} <= names or
                     any(n == "rustra" or n.startswith("rustra-") for n in names)):
        yield "Summer comparison must be a standalone external graph without Rustra"
    if not external and "summer" in names:
        yield "Summer is only permitted in the standalone comparison"
    floors = {"rsa": (0, 10, 0), "libsqlite3-sys": (0, 39, 0)}
    for package in lock["package"]:
        name, version = package["name"], package["version"]
        if name == "chrono":
            if (external and version == "0.4.46" and
                    package.get("checksum") == "5431821880927e54cba8ee9780c01a498b96e7ae3e8fc9916bdd85c073c1e8cb"):
                print(f"{path}: RUSTSEC-2026-0543, unmaintained chrono {version} in the "
                      "external Summer baseline only. Review on every Summer update.", file=sys.stderr)
            else:
                yield f"{name} {version} reintroduces RUSTSEC-2026-0543"
        if name in floors:
            release, _, pre = version.partition("+")[0].partition("-")
            numbers = tuple(map(int, release.split(".")))
            if numbers < floors[name] or (numbers == floors[name] and pre):
                yield f"{name} {version} predates the reviewed security fix"


def check(files):
    problems = []
    required = {
        "Cargo.toml", "Cargo.lock", "README.md", "CONTRIBUTING.md", "SECURITY.md",
        ".env.example", ".cargo/config.toml", ".github/workflows/verify.yml",
        "LICENSE-MIT", "LICENSE-APACHE", "deny.toml",
    }
    for missing in sorted(required - files):
        problems.append(f"Missing required file {missing}")
    ignored = git("ls-files", "--cached", "--ignored", "--exclude-standard", "-z")
    if ignored:
        problems.append("The Git index includes files excluded by repository ignore rules")
    folded = set()
    links = manifests = 0
    for name in sorted(files):
        path = ROOT / name
        lower = name.casefold()
        if lower in folded:
            problems.append(f"Case-insensitive path collision at {name!r}")
        folded.add(lower)
        if path.is_symlink() or not path.is_file() or ROOT not in path.resolve().parents:
            problems.append(f"Missing file or unexpected link at {name!r}")
            continue
        if path.name.startswith(".env") and path.name != ".env.example":
            problems.append(f"Unexpected environment file at {name!r}")
        if path.name == "Cargo.lock":
            lock = tomllib.loads(path.read_text(encoding="utf-8"))
            problems.extend(f"{name}: {error}" for error in check_advisory_regressions(lock, name))
        if path.name == "Cargo.toml":
            manifests += 1
            doc = tomllib.loads(path.read_text(encoding="utf-8"))
            if name == "Cargo.toml":
                package = doc["workspace"]["package"]
            else:
                package = doc["package"]
            if package.get("license") not in (SPDX, {"workspace": True}):
                problems.append(f"Incorrect license metadata in {name}")
            if package.get("publish") not in (False, {"workspace": True}):
                problems.append(f"Cargo publication enabled in {name}")
            if package.get("rust-version") not in ("1.94.1", {"workspace": True}):
                problems.append(f"Unexpected Rust version in {name}")
        if path.suffix == ".md":
            for ref in re.findall(r"\]\(([^)]+)\)", path.read_text(encoding="utf-8")):
                if ref.startswith(("#", "mailto:")) or "://" in ref:
                    continue
                target = (path.parent / ref.split("#")[0]).resolve()
                if not target.is_relative_to(ROOT):
                    problems.append(f"Link outside repository in {name}")
                    continue
                relative = target.relative_to(ROOT).as_posix()
                if relative not in files and not any(p.startswith(relative + "/") for p in files):
                    problems.append(f"Link to unpublished file in {name}: {relative!r}")
                links += 1
        if name.startswith(".github/workflows/") and path.suffix in (".yml", ".yaml"):
            for action in re.findall(r"^\s*(?:-\s*)?uses:\s*(\S+)", path.read_text(), re.MULTILINE):
                if not action.startswith("./") and not re.fullmatch(r"[\w./-]+@[0-9a-f]{40}", action):
                    problems.append(f"Unpinned action in {name}")
    for path in (ROOT / "fixtures").glob("*/Cargo.toml"):
        if path.relative_to(ROOT).as_posix() in files:
            lock = path.with_name("Cargo.lock").relative_to(ROOT).as_posix()
            if lock not in files:
                problems.append(f"Missing {lock}")
    print(f"Checked {len(files)} files, {manifests} Cargo manifests and {links} local links")
    return problems


if __name__ == "__main__":
    errors = check(inventory())
    for message in errors:
        print(message, file=sys.stderr)
    sys.exit(1 if errors else 0)
