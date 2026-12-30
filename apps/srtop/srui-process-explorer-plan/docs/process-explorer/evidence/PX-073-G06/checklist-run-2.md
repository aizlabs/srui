# PX-073-G06 checklist run 2 (2026-12-30)

The second run of `apps/srtop/rdash/CHECKLIST.md`, after PX-070-G04, PX-073-G07, PX-073-G08 and
PX-073-G09 merged, on the PX-073-G06 candidate (`40c4ebf08ca073c69bbec677e14cae803f5c0a8a`), macOS
26.4.1, two fresh `c7i.xlarge` spot cloudboxes in eu-central-1 (`rdash-a`, `rdash-b`), 0 ms added RTT,
set up with `checklist-session.sh --yes` and the client it installed (`SRUIClient.app`,
`io.github.aizlabs.srui.client`). Both boxes were taken down afterwards; the sweep listed nothing tagged.

**Outcome: the gate stays open.** Item 11 failed; items 2, 4, 9, 13, 14 and 16 passed with defects.
The person judged the dashboard's overall look not acceptable. The fixes are tickets PX-073-G10,
PX-073-G11 and PX-073-G12, and a design track: PX-073-G13 (design: inventory, information
architecture, wireframes, mocks), PX-016-G02 (Menu and Toolbar rendering), PX-073-G14 (commands into
menus, toolbar and a Customize dialog) and PX-073-G15 (visual pass). PX-073-G06 now depends on all seven.

Who observed: every item was driven and observed by Claude through screenshots, the macOS
accessibility tree and computer use, at the person's request; the person was at the Mac but did not
run items. VoiceOver could not be observed: its welcome dialog and caption panel are not visible to
the automation, and "Allow VoiceOver to be controlled with AppleScript" did not stay enabled. Each
VoiceOver half was therefore checked by reading the accessibility tree (role, label, value, help: what
VoiceOver speaks), marked "AX, not heard". Under CHECKLIST.md's rule these halves are not a person's
run; announcements (item 12) were not checked at all. Full Keyboard Access was turned on for the run
and off afterwards.

Deviations: item 1 opened the `srui@srtop-devbox` entry left from run 1 instead of adding a new one.
Item 7's "paused 3s" row cannot be seen in graph mode, so it was checked in item 17's fallback mode.

## Results

| # | Result | Note |
|---|---|---|
| 1 | PASS | Live rows, 4 panels, titlebar "srui@srtop-devbox · session f1b7b667…". The window opened at 440x352, where the top pane is about 30 pt and clips the Pause/Refresh row. |
| 2 | PASS, with defect | Cmd-4 sorts CPU descending at the first press ("Sort by CPU ↓"); worker `rdash-b-3024` first; inspector "Selected process: PID 4302 · rdash-b-3024", start time. With no selection Up Arrow selects the *last* row (AppKit), so "Up Arrow until the first row" takes about 130 keys; Down Arrow selects the first (Cmd-4, Cmd-L, Down). The checklist should say Down. |
| 3 | PASS (AX, not heard) | "Selected process: PID 4319 · rdash-b-3860", "State: R (running) · Parent: PID 1 · Started: 2026-12-30 00:21:40 UTC (server clock)"; group "CPU panel"; graph "CPU: CPU busy 25.0%, last read 00:23:03 UTC, every 1 s; last 15 min". |
| 4 | PASS, with defect | "rdash" shows at once; "Committed filter (gen 1): "rdash" · 1 of 130 rows matched"; only the worker listed. The process pane stayed scrolled below the table, so the one-row result looked like an empty table until scrolled. |
| 5 | PASS | `rdash-t-4868` selected with Cmd-L, Down; "recorded since 2026-12-30 00:23:45 UTC; no gaps"; drill-down alternates about 100% and 0% every 10 s. |
| 6 | PASS (AX, not heard) | Drill-down "CPU 99.8% of one CPU, resident 3.2 MiB, sampled 00:25:01 UTC, every 1 s; recorded since 00:23:45 UTC". No fallback table offered inside a graph. The graph's children give local times without a zone ("sampled 01:25:01") beside the group's UTC. |
| 7 | PASS (AX, not heard) | Paused: "CPU: CPU busy paused, last read 00:25:35 UTC"; after Resume a dotted break, no dip to zero, history "gaps kept: paused". In fallback mode: rows "paused 3s", "warming up 1s", then 25.1%. Wording: the paused drill-down reads "CPU paused of one CPU, resident paused". |
| 8 | PASS (AX, not heard) | Drill-down ends "exited: read-only, no action applies to it"; Prepare disabled, help ends "Unavailable for the selected process: the process left; only its last-observed record remains." |
| 9 | PASS, with defect | Both panels expanded; "Show series of disk nvme0n1" and "… interface enp39s0" turned to "Hide series of …" and the legends gained the device's two series. From a device table Tab never reaches that panel's "Show series of …" button (Compact Network panel → disk table → scrollbar → network table → scrollbar → filter); only Shift-Tab past the graph reaches it. With both expanded only the graphs' legend line is above the divider. |
| 10 | PASS (AX, not heard) | Disk write 16.0 then 24.1 MiB/s; Network scale 10.1 MiB/s with rx enp39s0 rising. Sentences name unit, "every 1 s", a time, no process; "host" is in the series names, not the sentence. |
| 11 | **FAIL** (AX, not heard) | With Memory and swap hidden the rows are "CPU and disk panels" and "Network panel", which holds the panel "Network panel": the name is read twice and the outer group is not a panel. Not acceptable (PX-073-G10). Hiding the panel replaced the window (new window identifier, same frame), and it and "Restore default panels" reset both panes' scroll positions (PX-073-G11). |
| 12 | PASS (announcement not checked) | Within about 500 ms "disconnected — showing data from revision 24773 (stale)"; values stay. |
| 13 | PASS, with defect | Down did not move the selection (one row only, so weak); Prepare, Pause and Refresh disabled. Prepare's help gives no reason while stale (PX-073-G12); the filter field stays enabled. |
| 14 | PASS, with defect | "connecting — …" at 0.5 s, cleared by 1.0 s; selection, filter and scroll as before. Keyboard focus came back in the refresh-interval field with "1000" selected, not the table (PX-073-G12). The Connections row's error text is cut off mid-word. |
| 15 | PASS (AX, not heard) | Sheet "Session Replaced" names both sessions; titlebar shows `023e3c51…`; history names recording `0e7cd324`; no "Prepared". Focus again lands in the interval field after OK. |
| 16 | PASS, with defect | 763x565 pt; the list keeps at least 3 rows at the lowest divider; meters, inspector and history lines wrap at the pane's width. Right after the resize the process pane showed only the table header until scrolled (PX-073-G11); the scroll wheel over the table scrolls only the table. |
| 17 | PASS (AX, not heard) | Relaunched with `--decline-profile io.github.aizlabs.srui.metrics/1`; no graph anywhere; tables "CPU history samples, times in UTC" etc.; rows "CPU busy · 00:36:10 · 25.2%", never 0% while busy; drill-down rows "CPU · 00:36:22 · 100.0%", "Resident · 00:36:22 · 3.1 MiB". After the relaunch the window opened at 440x352 again. |
| 18 | PASS | Client quit; `~/.ssh/config` restored exactly; nothing tagged left. |

## Findings beyond the items

- Look: the content area is mostly configuration buttons ("Hide CPU meter", "Move CPU meter earlier",
  "Move CPU panel later", "Hide PID column", … about forty) and inline explanatory prose, because the
  Menu and Toolbar node types are deferred and unrendered (PX-073-G13 to PX-073-G15, PX-016-G02).
- The window's frame is not kept across an app restart; the default 440x352 is too small for the
  dashboard.
- Time zones: accessibility values mix UTC (group sentences) and unlabelled local time (series
  children); the graphs' axes are local time, the tables UTC.
