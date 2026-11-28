#!/usr/bin/env python3
"""Capture parity goldens from the ORIGINAL game.

Groups the probes in parity/probes/ by (mode, seed) and runs each group as ONE game
launch: the group's probes are concatenated in name order, each wrapped in a function
behind a `PROBE_SECTION <name>` marker and its own try/catch, so one failing probe cannot
hide the others. The PROBE lines are split back into one golden per probe under
parity/goldens/.

The UI payload probes in parity/ui_payloads/ (the scripts' side) each run
alone, with their sibling .js file driving the steps from the game's UI.

    python3 parity/capture.py                 # every probe
    python3 parity/capture.py menu/math       # only the groups containing these probes
    python3 parity/capture.py ui_payloads/world

The launches go through bb-test (the bb-test submodule; `bb-test run --engine
original`): $BB_TEST names its binary, else `bb-test` on PATH. It groups the probes the
same way, takes turns with the game, and puts the player's install back after each
launch. Setting BB_PROBE_RUNNER instead uses an earlier probe runner (a script that
launches the original game; not part of this repository).
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent


# An earlier probe runner (BB_PROBE_RUNNER), or None: bb-test runs the launches.
RUNNER = Path(os.environ["BB_PROBE_RUNNER"]) if os.environ.get("BB_PROBE_RUNNER") else None


def find_bb_test() -> str:
    """bb-test's binary: $BB_TEST, else `bb-test` on PATH."""
    found = os.environ.get("BB_TEST") or shutil.which("bb-test")
    if not found:
        sys.exit("capture.py: bb-test not found: build it (cargo build --release in bb-test/) and set BB_TEST "
                 "to the binary, or put it on PATH")
    return found

sys.path.insert(0, str(ROOT))
from probes import LOG_START, load_probes, combined_source, log_windows, split_sections  # noqa: E402

ROW_START = '<div class="row '
TEXT_START = '<div class="text">'
STACK_START = '</div></div><div class="stacktrace-container">'
ROW_END = '</div></div></div>'


def log_rows(path: Path) -> list[tuple[str, str, str]]:
    """log.html's rows as (class, tag, text), the text as the page has it. The game writes
    messages raw (unescaped), so a row's text is cut out by the row's own markup. An
    uncaught script error's row (with its stack trace) is left out: log windows compare
    rows that log functions and the engine write (see probes.log_windows)."""
    text = path.read_text(errors="replace") if path.exists() else ""
    rows = []
    for chunk in text.split(ROW_START)[1:]:
        cls = chunk.split('"', 1)[0]
        m = re.search(r'<div class="tag">([^<]*)</div>', chunk)
        start = chunk.find(TEXT_START)
        if start < 0 or STACK_START in chunk:
            continue
        body = chunk[start + len(TEXT_START):]
        tail = re.search(re.escape(ROW_END) + r"(?:</div>\s*</body>\s*</html>)?\s*\Z", body)
        rows.append((cls, m.group(1) if m else "", body[:tail.start()] if tail else body))
    return rows


def with_log_windows(lines: list[str], out_dir: Path) -> list[str]:
    """Replace each `PROBE_LOG <key>` line with its window's lines, read from log.html
    (the runner prints only some rows). The k-th such line is the k-th window."""
    if not any(l.startswith(LOG_START) for l in lines):
        return lines
    windows = iter(log_windows(log_rows(out_dir / "log.html")))
    out = []
    for line in lines:
        if line.startswith(LOG_START):
            window = next(windows, None)
            if window is None:
                sys.exit(f"{line}: no such window in {out_dir}/log.html")
            out += window
        else:
            out.append(line)
    return out


def run_with_bb_test(probes: list, out_dir: Path) -> dict[str, list[str]]:
    """Run the probes in the original through bb-test; each probe's lines by name. The
    probes are copied under their names (with a UI part's .js beside), so bb-test names,
    groups and orders them as here."""
    tests = out_dir / "tests"
    for p in probes:
        dest = tests / f"{p.name}.nut"
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(p.body)
        if p.js is not None:
            shutil.copyfile(p.js, dest.with_suffix(".js"))
    runs = out_dir / "runs"
    cmd = [find_bb_test(), "run", str(tests), "--engine", "original", "--out", str(runs)]
    result = subprocess.run(cmd, capture_output=True, text=True)
    (out_dir / "runner.txt").write_text(result.stdout + result.stderr)
    # 1: some test failed (a probe without typed values fails bb-test's check, which
    # doesn't matter here); 2: bb-test couldn't run.
    if result.returncode not in (0, 1):
        sys.exit(f"bb-test failed (see {out_dir}/runner.txt)")
    if "!! " in result.stdout + result.stderr:
        print(f"   !! bb-test reported a problem with the player's files: see {out_dir}/runner.txt")
    lines = {}
    for launch in sorted(runs.glob("launch-*")):
        ended = (launch / "ended.txt").read_text().strip() if (launch / "ended.txt").exists() else "never launched"
        if ended != "done":
            sys.exit(f"{launch.name}: {ended} (see {out_dir}/runner.txt)")
        results = launch / "results"
        for f in sorted(results.rglob("*.txt")):
            lines[f.relative_to(results).with_suffix("").as_posix()] = f.read_text().splitlines()
    return lines


def game_log(out_dir: Path) -> Path:
    """The game's log of the (first) launch."""
    logs = sorted(out_dir.glob("runs/launch-*/logs/log.html"))
    return logs[0] if logs else out_dir / "log.html"


def run_group(mode: str, seed: str | None, source: str, out_dir: Path, js: Path | None = None) -> list[str]:
    """Run one launch in the original through BB_PROBE_RUNNER; returns the PROBE log lines in order."""
    with tempfile.NamedTemporaryFile("w", suffix=".nut", delete=False) as f:
        f.write(source)
        probe_file = f.name
    cmd = [sys.executable, str(RUNNER), probe_file, "--mode", mode, "--out", str(out_dir)]
    if seed is not None:
        cmd += ["--seed", seed]
    if js is not None:
        cmd += ["--js", str(js)]
    try:
        result = subprocess.run(cmd, capture_output=True, text=True)
    finally:
        os.unlink(probe_file)
    (out_dir / "runner.txt").write_text(result.stdout + result.stderr)
    if result.returncode != 0:
        sys.exit(f"runner failed for group {mode}/{seed} (see {out_dir}/runner.txt)")
    # Rows print as "[time] level tag text"; keep the probe rows' text.
    lines = []
    for row in result.stdout.splitlines():
        m = re.match(r"^\[[^\]]*\] \S+\s+\S+\s+(PROBE.*)$", row)
        if m:
            lines.append(m.group(1))
    return with_log_windows(lines, out_dir)


def game_version(out_dir: Path) -> str:
    log = game_log(out_dir)
    m = re.search(r"<title>([^<]*)</title>", log.read_text(errors="replace")) if log.exists() else None
    return m.group(1) if m else "unknown version"


def write_golden(name: str, lines: list[str], out_dir: Path):
    header = f"# captured {time.strftime('%Y-%m-%d')} from {game_version(out_dir)} (vanilla + Modern Hooks)\n"
    golden = ROOT / "goldens" / f"{name}.txt"
    golden.parent.mkdir(parents=True, exist_ok=True)
    golden.write_text(header + "".join(l + "\n" for l in lines))
    print(f"   {name}: {len(lines)} lines")


def main():
    if RUNNER is not None and not RUNNER.exists():
        sys.exit(f"probe runner not found at {RUNNER} (BB_PROBE_RUNNER)")
    wanted = set(sys.argv[1:])
    groups = {}
    for probe in load_probes(ROOT / "probes"):
        probe.js = None
        groups.setdefault((probe.mode, probe.seed), []).append(probe)
    # UI payload probes: one launch each, as written, driven by their .js.
    ui = []
    for p in load_probes(ROOT / "ui_payloads", "ui_payloads/"):
        p.js = (ROOT / p.name).with_suffix(".js")
        ui.append(p)
    chosen = [probes for _, probes in sorted(groups.items(), key=lambda g: (g[0][0], g[0][1] or ""))
              if not wanted or wanted & {p.name for p in probes}]
    chosen += [[p] for p in ui if not wanted or p.name in wanted]
    if RUNNER is None:
        out_dir = Path(tempfile.mkdtemp(prefix="parity-"))
        print(f"== {sum(map(len, chosen))} probes in {len(chosen)} launch(es) -> {out_dir}", flush=True)
        got = run_with_bb_test([p for probes in chosen for p in probes], out_dir)
        for probes in chosen:
            for p in probes:
                if p.name not in got:
                    print(f"   {p.name}: no output (section missing)")
                    continue
                write_golden(p.name, got[p.name], out_dir)
        return
    for probes in chosen:
        mode, seed = probes[0].mode, probes[0].seed
        js = probes[0].js
        out_dir = Path(tempfile.mkdtemp(prefix=f"parity-{mode}-"))
        print(f"== {mode} (seed={seed}): {len(probes)} probes -> {out_dir}", flush=True)
        source = probes[0].body if js is not None else combined_source(probes)
        sections = split_sections(run_group(mode, seed, source, out_dir, js))
        for p in probes:
            got = sections.get(p.name)
            if got is None:
                print(f"   {p.name}: no output (section missing)")
                continue
            write_golden(p.name, got, out_dir)


if __name__ == "__main__":
    main()
