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

## The page Recorded drawn anew (PX-073-G20, 2027-01-02)

Read at `codex/PX-073-G06-dashboard-gate-close` `1402a51f`, which follows the page's first form; nothing there was changed. This section goes before the items above where they name the page's nodes, its entries' texts, `unavailable` or `paused`. Unchanged: the page (264), its tab's titles, the empty page's text (577), the recording command (621, 622, 624, 626, 628), its captions, the mark, 0.6 s before a button of the page is enabled, and what Start, Stop and Remove do.

**Nodes** (`apps/srtop/src/recorded.rs`).

| | First form | Now |
| --- | --- | --- |
| The module's nodes | 577 to 631 | 577 to 597 (the page), 619 to 628 (the command, as before), 629 to 736 (the rows); 598 to 618 do not exist. `FIRST_NODE` is 577, `LAST_NODE` 736 (written as an expression), `is_node` says which are its own |
| `RECORDED_SPLIT`, `RECORDED_GRAPHS`, `RECORDED_CPU_ROW`, `RECORDED_CPU_BODY` and the like | there | gone. `RECORDED_FIGURE` (578) holds the headings (579), the rows' Scroll `RECORDED_LIST` (585) with `RECORDED_ENTRIES` (586), and the time axis (587) |
| The note | 590 | 597 |
| An entry | `ENTRY_BASE` 591, `NODES_PER_ENTRY` 7: row, text, name, state, figures, Stop, Remove | `ENTRY_BASE` 629, `NODES_PER_ENTRY` 27: +0 row, +5 name, +6 `PID 4410`, +7 state, +8 Stop, +9 Remove |
| The graphs | 585 and 588 for all, tables 586 and 589 | two for each place: CPU at +17, its table +18; resident memory at +25, its table +26. Place 0: 646, 647, 654, 655; place 1: 673, 674, 681, 682; place 2: 700, 701, 708, 709; place 3: 727, 728, 735, 736 |
| Over a graph | its key | newest value +13 and +21, `average … · peak …` +14 and `peak …` +22, the scale +16 and +24 |
| `RECORDED_CPU_GRAPH`, `RECORDED_CPU_FALLBACK`, `RECORDED_RESIDENT_GRAPH`, `RECORDED_RESIDENT_FALLBACK` | constants | `recorded::entry(slot).cpu.graph`, `.cpu.fallback`, `.resident.graph`, `.resident.fallback` |
| The dashboard's models | 16 to 215 | 16 to 335: sixteen graphs of twenty models, place `s`'s from slot `8 + 2s` |

**Texts.** The name, the PID and the state are three texts. The state is `🔴 Recording since 14:36 UTC` (hours and minutes), `Stopped 14:49:30 UTC` or `Ended 14:46:12 UTC`. The row's accessible name has all three: `rdash-t-1, PID 41, ended 14:02:07 UTC`. A line is labelled `CPU` or `Resident`, not with the process's name; whose it is, is in the graph's label, `CPU of rdash-t-1, PID 41`, and its table's, `CPU of rdash-t-1, PID 41: samples, times in UTC`. The graph's sentence is `97.8% of one CPU, average 97%, peak 99%, every 1 s`, or for one that is over `average 58%, peak 92%, ended 14:46:12 UTC`. No item follows the last sample of a recording that is over: neither `unavailable` nor `paused` in a graph, a readout or a table. A gap inside one is as before.

(Added 2027-01-02, after the fifth review; no node number changed.) The time axis's right end (592 and 596) reads `now` only while the last thing read of some recording is a sample, and otherwise the time of the last sample: also during an outage, in a pause, and after Start Recording until the first sample of it where nothing else is being recorded. A recorded thread is `TID 1234567 of PID 1234560` in a graph's label, whole. A reading right of a line's last value is `no sample` in these graphs, also where the line ends in a gap. The value of the top line (+16, +24) changes in the same commit as the graph's axis, and so do the newest value (+13, +21), average and peak (+14, +22), the state (+7), the row's name (+0) and the axis's words.

(Added 2027-01-02, asked for by the owner.) The caption (281) is the second child of the group over the graphs (277), after its title's line (619) and before the two graphs; it was the last. Where Start Recording is off it says the reason in the words of the button's help: with four held `4 of 4 recordings in use. Remove one on the Recorded page to record this process.`, which the status bar (312) says too after a choice in a menu. With four held the tab's label (264) is `Recorded 4 of 4`, and `Recorded 3` with three: a predicate for `Recorded 4` has to change, and so have A14, A15 and A16 of the checklist where they name the tab and the reason. Item 8 of the checklist is read in a window at least 630 points high, or after scrolling the inspector.

**`client-macos/Tests/SRUITests/ProcessExplorerDashboardGateTests.swift`** (lines of `1402a51f`)

1. Lines 574 and 706: `recordedNodes` is the three ranges 577...597, 619...628 and 629...736. Line 711: `dashboardModels` 16...335. Without them most of the page's traffic is not counted.
2. Lines 609 to 614: compare with `RECORDED_NOTE`, `HISTORY_HEADER`, `MV_RECORDED`, `ENTRY_BASE` and `NODES_PER_ENTRY`; `LAST_NODE` is no number in the source. In line 614 take 646, 654, 621 and 622.
3. Lines 635 to 641: the four graph constants are gone: compare the offsets 17, 18, 25 and 26 in a row with `recorded::entry` and `cell_ids`. `ENTRY_BASE` is 629, `NODES_PER_ENTRY` 27.
4. Lines 1111 and 1123 to 1127: `entryBase` 629, `nodesPerEntry` 27; the words of an entry are +5, +6 and +7, its buttons +8 and +9. `Entry.state` has to be joined from +6 and +7, or the type gets the PID by itself.
5. Lines 1214 to 1216 and every use of `recordedCPUGraph` and `recordedResidentGraph` (1176 to 1183, 1541, 1981, 1999, 2013, 2408, 2442, 2517): the graphs of the place the worker's row is in. Find the place by name and PID first; a worker recorded first is in place 0. For E2(e) require the two of that place; for E4(f) all eight have to be without a line.
6. Lines 2408, 2409 and 2442 to 2451: the series is `CPU` in that graph, not the worker's name; pass `CPU` as `recorded`. That no other process's line is in the graph is now a property of the graph: compare its label with the name and PID instead.

**`DashboardGatePredicates.swift`, `DashboardGatePredicatesTests.swift`**

7. Line 294 on, `isRecording`, `hasEnded`, `goOn`: `· running` becomes `🔴 Recording since HH:MM UTC`, `· ended HH:MM:SS UTC` becomes `Ended HH:MM:SS UTC`, `· stopped …` becomes `Stopped …`; the PID is `PID 41` by itself. The entries of lines 397 to 440 of the tests likewise, and 585 and 588 in lines 389 to 391 become 646 and 654.

**`apps/srtop/rdash/CHECKLIST.md`**

8. A13, expected: "One row: the worker's name, its PID and `Ended … UTC`, with one button, Remove. Beside them two graphs, CPU and resident memory, whose lines stop where the worker ended, with nothing after them; over each its average and peak (of memory the peak), and no present value. Under the rows one time axis. Nothing on the page acts on a process."
9. A14 stands. Add: "Open Recorded: four rows, the newest last; all four share the page's height, and only the rows scroll if the window is low."
10. A15 stands.
11. A16, expected: "After Stop the row says `Stopped … UTC`, its present values are gone, its button is Remove (dimmed for a moment), and no other row has moved. After Remove the row with its graphs is gone, the rows below come up, and the tab says `Recorded 3`. The other recordings go on."
12. A25: "its lines have no break" stands; they are the worker's own two graphs. A28: at 760 points and the least height the headings and the time axis stay while the rows scroll.
13. B4: "The row says that it ended and when." Each graph is announced with the process's name and PID. After Stop or Remove by the keyboard the focus is on that row's Remove, or on the next row's button, once it is enabled.
14. C5: "The row says `Ended … UTC`. Its two tables still have the worker's rows, at most the newest 60; the last is its last sample." No row reads `unavailable` at the end. C10 stands; the tables are in the worker's row.

**`apps/srtop/rdash/README.md`**, E2(d) and E4(e): "its line in both of the page's graphs" becomes "its line in both graphs of its row"; "both graphs keep the worker's line" stands.
