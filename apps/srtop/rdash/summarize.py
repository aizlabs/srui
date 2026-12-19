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

  python3 -I apps/srtop/rdash/summarize.py EVIDENCE_DIR/native > summary.md
"""
import glob
import json
import re
import statistics
import sys

def reevaluate(checks):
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
            out.append({"id": c["id"], "status": "pass" if c["pass"] else "fail", "detail": c["detail"]})
    return out


runs = []
for path in sorted(glob.glob(sys.argv[1] + "/*.json")):
    data = json.load(open(path))
    if "checks" not in data:
        continue
    data["checks"] = [dict(c, pass_=c["status"] == "pass") for c in reevaluate(data["checks"])]
    for c in data["checks"]:
        c["pass"] = c.pop("pass_")
    runs.append(data)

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
print("\n".join(out))
