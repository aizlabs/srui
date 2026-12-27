# PX-073-G06 checklist run 1 (2026-12-27)

The first run of `apps/srtop/rdash/CHECKLIST.md`, on the PX-073-G06 candidate
(`a8eb66e0b4dd57c9c2d89c3b2785341177663771`), macOS 26.4.1, two fresh `c7i.xlarge` spot cloudboxes
in eu-central-1 (`rdash-a`, `rdash-b`), 0 ms added RTT, set up with `checklist-session.sh`. Both
boxes were taken down afterwards; the sweep listed nothing tagged.

**Outcome: the gate stays open.** Item 16 failed, items 14 and 15 passed with defects, item 11 and
the VoiceOver halves of items 10, 12, 15 and 17 were not run. The fixes are tickets PX-070-G04,
PX-073-G07, PX-073-G08 and PX-073-G09; PX-073-G06 now depends on them.

Who observed: items 1–8 were run and observed by the person. Items 9–17 were driven and observed by
Claude through screenshots and the accessibility tree (no audio), at the person's request, and do not
count as the person's run under CHECKLIST.md's rule ("Do not mark an item PASS unless you saw or heard
it yourself"). For items 9–17 Claude relaunched the same release binary inside a temporary,
ad-hoc-signed application bundle (`io.github.aizlabs.srui.checklist-client`), because the installed
client has no bundle identifier and could not be granted to the automation (PX-073-G09).

Deviations: the checklist's `trend` worker (80 s) ended before it could be selected, so items 5–8 used
`rdash-t-4243`, started by hand with `box_helper.py trend rdash-t-4243 180 10`. Item 7 was repeated under
`busy` because the first pause fell on an idle host. Item 16's exact 760x560 resize was not done; its
verdict rests on the 440x352 and full-size windows.

## Results

| # | Result | Note |
|---|---|---|
| 1 | PASS | Live rows, 4 panels, titlebar "srui@srtop-devbox · session 4893dee3…". Cosmetic: default divider leaves Disk/Network graphs below the fold (pane scrolls, divider drags fine); in a narrow window the Pause/Refresh/interval row is half-covered by the filter row; panel Hide/Move button rows are bulky. |
| 2 | PASS | rdash-b worker first row after Cmd-4, Cmd-L, Up; inspector named it. |
| 3 | PASS | VO read the inspector (PID, rdash-b, state, start time), "CPU panel" group, graph sentence with %, "every 1 s", time. |
| 4 | PASS | Option-Cmd-F, "rdash": letters at once, status "rdash", only worker rows. |
| 5 | PASS | rdash-t-4243 (180 s trend, started by hand; checklist`s 80 s one ended before selection): "recorded since 2026-12-27 07:34:53 UTC; no gaps"; drill-down square wave 0/100% every 10 s. |
| 6 | PASS | VO read the drill-down sentence (CPU, resident, sampled, recorded since) and the CPU graph sentence. Fallback table rows not read (optional). |
| 7 | PASS | Pause freezes the view; CPU panel marks it ("CPU busy: paused 12s, since 08:38:28"), dashed gap bands; re-run under busy: line at ~25% either side of the band, no dip to zero. Not checked: whether the line is interrupted inside the band at this scale; fallback "paused 3s" row (VO table). Screenshots 5, 7. |
| 8 | PASS | rdash-t-4243 after exit: drill-down keeps history ("recorded from 07:34:53 until a scan at 07:36:59 found it exited; no gaps; read-only: no action applies to it"); Prepare dimmed; status "No action applies to the selected process: the process left". Wording differs slightly from the checklist's "exited: read-only, no action applies to it". VO "dimmed" not checked. Screenshot 6. |
| 9 | PASS (Claude, mouse not keyboard) | nvme0n1 / enp39s0 selected in the device tables; buttons became "Hide series of disk nvme0n1" / "Hide series of interface enp39s0"; legends gained read/write nvme0n1 and rx/tx enp39s0. |
| 10 | PASS visual (Claude); VO wording not checked | disk: nvme0n1 write series ~16-24 MiB/s, host written 16.1 MiB/s; net: rx enp39s0 ~10 MiB/s (axis 10.1 MiB/s). Graph sentences need VoiceOver. |
| 11 | not run | VoiceOver only. |
| 12 | PASS (Claude); VO announcement not checked | `cut` 08:54:41.7; within ~1 s the title read "Process Explorer – disconnected — showing data from revision 12070 (stale)"; values stayed. Also: the Connections window jumped in front with a modal "Connection Failed — transport ended: Transport connection failed: SSH process terminated with exit code 255: Connection to 127.0.0.1 closed by remote host." alert. |
| 13 | PASS (Claude), weak | All buttons/checkboxes dimmed while stale. Down Arrow did not move the highlight, but with the "rdash" filter only one row was listed, so this proves little. Prepare not reached (inspector below the fold). |
| 14 | PASS with defect (Claude) | Connect after ~40 s: "connecting — showing data from revision 12070 (stale)", then cleared within ~3 s. Filter "rdash" and selection (PID 4549 rdash-b-1060) kept. DEFECT: the Process Explorer window is recreated at 440x352 at a new position; size and divider position lost. |
| 15 | PASS with defect (Claude); VO not checked | `replace` then Connect: titlebar shows new session df12b88301c4a53d4aac2c4499e2d451; "Session Replaced" alert names old 4893dee3… and new df12b883…. DEFECT: the alert opened BEHIND the new Process Explorer window (attached to the Connections window); it only became visible after clicking the Connections window. Also first a "Connection Failed — transport ended: receive stream closed by peer" alert. New window again 440x352; filter reset (new incarnation, expected). History-line / Prepared-intent not checked. |
| 16 | FAIL (Claude) | Exact 760x560 resize not done (drag blocked by tool permissions). At 440x352: Pause/Refresh/interval row half-covered by the filter row, every control row and status line cut at the right edge. Full size (1665x1011): status lines cut ("…showing all 133 pro", "Hide Resident"), meter text cut mid-word, list pane width jumps 1280→840 px with status-text length, Disk/Network device tables run under the list pane's controls, inspector only reachable by dragging the divider. The list never collapsed below a few rows. Screenshots 1–4 (person) and Claude's captures. |
| 17 | PASS visual (Claude); VO not checked | Relaunched the same binary with --decline-profile io.github.aizlabs.srui.metrics/1. CPU and Memory panels: Series/Time/Value tables, no graph; under `busy` the newest rows read CPU busy 25.0–25.2 %. Drill-down for rdash-b-1714: table rows "CPU 07:57:24 99.9 %", no graph. Notes: tables show 3 rows; times are UTC with no zone label while graph axes elsewhere use local time; Disk/Network panels came back compact (expanded state not kept across client relaunch). |
| 18 | PASS (Claude) | `done` at the session prompt: "ssh-config-alias: restored ~/.ssh/config exactly as it was"; the session reused boxes left by an earlier attempt, so it left them running as found and `gate.sh down rdash-a rdash-b` took them down: no instances, security groups, key pairs, volumes or open spot requests tagged Project=srui-cloudbox in eu-central-1. |

## Findings

- Bottom pane (list controls): width jumps as status texts change; long status lines are cut at the right edge instead of wrapping ("showing all 133 pro", "following never changes the sele", "Hide Resident" button cut). Contradicts item 16 / PX-070-G03 "long lines wrap at the pane's width". Screenshot 3.
- Default divider hides Disk/Network graphs; narrow window: Pause/Refresh row half-covered by filter row. Screenshots 1-2.
- Inspector: argv[2] line clipped vertically by the View-buttons row; Views / dry-run / Live-History status lines cut at right edge. Screenshot 4.
- Views status: "Not saving: the settings file /root/.config/srtop/settings i…" — srtop on the box resolves its settings under /root although it runs as srui (HOME?); text also cut. Screenshot 6.
- Full-screen 1728x1084 window (Claude's own captures, SRUIClient bundle of the same release binary): the four dashboard panels are laid out ~360 px wide each in a 1728 px window (most of the width unused); the Disk and Network panels' "Select a disk/interface ... to show its own series" buttons are drawn underneath the process list's first rows (the list pane overlaps the panels pane: row "1 systemd" sits on the buttons); with the device tables expanded, the Network interfaces table's last row (enp39s0) sits on top of the list's first row. The list pane's own header/controls are not visible at all in that state.
- Meter rows truncate mid-word ("Memory: 444.9 MiB used of 7.6 GiB (5.7% of tot", "Move Swap meter earl", "Move Network p").
- The inspector keeps showing an expired record ("its last-observed record is no longer kept ... select another row") with the drill-down graph still drawn from it.
- Reconnect (item 14) recreates the Process Explorer window at 440x352; size, position and the divider are lost. Disconnect pops the Connections window to the front with a modal "Connection Failed" alert that steals focus from the stale window.
- After window zoom the inspector is below the list with no scroll path to it; it only appears after dragging the divider up.
- "Session Replaced" alert is presented on the Connections window but the new Process Explorer window opens on top of it, so the alert is invisible until the user clicks the Connections window.
- Numeric fallback tables are 3 rows tall and open scrolled to the oldest rows; their Time column is server UTC without a zone label while the graph axes show the Mac's local time (08:5x vs 07:5x).
