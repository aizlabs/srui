#!/usr/bin/env python3
"""PX-073-G02: the box side of the R-Dashboard gate (dashboard.md section 11.2).

Copied by gate.sh to /home/srui/rdash/ on a cloudbox and run there as the unprivileged
`srui` account, never as root. Every workload is owned by that account, bounded in time,
and ends by itself; `stop` ends whatever is left. The harness reads /proc for its reference
values itself (`sampler`), at its own times, and never through srtop.

  box_helper.py now                                  the box clock, Unix seconds
  box_helper.py clock                                one clock reading per input line (offset)
  box_helper.py background SECONDS                   200 idle sleepers
  box_helper.py busy NAME SECONDS                    one CPU-bound worker named NAME
  box_helper.py trend NAME SECONDS PERIOD            NAME alternates PERIOD s busy / idle
  box_helper.py idle NAME SECONDS                    one idle process named NAME
  box_helper.py disk MIB CHUNK_MIB SECONDS           MIB written in CHUNK_MIB chunks with fsync
  box_helper.py net-recv PORT SECONDS                accepts one connection, discards it
  box_helper.py net-send HOST PORT MIB RATE_KIB      sends MIB at RATE_KIB KiB/s
  box_helper.py sampler OUT SECONDS INTERVAL_MS      /proc/stat, diskstats, net/dev to OUT
  box_helper.py usage OUT SECONDS COMM...            CPU and RSS of processes named COMM
  box_helper.py fetch-btop                           the pinned btop, digest-checked
  box_helper.py stop [PREFIX]                        ends every worker this helper started, with
                                                     every process it started (each workload leads
                                                     its own process group), or only the workers
                                                     whose name starts with PREFIX
  box_helper.py reset                                stop, then empty the log directory

  box_helper.py --run TOKEN COMMAND ...               every line COMMAND logs carries run=TOKEN

Logs (start and end times on the box clock) go to /home/srui/rdash/log/. A transfer (disk,
net-recv, net-send) that fails logs `error reason=<ExceptionType> <time>` instead of `end`, so
the harness stops waiting for it at once.
"""

import hashlib
import json
import os
import re
import signal
import socket
import subprocess
import sys
import tarfile
import time
import urllib.request

HOME = "/home/srui/rdash"
BIN = HOME + "/bin"
LOG = HOME + "/log"
TMP = HOME + "/tmp"
# dashboard.md section 2: the pinned btop release asset and its published digest.
BTOP_URL = (
    "https://github.com/aristocratos/btop/releases/download/v1.4.8/"
    "btop-x86_64-unknown-linux-musl.tar.gz"
)
BTOP_SHA256 = "af589cf82cc9ea9c29ce050b9239a13bef2d1492256d476156e1054a42ce89ad"
# The kernel keeps 15 bytes of a command name (comm), which is what srtop lists.
NAME = re.compile(r"^rdash-[a-z0-9-]{1,9}$")
MAX_SECONDS = 900
SLEEPERS = 200


def die(message):
    print(f"box_helper: {message}", file=sys.stderr)
    sys.exit(2)


def bounded(text, low, high, what):
    try:
        value = int(text)
    except ValueError:
        die(f"{what} must be a whole number, got {text!r}")
    if not low <= value <= high:
        die(f"{what} must be {low} to {high}, got {value}")
    return value


# `--run TOKEN` before the command: every line this invocation logs (the workers' own shell lines
# too) carries `run=TOKEN`, so the harness reads this invocation's lines and none of an earlier
# one's in the same log (PR #151 review: the peer box's logs are never reset between runs).
RUN = None
RUN_TOKEN = re.compile(r"^[a-z0-9-]{1,40}$")


def tag():
    return f" run={RUN}" if RUN else ""


def log(name, line):
    os.makedirs(LOG, exist_ok=True)
    with open(f"{LOG}/{name}", "a", encoding="ascii") as out:
        out.write(f"{line}{tag()} {time.time():.6f}\n")


def logged_failure(name, action):
    """Runs ACTION; an exception logs `error reason=TYPE` to NAME's log (the harness's signal to
    stop waiting for `end`) and exits 1."""
    try:
        action()
    except Exception as error:  # every failure, reported by its type only
        log(name, f"error reason={type(error).__name__}")
        print(f"box_helper: {name}: {type(error).__name__}: {error}", file=sys.stderr)
        sys.exit(1)


def named_bash(name):
    """`bash` under NAME, so the kernel's comm (what srtop publishes) is NAME."""
    if not NAME.match(name):
        die(f"worker names are rdash-[a-z0-9-]{{1,9}} (15 bytes), got {name!r}")
    os.makedirs(BIN, exist_ok=True)
    path = f"{BIN}/{name}"
    if os.path.lexists(path):
        os.unlink(path)
    os.symlink("/bin/bash", path)
    return path


def busy(name, seconds):
    path = named_bash(name)
    log(name, f"start pid={os.getpid()}")
    # Shell builtins only: the named process itself is the one that spins.
    script = (
        "export LC_ALL=C; end=$(( ${EPOCHREALTIME/./} + %d000000 )); "
        "while (( ${EPOCHREALTIME/./} < end )); do :; done; "
        "echo \"end%s $EPOCHREALTIME\" >> %s/%s" % (seconds, tag(), LOG, name)
    )
    os.execv(path, [name, "-c", script])


def idle(name, seconds):
    """NAME waits for SECONDS (its child `sleep` does the waiting), using no CPU."""
    path = named_bash(name)
    log(name, f"start pid={os.getpid()}")
    os.execv(path, [name, "-c", "sleep %d; echo \"end%s $EPOCHREALTIME\" >> %s/%s" % (seconds, tag(), LOG, name)])


def trend(name, seconds, period):
    path = named_bash(name)
    log(name, f"start pid={os.getpid()}")
    script = (
        "export LC_ALL=C; log=%s/%s; stop=$(( ${EPOCHREALTIME/./} + %d000000 )); "
        "while (( ${EPOCHREALTIME/./} < stop )); do "
        "  echo \"busy%s $EPOCHREALTIME\" >> $log; "
        "  t=$(( ${EPOCHREALTIME/./} + %d000000 )); "
        "  while (( ${EPOCHREALTIME/./} < t )); do :; done; "
        "  echo \"idle%s $EPOCHREALTIME\" >> $log; "
        "  sleep %d; "
        "done; echo \"end%s $EPOCHREALTIME\" >> $log" % (LOG, name, seconds, tag(), period, tag(), period, tag())
    )
    os.execv(path, [name, "-c", script])


def background(seconds):
    log("background", "start")
    # argv[0] names them as this helper's (the kernel's comm stays `sleep`), so `stop` finds them
    # even after this process is gone.
    children = [
        subprocess.Popen(["rdash-sleep", str(seconds)], executable="/bin/sleep", stdin=subprocess.DEVNULL)
        for _ in range(SLEEPERS)
    ]
    for child in children:
        child.wait()
    log("background", "end")


def disk(mib, chunk_mib, seconds):
    """MIB written to a temporary file in CHUNK_MIB chunks, each fsynced, paced over SECONDS."""
    os.makedirs(TMP, exist_ok=True)
    path = f"{TMP}/disk-{os.getpid()}.bin"
    chunks = mib // chunk_mib
    block = b"\x5a" * (chunk_mib * 1024 * 1024)
    log("disk", f"start chunks={chunks} chunk_mib={chunk_mib}")
    start = time.monotonic()
    try:
        with open(path, "wb") as out:
            for index in range(chunks):
                out.write(block)
                out.flush()
                os.fsync(out.fileno())
                due = start + (index + 1) * seconds / chunks
                pause = due - time.monotonic()
                if pause > 0:
                    time.sleep(pause)
        log("disk", "end")
    finally:
        # A file that could not be created leaves nothing to remove (and the error stays the
        # open's, not this unlink's).
        if os.path.exists(path):
            os.unlink(path)


def net_recv(port, seconds):
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind(("0.0.0.0", port))
    server.listen(1)
    server.settimeout(seconds)
    deadline = time.monotonic() + seconds
    log("net-recv", f"listening port={port}")
    connection, _ = server.accept()
    total = 0
    log("net-recv", "start")
    while time.monotonic() < deadline:
        connection.settimeout(max(0.1, deadline - time.monotonic()))
        data = connection.recv(1 << 16)
        if not data:
            break
        total += len(data)
    log("net-recv", f"end bytes={total}")


def net_send(host, port, mib, rate_kib):
    total = mib * 1024 * 1024
    rate = rate_kib * 1024
    chunk = b"\0" * (64 * 1024)
    connection = socket.create_connection((host, port), timeout=10)
    sent = 0
    log("net-send", "start")
    start = time.monotonic()
    while sent < total:
        size = min(len(chunk), total - sent)
        connection.sendall(chunk[:size])
        sent += size
        due = start + sent / rate
        pause = due - time.monotonic()
        if pause > 0:
            time.sleep(pause)
    connection.shutdown(socket.SHUT_WR)
    log("net-send", f"end bytes={sent}")
    connection.close()


def whole_disks():
    """Block devices that are whole disks (not partitions), as /sys/block lists them."""
    return {name for name in os.listdir("/sys/block") if not name.startswith(("loop", "ram"))}


def read_counters(disks):
    with open("/proc/stat", encoding="ascii") as stat:
        cpu = [int(x) for x in stat.readline().split()[1:9]]
    disk = {}
    with open("/proc/diskstats", encoding="ascii") as stats:
        for line in stats:
            fields = line.split()
            if fields[2] in disks:
                disk[fields[2]] = [int(fields[5]), int(fields[9])]
    net = {}
    with open("/proc/net/dev", encoding="ascii") as dev:
        for line in dev.readlines()[2:]:
            name, rest = line.split(":", 1)
            name = name.strip()
            if name != "lo":
                fields = rest.split()
                net[name] = [int(fields[0]), int(fields[8])]
    return cpu, disk, net


def sampler(out, seconds, interval_ms):
    disks = whole_disks()
    deadline = time.time() + seconds
    period = interval_ms / 1000.0
    with open(out, "w", encoding="ascii") as sink:
        while time.time() < deadline:
            stamp = time.time()
            cpu, disk_counters, net = read_counters(disks)
            sink.write(json.dumps({"t": round(stamp, 6), "cpu": cpu, "disk": disk_counters, "net": net}) + "\n")
            sink.flush()
            time.sleep(max(0.0, period - (time.time() - stamp)))


def process_table(comms):
    """pid -> (comm, utime + stime ticks, rss bytes) for every process named one of COMMS."""
    page = os.sysconf("SC_PAGE_SIZE")
    found = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat", encoding="latin-1") as stat:
                text = stat.read()
            with open(f"/proc/{entry}/statm", encoding="ascii") as statm:
                rss_pages = int(statm.read().split()[1])
        except OSError:
            continue
        comm = text[text.index("(") + 1 : text.rindex(")")]
        if comm not in comms:
            continue
        fields = text[text.rindex(")") + 2 :].split()
        found[int(entry)] = (comm, int(fields[11]) + int(fields[12]), rss_pages * page)
    return found


def usage(out, seconds, comms):
    """Mean CPU share (of one CPU) and mean/max resident memory per command over SECONDS."""
    ticks = os.sysconf("SC_CLK_TCK")
    first = process_table(comms)
    started = time.monotonic()
    rss = {comm: [] for comm in comms}
    while time.monotonic() - started < seconds:
        time.sleep(1.0)
        for comm, _, resident in process_table(comms).values():
            rss[comm].append(resident)
    last = process_table(comms)
    elapsed = time.monotonic() - started
    report = {"seconds": round(elapsed, 3), "commands": {}}
    for comm in comms:
        pids = sorted(pid for pid, row in last.items() if row[0] == comm and pid in first)
        cpu = sum(last[pid][1] - first[pid][1] for pid in pids) / ticks / elapsed * 100.0
        samples = rss[comm]
        report["commands"][comm] = {
            "pids_whole_window": pids,
            "cpu_percent_of_one_cpu": round(cpu, 2),
            "rss_mean_bytes": int(sum(samples) / len(samples)) if samples else None,
            "rss_max_bytes": max(samples) if samples else None,
        }
    with open(out, "w", encoding="ascii") as sink:
        json.dump(report, sink, indent=1)
    print(json.dumps(report))


def fetch_btop():
    os.makedirs(HOME, exist_ok=True)
    archive = f"{HOME}/btop.tar.gz"
    urllib.request.urlretrieve(BTOP_URL, archive)
    with open(archive, "rb") as data:
        digest = hashlib.sha256(data.read()).hexdigest()
    if digest != BTOP_SHA256:
        os.unlink(archive)
        die(f"btop digest {digest} is not the pinned {BTOP_SHA256}; refused")
    # Only the one regular file is read out of the archive, by name; nothing else is extracted.
    with tarfile.open(archive) as tar:
        member = tar.getmember("./btop/bin/btop")
        if not member.isfile():
            die("the archive's btop/bin/btop is not a regular file")
        with tar.extractfile(member) as source, open(f"{HOME}/btop", "wb") as target:
            target.write(source.read())
    os.chmod(f"{HOME}/btop", 0o755)
    os.unlink(archive)
    version = subprocess.run([f"{HOME}/btop", "--version"], capture_output=True, text=True, check=True)
    print(f"btop sha256:{digest} {version.stdout.splitlines()[0]}")


HELPER = HOME + "/box_helper.py"


def own_group():
    """Makes this workload the leader of its own session and process group, so that `stop` ends
    it together with every process it starts (idle's and trend's `sleep`, background's sleepers;
    PR #151 review: a worker's `sleep` outlived it). `cloudbox.sh exec -d` starts the helper with
    `setsid -f`, which already does this; started any other way, it is done here."""
    if os.getpgrp() != os.getpid():
        os.setsid()


def processes():
    """(pid, ppid, pgid, uid, argv) of every process, from /proc."""
    table = []
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat", "rb") as stat:
                data = stat.read()
            with open(f"/proc/{entry}/cmdline", "rb") as cmdline:
                argv = [word for word in cmdline.read().split(b"\0") if word]
            uid = os.stat(f"/proc/{entry}").st_uid
        except OSError:
            continue
        # After the command name in parentheses: state, ppid, pgrp.
        fields = data[data.rindex(b")") + 2:].split()
        table.append((int(entry), int(fields[1]), int(fields[2]), uid, argv))
    return table


def plan_stop(table, me, uid, prefix=None):
    """What `stop` signals, from a process table: ("group", PGID) for a harness process that leads
    its own group (the group holds that worker and what it started, nothing else), ("pid", PID)
    for one that does not, and then its children too. Harness processes are those of this uid whose
    argv[0] starts with `rdash-` (or PREFIX), and, without a prefix, the helper itself run by a
    Python interpreter (the helper's path as an argument, not inside a shell's `-c` string). Never
    this process, its ancestors (the shell or ssh session that ran it) or its own group."""
    by_pid = {pid: (ppid, pgid, owner, argv) for pid, ppid, pgid, owner, argv in table}
    my_group = by_pid[me][1] if me in by_pid else os.getpgrp()
    ancestors, walk = set(), me
    while walk in by_pid and walk not in ancestors and walk > 1:
        ancestors.add(walk)
        walk = by_pid[walk][0]
    marker = (prefix or "rdash-").encode()
    helper = HELPER.encode()

    def harness(argv):
        if not argv:
            return False
        if argv[0].startswith(marker):
            return True
        return prefix is None and os.path.basename(argv[0]).startswith(b"python") and helper in argv[1:]

    actions = set()
    for pid, (ppid, pgid, owner, argv) in by_pid.items():
        if owner != uid or pid in ancestors or not harness(argv):
            continue
        if pgid == pid and pgid != my_group:
            actions.add(("group", pgid))
            continue
        actions.add(("pid", pid))
        for child, (parent, _, child_owner, _) in by_pid.items():
            if parent == pid and child_owner == uid and child not in ancestors:
                actions.add(("pid", child))
    return sorted(actions)


def stop(prefix=None):
    """Ends every process this helper started (its named workers, sleepers, transfers) with what
    they started, or only the named workers whose name starts with PREFIX."""
    ended = 0
    for kind, number in plan_stop(processes(), os.getpid(), os.getuid(), prefix):
        try:
            (os.killpg if kind == "group" else os.kill)(number, signal.SIGTERM)
            ended += 1
        except OSError:
            pass
    print(f"stopped {ended}")


def main(argv):
    global RUN
    if argv[:1] == ["--run"]:
        if len(argv) < 2 or not RUN_TOKEN.match(argv[1]):
            die("--run takes a token of 1 to 40 of [a-z0-9-]")
        RUN, argv = argv[1], argv[2:]
    if not argv:
        die("usage: see the module docstring")
    if os.getuid() == 0:
        die("run as the box's unprivileged account, never as root")
    command, rest = argv[0], argv[1:]
    if command in ("background", "busy", "idle", "trend", "disk", "net-recv", "net-send", "sampler", "usage"):
        own_group()
    if command == "now":
        print(f"{time.time():.6f}")
    elif command == "clock":
        for _ in sys.stdin:
            print(f"{time.time():.6f}", flush=True)
    elif command == "background" and len(rest) == 1:
        background(bounded(rest[0], 1, MAX_SECONDS * 2, "SECONDS"))
    elif command == "busy" and len(rest) == 2:
        busy(rest[0], bounded(rest[1], 1, 120, "SECONDS"))
    elif command == "idle" and len(rest) == 2:
        idle(rest[0], bounded(rest[1], 1, MAX_SECONDS, "SECONDS"))
    elif command == "trend" and len(rest) == 3:
        trend(rest[0], bounded(rest[1], 1, 180, "SECONDS"), bounded(rest[2], 1, 30, "PERIOD"))
    elif command == "disk" and len(rest) == 3:
        args = (bounded(rest[0], 8, 1024, "MIB"), bounded(rest[1], 1, 64, "CHUNK_MIB"), bounded(rest[2], 1, 120, "SECONDS"))
        logged_failure("disk", lambda: disk(*args))
    elif command == "net-recv" and len(rest) == 2:
        args = (bounded(rest[0], 1024, 65535, "PORT"), bounded(rest[1], 1, 300, "SECONDS"))
        logged_failure("net-recv", lambda: net_recv(*args))
    elif command == "net-send" and len(rest) == 4:
        socket.inet_aton(rest[0])
        args = (rest[0], bounded(rest[1], 1024, 65535, "PORT"), bounded(rest[2], 1, 1024, "MIB"), bounded(rest[3], 64, 1024 * 1024, "RATE_KIB"))
        logged_failure("net-send", lambda: net_send(*args))
    elif command == "sampler" and len(rest) == 3:
        sampler(rest[0], bounded(rest[1], 1, MAX_SECONDS, "SECONDS"), bounded(rest[2], 20, 5000, "INTERVAL_MS"))
    elif command == "usage" and len(rest) >= 3:
        usage(rest[0], bounded(rest[1], 1, 600, "SECONDS"), rest[2:])
    elif command == "fetch-btop" and not rest:
        fetch_btop()
    elif command == "stop" and not rest:
        stop()
    elif command == "stop" and len(rest) == 1:
        if not re.match(r"^rdash-[a-z0-9-]{1,9}$", rest[0]):
            die(f"a prefix is rdash-[a-z0-9-]{{1,9}}, got {rest[0]!r}")
        stop(rest[0])
    elif command == "reset" and not rest:
        stop()
        time.sleep(1)
        for entry in os.listdir(LOG) if os.path.isdir(LOG) else []:
            os.unlink(f"{LOG}/{entry}")
    else:
        die(f"unknown command or arguments: {argv!r}")


if __name__ == "__main__":
    main(sys.argv[1:])
