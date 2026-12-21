#!/usr/bin/env python3
"""PX-073-G02: the gate's native runs (one JSON per run, as `gate.sh native` writes them) as
Markdown tables: each run, each criterion across runs, latency by condition, and traffic.

Each check is reported as pass, fail, not exercised (the run could not set it up) or not
re-checkable. Runs written before the PR #151 review corrections (their checks carry no
`exercised` field) are re-evaluated by the corrected rules where their record allows it:

- E4f is split into the replacement itself (`E4f`) and the old intent's cleanup (`E4f-intent`),
  which is exercised only if an intent was prepared before the restart ("Prepared #" in the
  recorded `intent before`).
- E2a measured its latency at a sample that need not show the new state, and those runs kept no
  per-sample series, so their E2a is not re-checkable.
- E4e read only the host CPU series; the selected process's history across the short cut
  (`E4e-history`, judged by the same rule since the PR #151 review) was not read, so it is not
  exercised in those runs.
- E4e judged only the samples strictly inside the cut, so a lost first or last detached sample
  left no step to see, and in a numeric-fallback run whole-second times at a 1 s interval with a
  1 s tolerance, which cannot tell a lost or invented row from rounding. Those runs recorded
  neither the samples bracketing the cut nor the fallback rows' ids that now decide it (the
  harness records both since the PR #151 review), so a passing E4e of theirs is not re-checkable.
- E4c (`E4c-short`, `E4c-long`) took a window as current when any series of each panel had a
  sample newer than the reconnect, and a panel with no series at all as current. The harness now
  requires every panel that showed series before the cut, and every one of those series, to show
  a newer sample. Those runs recorded neither which series a panel showed before the cut nor
  which were current, so a passing E4c of theirs is not re-checkable (a failing one stands: the
  stricter rule can only end later).
- The collection judgements the PR #151 review made strict (none passes on an empty input, none
  takes any for every) are re-checked from the recorded detail where it shows the input: E1d
  (a feedback time was measured), E2b (with the metrics profile, all 60 fallback rows matched a
  published sample), E2c (every gap row's duration in seconds; a native paused gap with the
  metrics profile), E2e (the CPU panel's series retained), E3c (a series beginning at 0 B/s whose
  harness read was not recorded is not re-checkable), E3d (the E3b record's panel summaries and
  section lines were read) and E3e (the dashboard's own traffic was measured).
- In a numeric-fallback run the harness kept polled rows by their whole-second time, so of two
  rows sharing a second (sampling jitter across the truncation) one was overwritten. E2c's "no zero
  and no value inside the pause" and E3a's mean rates read those kept rows, and the records do not
  say whether a row was lost, so a passing E2c or E3a of a numeric-fallback run is not re-checkable
  (the harness keeps fallback rows by their item ids since the PR #151 review).

  python3 -I apps/srtop/rdash/summarize.py EVIDENCE_DIR/native > summary.md
"""
import glob
import json
import os
import re
import statistics
import sys

def recheck(check, checks, profile):
    """A passing old record under the strict collection rules: True (passes), False (fails) or
    None (the record does not show the input)."""
    i, d = check["id"], check["detail"]
    if i.startswith("E4c-"):
        return None
    if i in ("E2c", "E3a") and profile == "fallback":
        return None
    if i == "E1d":
        m = re.search(r"max ([0-9.]+) ms", d)
        return None if m is None or float(m.group(1)) <= 0 else True
    if i == "E2b":
        if profile != "metrics":
            return True
        m = re.match(r"(\d+) fallback rows matched the published samples exactly", d)
        return None if m is None or int(m.group(1)) != 60 else True
    if i == "E2c":
        native = re.search(r"(\d+) paused gap item", d)
        rows = re.search(r"fallback rows \[(.*?)\];", d)
        if native is None or rows is None:
            return None
        texts = re.findall(r'"([^"]*)"', rows.group(1))
        durations = [t for t in texts if re.fullmatch(r".* \d+(\.\d+)?s", t)]
        return bool(texts) and len(durations) == len(texts) and (profile != "metrics" or int(native.group(1)) > 0)
    if i == "E2e":
        return re.search(r"#160 [^,]* [1-9]\d*", d) is not None or None
    if i == "E3c":
        return None if "first item 0 B/s" in d else True
    if i == "E3d":
        e3b = next((c["detail"] for c in checks if c["id"] == "E3b"), "")
        summaries = re.search(r'panel summaries: \["([^"]+)", "([^"]+)"\]', e3b)
        lines = re.search(r"section lines: \[(.+)\]$", e3b)
        return True if summaries and lines else None
    if i == "E3e":
        m = re.search(r"the dashboard's own transactions (\d+) B/s", d)
        return None if m is None or int(m.group(1)) <= 0 else True
    return True


def reevaluate(checks, profile):
    """The run's checks as {id, status, detail}, the corrected rules applied to old records."""
    out = []
    for c in checks:
        if "exercised" in c:
            status = "pass" if c["pass"] else ("fail" if c["exercised"] else "not exercised")
            out.append({"id": c["id"], "status": status, "detail": c["detail"]})
        elif c["id"] == "E4f":
            out.append({"id": "E4f", "status": "pass" if c["pass"] else "fail", "detail": c["detail"]})
            before = re.search(r'intent before "(.*?)", after', c["detail"])
            prepared = before is not None and "Prepared #" in before.group(1)
            out.append({"id": "E4f-intent", "status": ("pass" if c["pass"] else "fail") if prepared else "not exercised",
                        "detail": c["detail"]})
        elif c["id"] == "E2a":
            out.append({"id": "E2a", "status": "not re-checkable", "detail": c["detail"]})
        elif c["id"] == "E4e":
            out.append({"id": "E4e", "status": "not re-checkable" if c["pass"] else "fail", "detail": c["detail"]})
            out.append({"id": "E4e-history", "status": "not exercised",
                        "detail": "the run read only the host CPU series, not the selected process's history"})
        else:
            status = "fail"
            if c["pass"]:
                status = {True: "pass", False: "fail", None: "not re-checkable"}[recheck(c, checks, profile)]
            out.append({"id": c["id"], "status": status, "detail": c["detail"]})
    return out


if len(sys.argv) != 2 or not os.path.isdir(sys.argv[1]):
    sys.exit("usage: summarize.py EVIDENCE_DIR/native")
runs = []
skipped = []
for path in sorted(glob.glob(glob.escape(sys.argv[1]) + "/*.json")):
    with open(path, encoding="utf-8") as source:
        data = json.load(source)
    if "checks" not in data:
        skipped.append(path)
        continue
    data["checks"] = [dict(c, pass_=c["status"] == "pass") for c in reevaluate(data["checks"], data.get("profile"))]
    for c in data["checks"]:
        c["pass"] = c.pop("pass_")
    runs.append(data)
# Nothing is left out silently (PR #151 review): a JSON file that is no run's record is named, and
# a directory with no runs is an error, not an empty summary.
if skipped:
    print(f"summarize: {len(skipped)} file(s) hold no checks and are not runs: {', '.join(skipped)}", file=sys.stderr)
if not runs:
    sys.exit(f"summarize: no run records under {sys.argv[1]}")

def num(pattern, text, cast=float):
    m = re.search(pattern, text)
    return cast(m.group(1)) if m else None

def dist(values):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    return f"{min(values):.0f} / {statistics.median(values):.0f} / {max(values):.0f}"

def dist2(values):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    return f"{min(values):.2f} / {statistics.median(values):.2f} / {max(values):.2f}"

out = []
out.append("| Run | Added RTT ms | Baseline RTT ms | Profile | Interval | Window | Cap | Criteria passed | Failed | Not exercised or not re-checkable |")
out.append("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
for r in runs:
    m = r["measurements"]
    base = num(r"^([0-9.]+)", m.get("baseline_rtt_ms", ""))
    failed = [c["id"] for c in r["checks"] if c["status"] == "fail"]
    other = [c["id"] for c in r["checks"] if c["status"] not in ("pass", "fail")]
    passed = sum(1 for c in r["checks"] if c["pass"])
    cap = r["rate_bytes_per_sec"]
    out.append(f"| {r['label']} | {r['rtt_added_ms']} | {base:.1f} | {r['profile']} | {r['interval_ms']} ms | {r['window']} | {'-' if cap is None else str(cap // 1024) + ' KiB/s'} | {passed} of {len(r['checks'])} | {', '.join(failed) or 'none'} | {', '.join(other) or '-'} |")

# Per-criterion outcomes across runs.
by = {}
for r in runs:
    for c in r["checks"]:
        key = c["id"].split(" ")[0]
        by.setdefault(key, []).append((r, c))
out.append("")
out.append("| Criterion | Runs | Passed | Failed | Not exercised | Not re-checkable | Failed or not exercised in |")
out.append("| --- | --- | --- | --- | --- | --- | --- |")
for key in sorted(by):
    rows = by[key]
    count = lambda status: sum(1 for _, c in rows if c["status"] == status)
    named = sorted({r["label"] for r, c in rows if c["status"] in ("fail", "not exercised")})
    out.append(f"| {key} | {len(rows)} | {count('pass')} | {count('fail')} | {count('not exercised')} | {count('not re-checkable')} | {', '.join(named) or '-'} |")

# Latency by condition (metrics profile, wide, 1 s, no cap).
out.append("")
out.append("| Condition | Runs | Effective RTT ms | E1a first row s | E1e inspector ms (limit) | E1d local max ms | local median ms | remote filter result ms (median) | E4a stale ms | E4c resume s (limit) | E4c resync s | E4f replace s |")
out.append("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
groups = {}
for r in runs:
    key = (r["profile"], r["interval_ms"], r["window"], r["rate_bytes_per_sec"], r["rtt_added_ms"])
    groups.setdefault(key, []).append(r)
for key in sorted(groups, key=lambda k: (k[0], k[1], k[2], str(k[3]), k[4])):
    rs = groups[key]
    def detail(cid, r):
        for c in r["checks"]:
            if c["id"] == cid or c["id"].startswith(cid + " "):
                return c["detail"]
        return ""
    eff = [num(r"^([0-9.]+)", r["measurements"].get("effective_rtt_ms", "")) for r in rs]
    e1a = [num(r"first row of the CPU sort ([0-9.]+) s", detail("E1a", r)) for r in rs]
    e1e = [num(r"inspector result ([0-9]+) ms", detail("E1e", r)) for r in rs]
    e1el = [num(r"= ([0-9]+) ms\)", detail("E1e", r)) for r in rs]
    e1d = [num(r"feedback max ([0-9.]+) ms", detail("E1d", r)) for r in rs]
    e1m = [num(r"median ([0-9.]+) ms", detail("E1d", r)) for r in rs]
    remote = []
    for r in rs:
        text = r["measurements"].get("E1_remote_filter_result_ms", "")
        values = [float(v) for v in re.findall(r"[0-9.]+", text)]
        if values:
            remote.append(statistics.median(values))
    e4a = [num(r"\" ([0-9]+) ms after the relay", detail("E4a E4 short cut", r)) for r in rs]
    e4c = [num(r"complete ([0-9.]+) s after the reconnect", detail("E4c-short", r)) for r in rs]
    e4cl = [num(r"= ([0-9.]+) s\)", detail("E4c-short", r)) for r in rs]
    e4f = [num(r"rebuilt in ([0-9.]+) s", detail("E4f", r)) for r in rs]
    e4l = [num(r"complete ([0-9.]+) s after the reconnect", detail("E4c-long", r)) for r in rs]
    profile, interval, window, cap, rtt = key
    name = f"{profile} {interval} ms {window}{'' if cap is None else ' cap ' + str(cap // 1024) + ' KiB/s'}, +{rtt} ms"
    out.append(f"| {name} | {len(rs)} | {dist(eff)} | {dist2(e1a)} | {dist(e1e)} ({dist(e1el)}) | {dist2(e1d)} | {dist2(e1m)} | {dist(remote)} | {dist(e4a)} | {dist2(e4c)} ({dist2(e4cl)}) | {dist2(e4l)} | {dist2(e4f)} |")

# Traffic.
out.append("")
out.append("| Run | E1 window: payload / dashboard / encrypted down B/s | E3 transfers: dashboard / sections / all B/s |")
out.append("| --- | --- | --- |")
for r in runs:
    t = r["measurements"].get("E1_payload_vs_transport", "")
    p = num(r"payload down ([0-9]+) B/s", t)
    d = num(r"dashboard transactions ([0-9]+) B/s", t)
    e = num(r"encrypted SSH down ([0-9]+) B/s", t)
    e3 = ""
    for c in r["checks"]:
        if c["id"] == "E3e":
            e3 = "{} / {} / {}".format(num(r"own transactions ([0-9]+) B/s", c["detail"], int), num(r"sections ([0-9]+) B/s", c["detail"], int), num(r"all transactions ([0-9]+) B/s", c["detail"], int))
    if p or e3:
        out.append(f"| {r['label']} | {'-' if p is None else f'{p:.0f} / {d:.0f} / {e:.0f}'} | {e3 or '-'} |")
# The E2a series a run recorded (since verification round 4): `time:value` tokens, a gap as
# `time:gap=reason` with the reason's spaces as underscores, so a token never holds a space.
def parse_series(text):
    points = []
    for token in text.split():
        at, value = token.split(":", 1)
        points.append((float(at), None if value.startswith("gap=") else float(value)))
    return points

recorded = [r for r in runs if "E2a_host_series" in r["measurements"]]
if recorded:
    out.append("")
    out.append("| Run | E2a host samples (gaps) | E2a process samples (gaps) | Logged transitions |")
    out.append("| --- | --- | --- | --- |")
    for r in recorded:
        m = r["measurements"]
        host, process = parse_series(m["E2a_host_series"]), parse_series(m.get("E2a_process_series", ""))
        logged = m.get("E2a_logged_transitions", "").split()
        gaps = lambda points: sum(1 for _, v in points if v is None)
        out.append(f"| {r['label']} | {len(host)} ({gaps(host)}) | {len(process)} ({gaps(process)}) | {len(logged)} |")
# E3(c)'s first items against the box's own reads (PX-073-G06): every Disk and Network item the run
# recorded is compared with the bytes the harness's reads (`LABEL.e3-first.jsonl`, beside the
# record) counted in the interval it states, its counters read DELTA before its stamp, over DELTA
# from 0 to 0.25 s (-0.5 to 0.75 s for a fallback row, timed to its second + 0.5 s); the DELTA range with the least total error is srtop's read-to-stamp lag, and a
# first 0 B/s item is re-judged at every lag in that range on the bytes the reads certainly and
# possibly counted in its interval (settled when not even 1 KiB/s possibly moved, a false zero when
# at least 1 KiB/s certainly did, otherwise ambiguous). A re-judgement, beside the run's
# own E3c. Since the user's decision of 2026-12-21 (dashboard.md A14) it decides E3(c)'s "no zero";
# the run's E3c check stays as recorded information. Shown only for runs that kept both.
SERIES_COUNTERS = {"Disk read": ("disk", 0, 512), "Disk write": ("disk", 1, 512), "Receive": ("net", 0, 1),
                   "Transmit": ("net", 1, 1)}

def counter_of(label):
    """The reads' counter for a recorded series label (spaces recorded as underscores): an
    aggregate (`Disk_read`, `Receive`, ...) or a device's (`rx_eth_prod` is direction `rx` of
    device `eth_prod`: split at the first underscore only, since a device name may hold one).
    None for a label that is neither (PR #156 review)."""
    if label.replace("_", " ") in SERIES_COUNTERS:
        return SERIES_COUNTERS[label.replace("_", " ")], None
    direction, separator, device = label.partition("_")
    kind = {"read": "Disk read", "write": "Disk write", "rx": "Receive", "tx": "Transmit"}.get(direction)
    if separator and device and kind:
        return SERIES_COUNTERS[kind], device
    return None

def aligned(r, directory):
    path = os.path.join(directory, r["label"] + ".e3-first.jsonl")
    m = r["measurements"]
    if not os.path.exists(path) or "E3_first_disk_series" not in m:
        return None
    with open(path, encoding="ascii") as source:
        reads = sorted((json.loads(line) for line in source if line.strip()), key=lambda read: read["t"])
    if not reads:
        return None
    interval = r["interval_ms"] / 1000
    items = {}
    for token in (m["E3_first_disk_series"] + " " + m.get("E3_first_network_series", "")).split():
        label, at, value, _ = token.split("|")
        if not value.startswith("gap"):
            items.setdefault(label, []).append((float(at), float(value)))
    # A label the reads have no counter for is left out of the fit; a first zero in one is not
    # re-checkable, said in the table and on stderr, and never aborts the summary.
    counters = {label: counter_of(label) for label in items}
    unknown = sorted(label for label, found in counters.items() if found is None)
    if unknown:
        print(f"summarize: {r['label']}: no counter for series {', '.join(unknown)}; left out of the E3(c) fit", file=sys.stderr)
    def count(table, index, scale, device, at):
        last = None
        for read in reads:
            if read["t"] > at:
                break
            last = read
        if last is None or read["t"] <= at:
            return None
        values = last[table].values() if device is None else [last[table].get(device)]
        if any(v is None for v in values):
            return None
        return sum(v[index] for v in values) * scale
    # A fallback row's time is its second + 0.5 s: its stamp lies up to 0.5 s either side, but every
    # sample of one srtop has the same phase in its second, so one DELTA still fits the run.
    steps = range(26) if r["profile"] != "fallback" else range(-50, 76)
    def bounds(table, index, scale, device, low, high):
        """Bytes the reads certainly and possibly counted in [low, high]: the read steps wholly
        inside it, and those overlapping it (the reads are 0.1 s apart)."""
        if reads[0]["t"] > low or reads[-1]["t"] < high:
            return None
        certain = possible = 0
        for a, b in zip(reads, reads[1:]):
            if b["t"] <= low or a["t"] >= high:
                continue
            va = a[table].values() if device is None else [a[table].get(device)]
            vb = b[table].values() if device is None else [b[table].get(device)]
            if any(v is None for v in list(va) + list(vb)):
                return None
            moved = (sum(v[index] for v in vb) - sum(v[index] for v in va)) * scale
            possible += moved
            if a["t"] >= low and b["t"] <= high:
                certain += moved
        return certain, possible
    # The largest single read step: a write completing within one step can fall on either side of
    # srtop's read, which moves its bytes between two consecutive items (equal and opposite).
    largest = 0
    for label in items:
        if counters[label] is None:
            continue
        (table, index, scale), device = counters[label]
        for a, b in zip(reads, reads[1:]):
            va = a[table].values() if device is None else [a[table].get(device)]
            vb = b[table].values() if device is None else [b[table].get(device)]
            if all(v is not None for v in list(va) + list(vb)):
                largest = max(largest, (sum(v[index] for v in vb) - sum(v[index] for v in va)) * scale)
    errors = {}
    for step in steps:
        delta = step / 100
        error = moved = compared = 0
        for label, points in items.items():
            if counters[label] is None:
                continue
            (table, index, scale), device = counters[label]
            for at, value in points:
                a = count(table, index, scale, device, at - interval - delta)
                b = count(table, index, scale, device, at - delta)
                if a is None or b is None:
                    continue
                compared += 1
                moved += b - a
                error += abs((b - a) - value * interval)
        errors[delta] = (error, moved, compared)
    if not any(c for _, _, c in errors.values()):
        return None
    least = min(e for e, _, c in errors.values() if c)
    best = [d for d, (e, _, c) in errors.items() if c and e <= least + 1024]
    error, moved, compared = errors[best[0]]
    # The fit holds when srtop's items equal the reads' bytes within 2% plus 512 B an item, plus
    # twice the largest read step (one write on a boundary, counted in the neighbouring item): its
    # read time is then known, and each first 0 B/s item is judged at every lag in that range on
    # the bytes the reads certainly and possibly counted in its interval.
    holds = error <= 0.02 * moved + 512 * compared + 2 * largest
    zeros, verdicts = [], []
    for label, points in items.items():
        if not points or points[0][1] != 0:
            continue
        if counters[label] is None:
            zeros.append(f"{label} not re-checkable (no counter for this series)")
            verdicts.append("not re-checkable")
            continue
        (table, index, scale), device = counters[label]
        at = points[0][0]
        found = [bounds(table, index, scale, device, at - interval - delta, at - delta) for delta in best]
        if None in found:
            zeros.append(f"{label} -")
            verdicts.append("unsettled")
            continue
        certain, possible = min(f[0] for f in found), max(f[1] for f in found)
        zeros.append(f"{label} {int(certain)}/{int(possible)}")
        if possible < 1024 * interval:
            verdicts.append("settled")
        elif certain >= 1024 * interval:
            verdicts.append("false zero")
        else:
            verdicts.append("ambiguous")
    if not holds:
        verdict = "no fit: not settled"
    elif not verdicts:
        verdict = "no first zero"
    elif all(v == "settled" for v in verdicts):
        verdict = "every first zero settled"
    else:
        verdict = ", ".join(sorted(set(v for v in verdicts if v != "settled")))
    return f"| {r['label']} | {compared} | {best[0]:.2f}-{best[-1]:.2f} | {int(error)} / {int(moved)} ({'holds' if holds else 'does not hold'}) | {', '.join(zeros) or 'none'} | {verdict} |"

alignment = [row for row in (aligned(r, sys.argv[1]) for r in runs) if row]
if alignment:
    out.append("")
    out.append('E3(c) "no zero" is decided by this table (dashboard.md A14); the E3c row above is the run\'s in-run check, recorded information.')
    out.append("")
    out.append("| Run | Disk and network items compared | Read-to-stamp lag with least error, s | Error / bytes moved there, B (fit) | First 0 B/s items: bytes certainly / possibly in their interval there | E3(c) no zero at the fitted lag (decides, A14) |")
    out.append("| --- | --- | --- | --- | --- | --- |")
    out.extend(alignment)

# The resume's phases (since verification round 2) and the panels each cut waited for (PX-073-G06).
phased = [r for r in runs if "E4 short cut phases" in r["measurements"]]
if phased:
    out.append("")
    out.append("| Run | Short cut phases | Long cut phases | Panels and series waited for |")
    out.append("| --- | --- | --- | --- |")
    for r in phased:
        m = r["measurements"]
        panels = m.get("E4 short cut panels before the cut", "-").replace("|", "\\|")
        out.append(f"| {r['label']} | {m['E4 short cut phases']} | {m.get('E4 long cut phases', '-')} | {panels} |")
print("\n".join(out))
