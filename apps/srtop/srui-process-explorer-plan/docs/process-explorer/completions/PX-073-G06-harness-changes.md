# What PX-073-G06's gate has to change for PX-073-G19, G20 and G21

One list for the harness on `codex/PX-073-G06-dashboard-gate-close`, which was not touched, for the state in which the three are merged. It replaces the lists in the completion notes of PX-073-G20 and PX-073-G21. PX-073-G19 changes nothing the harness reads, except that a test that points at a graph sets `graph.readoutPanel` and pins `panel.surroundings`.

## Recording (PX-073-G20)

Read at `codex/PX-073-G06-dashboard-gate-close` `94e4ec0a`; nothing there was changed. The wording of E2, E2(d) and E4(f) is a proposal to the owner (`dashboard.md` section 11.3).

`client-macos/Tests/SRUITests/ProcessExplorerDashboardGateTests.swift`

1. The name is the process table's third cell: `cells[1]` becomes `cells[2]` and `cells.count > 1` becomes `> 2` at lines 1293, 1361, 1365, 1374, 1523, 1545, 1670, 1672, 2208, 2214, 2217, 2282 and 2286.
2. `GateTap.dashboardNodeRanges`: add 577...631 (`recorded::FIRST_NODE` to `LAST_NODE`). `GateTap.dashboardModels`: 16...215, ten graphs of twenty models. Without both, the traffic of the Recorded page is not counted. `DashboardTrafficNodesTests` should compare the new range with `recorded.rs`.
3. E2: after selecting the worker, activate Start Recording (node 621), and wait until its label is `Stop Recording` and the caption (281) begins with `Recording since `.
4. E2(d): `drillSummary.contains("recorded since")` and `exited.contains("exited")` hold for a recorded process (for one that is only live the sentence says `live since … UTC, not recorded`). Add the amended wording: the caption before the start is `Live: not recorded.`; after the exit the entry on page 264 says `ended … UTC`, graphs 585 and 588 keep the worker's line, and the action controls are not enabled on that page either.
5. `historyLine` (149) is a constant text now and names no recording. E4(f) waits for it to change and would time out: wait instead for the page's label `Recorded`, no entry, no cell `🔴`, and, with a process selected, `live since` a time after the replacement. In E2(d)'s detail and in `twoHostsKeepSelectionHistoryAndIntentApart` read the caption (281), the graph's sentence and the page's label (264) instead.
6. E4 selects its own worker and records nothing: `94e4ec0a` starts no recording there, so graph 585 has no line, and "no entry after `replace`" would hold of a page that never had one. In both profiles, before E4's first cut: activate Start Recording (621) for the selected worker, wait as in item 3, then until graphs 585 and 588 (their fallback tables 586 and 589 without the metrics profile) hold the worker's line with at least the samples E4(e) compares, and the entry says `running`. E4(e)'s `E4e-history` reads the selected process's graph (180) and still holds, because the history goes on while no client is attached; read graph 585 by the same rule as well. E4(f): require the entry and its line before `replace`, and none after.
7. E2(e): add graphs 585 and 588 to the retained-sample check. E4(b): node 621 and the recording menu items 622, 624 and 626 must be disabled while stale. `clippingCheck`: add 621.

`apps/srtop/rdash/CHECKLIST.md`

8. Item 1: no Live / History in the toolbar; the tabs are Processes, Disks, Network, Recorded.
9. Item 5: after selecting the row choose Start Recording (button, context menu or Process menu); the title is "Last 15 minutes", the caption goes from "Live: not recorded." to "Recording since … UTC.", the row gets a red dot under the heading `Rec`, the tab reads "Recorded 1".
10. Item 6: "the two graphs under Last 15 minutes"; the group's help no longer names a recording or its start, the graphs' sentences say "recorded since … UTC".
11. Item 8: additionally Recorded shows the worker as ended with the time, its lines stay, and the page offers only Remove.
12. Items 15 and 17d: after `replace` the caption names no recording: it reads "Live: not recorded." for the newly selected row, the tab is "Recorded" without a number.
13. Item 17b: "the two tables under Last 15 minutes", with the recording started first; then the two tables on Recorded.
14. The paragraph on commands after the table: strike "Live / History". Add an item for the page itself: four recordings, the disabled fifth with its reason, Stop and Remove.

`apps/srtop/rdash/gate.sh`: only the comment at lines 55 to 57 speaks of historical targets. `README.md`, `summarize.py`, `local.sh` and `srtop-dashboard-launch.sh` need nothing.

The gate harness on this branch (from `origin/main`) has the same places and is left for that branch.

For both files:

15. A button of the page Recorded (Stop, Remove) is disabled until it has stood there for 0.6 s: after Start, after Stop and after an entry left wait until it is enabled. The commands for one process in the context menu and the Process menu are never disabled for the sake of the selected process, and may be chosen at once after selecting a row. Start and Stop do only what their label said where they were chosen; what is not carried out is said in the status bar (312) for 10 s, so read the page's own words there only after that.
15a. In the context menus 441 and 446 (Terminate…), the Tag items and 624 and 626 stay enabled whichever process is selected (`window-chrome.md` section 12, R9). While the window is stale the client disables them like every control.
16. In the key and the readout an ended recording reads `unavailable` and a stopped one `paused`; in the fallback tables likewise, with at most 60 rows a line.
17. Tag (79), Terminate… (328) and the outcome line (88) are children 2 and 3 of the inspector, under its name and PID line. Tab order: table, Tag, Terminate…, command line, Start Recording.

## Terminate (PX-073-G21)

The copy of the harness on `main` has the same flow and is out of date with this change. Node 84 is still published enabled exactly when Terminate… is, and node 87 still reads `Prepared #N: …`, so the predicates stand. To change:

- `ProcessExplorerDashboardGateTests.swift` `prepareInTerminateSheet`: drop `activate(prepare)`. Opening the sheet prepares; 84 is Ask Again, hidden until the question expires.
- E2(d): a refusal is the sheet's (title 460, reason 514) as well as node 87's.
- E4(b): keep 84 among the controls checked, and call it Ask Again, not "Prepare Dry Run"; the clicks on it are of a hidden button.
- E4(f): the question is withdrawn 30 s after it opened even with no sample, so `replace` has to come within that.
- After `replace`, and after any answered question, the sheet is closed: nothing may expect it to stay with an outcome. The outcome is node 88, now in the inspector, in plain words.
- `CHECKLIST.md` items 15 and 17d, `rdash/README.md` ("Every Terminate… and Prepare control"), and every quote of "Prepare Dry Run", "Confirm Dry Run", "Record a dry-run request …" and "Confirm within 30 s".
- `srtop-dashboard-launch.sh` and its cases in `selftest.sh`: both branches add `--no-dashboard`; keep this one's text, with `--actions terminate` and `--read-only`. `gate.sh`'s `GATE_ARGS` stay `--actions dry-run`, so no run can signal anything; say in R-Dashboard.md that this differs from the launcher's default.
- Terminate… while the page Recorded is shown asks about the selected process, as on every page. Its recording goes on until a scan no longer lists it, and is then marked ended.
