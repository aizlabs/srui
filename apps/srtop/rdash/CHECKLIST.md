# R-Dashboard keyboard and VoiceOver checklist (PX-073-G02, PX-073-G06)

About 30 minutes, by a person, on this Mac. It is the keyboard-only and VoiceOver runs of
dashboard.md section 11.3's tasks E1-E4 that no automated test can hear or see. The automated
T35 runs of the same tasks are `ProcessExplorerDashboardGateTests`
([README.md](README.md)); the R1 checklist
([../r1/voiceover-keyboard-checklist.md](../r1/voiceover-keyboard-checklist.md)) stays the R1
package's.

The gate stays open until this file comes back filled in. Do not mark an item PASS unless you
saw or heard it yourself. Items 8, 13 and 16 expect what the PX-073-G06 prerequisites changed:
Prepare is not enabled for an exited process (PX-031-G01) or while the window is stale
(PX-022-G03), and pane content wraps or scrolls instead of being cut off (PX-070-G03).

## Set up

1. AWS credentials for the account (`aws sts get-caller-identity` works) and about 45 minutes
   of two `c7i.xlarge` boxes (well under $1). Keep this Mac's internet path (VPN on or off) as it
   is for the whole session: the boxes accept SSH only from the public address they saw at launch.
2. From the checkout, run:

   ```sh
   apps/srtop/rdash/checklist-session.sh
   ```

   It first checks that the installed client is this checkout's (one built from `HEAD`, with or
   without local client edits): if none is installed, or it is another revision, it asks
   `[y/N]` before it installs or updates it (a release build of a few minutes; on update the old
   client becomes `previous`), and on no it stops without changing anything and prints the
   command to run. Item 17 needs this checkout's client. Then it starts two cloudboxes (or uses
   running ones), deploys the dashboard srtop, starts the transport relay, asks before it adds a marked
   `srtop-devbox` block to `~/.ssh/config` (pointing at the relay, with the box's own key and
   known_hosts), and opens the Connections window. When you press Enter at its prompt, or on any
   error or ^C, it quits the client, removes exactly that block, and takes both boxes down.
3. Keep its Terminal window visible: it is where you type the workload commands below.
4. Turn VoiceOver on with Command-F5 for the items marked VO. Turn it off the same way after.
5. For keyboard-only items, turn on System Settings > Keyboard > Keyboard navigation, so Tab
   reaches buttons, and do not touch the mouse or trackpad.

Record each line as `PASS`, `FAIL` or `N/A`, with a short note for anything that is not PASS.

## Items

| # | Do this | Expect | Result | Note |
|---|---|---|---|---|
| 1 | In the Connections window, Add Connection: Host `srtop-devbox`, Remote User `srui`, Return. Open the entry. | The Process Explorer window shows live rows, the four panels (CPU, Memory and swap, Disk, Network) above the process list, and a titlebar line "srui@… · session …". | | |
| 2 | Keyboard: in the session Terminal type `busy` and Enter. In the window press Command-4 (Sort by CPU), then Command-L, then Up Arrow until the first row. | Within about 3 s the worker `rdash-b-…` is the first row. The inspector names its PID and start time. Three keys or fewer after `busy`. | | |
| 3 | VO: with the first row selected, move the VoiceOver cursor to the inspector lines and to the CPU panel. | VoiceOver reads "Selected process: PID … · rdash-b-…", the state and start time, and the CPU panel as a group named "CPU panel" whose graph speaks a sentence with the percentage, "every 1 s" and a time. | | |
| 4 | Keyboard: Option-Command-F, type `rdash`. | Each letter shows at once. The filter status then reads "rdash" with the rows matched. Only the worker rows are listed. | | |
| 5 | Terminal: `trend`. Keyboard: Command-L, select the `rdash-t-…` row with the arrow keys. Wait one minute. | The inspector's history line says "recorded since …". The drill-down under it alternates between about 100% and about 0% every 10 s. | | |
| 6 | VO: read the drill-down graph and the CPU graph. Then interact with (VO-Shift-Down) the drill-down's fallback table, if VoiceOver offers it, and read a few rows. | VoiceOver reads the drill-down's sentence (CPU and resident memory, "sampled", "recorded since"). Rows, if offered, read a series, a time and a value, never "0%" during a busy phase. | | |
| 7 | Keyboard: Option-Command-P (Pause view), wait 3 s, Option-Command-P again. | While paused the CPU panel says "paused". After Resume the graph shows a break, and its fallback has a row "paused 3s". No dip to zero. | | |
| 8 | Wait for the trend worker to end (about 3 minutes after `trend`). VO: move to the Prepare button. | The drill-down still shows its history and says "exited: read-only, no action applies to it". Prepare is not enabled (dimmed; VoiceOver says "dimmed" or "unavailable"), and its description ends "Unavailable for the selected process: …". | | |
| 9 | Keyboard: Tab (Full Keyboard Access) to "Expand Disk panel" and press Space; the same for "Expand Network panel". Option-Command-I, Down Arrow to `nvme0n1`; Tab to "Show series of disk nvme0n1", Space. Option-Command-N, Down Arrow to the box's interface (`enp39s0` or `ens5`); Tab to "Show series of interface …", Space. | Both panels expand. Each button's label changes to "Hide series of …". The graphs gain the device's two series. | | |
| 10 | Terminal: `disk`, then when it says done, `net`. VO: read the Disk and Network panels during each. | The Disk panel's write figure rises to about 20 MiB/s, the Network panel's receive to about 10 MiB/s. Each sentence names its unit, "host", "every 1 s" and a time, and no process. | | |
| 11 | VO: with one panel left in the Disk and network row (hide Memory and swap with its Hide button, then Restore default panels), listen to the row's name. | Judge the wording PX-073-G04 left open: a row named "Network panel" holding the panel "Network panel". Note what VoiceOver said and whether it is acceptable. | | |
| 12 | Select a worker row (Terminal: `busy` first if none is listed). Terminal: `cut`. | Within about 1 s the subtitle reads "disconnected — showing data from revision N (stale)", and VoiceOver announces it. Values stay. | | |
| 13 | While it is disconnected, press Down Arrow in the table; Tab toward Prepare and press Space if it takes focus. | The highlight does not move. Prepare and the other buttons are not enabled while the subtitle says stale (Tab may skip them); nothing is prepared after the reconnect. | | |
| 14 | After 10 s press Connect on the entry in the Connections window. | "connecting — …", then the subtitle clears within about 3 s. The selection, the filter text and the scroll position are as before. | | |
| 15 | Terminal: `replace`. Then press Connect on the entry. | A "Session Replaced" alert names the new session; VoiceOver reads it. The titlebar line shows the new session. The history line names a new recording. No earlier "Prepared" intent is shown. | | |
| 16 | Resize the window to about 760 by 560 points. Drag the divider between the panels and the list up and down. Read the inspector's history line, the filter status and the sampling line. | The process list never collapses below a few rows. Nothing you need for E1-E4 is cut off at a pane's right edge: long lines wrap at the pane's width, and a table or graph wider than the pane scrolls sideways. Note anything that is cut off. | | |
| 17 | Numeric fallback with VoiceOver (PX-073-G05). In the session Terminal type `fallback`: the client quits and opens again as `srui-client --decline-profile io.github.aizlabs.srui.metrics/1`. Open the `srtop-devbox` entry. Terminal: `busy`. VO: move to the CPU panel, interact with (VO-Shift-Down) its table and read a few rows; then select the `rdash-b-…` row and read the drill-down's table under the history line. | Every panel shows a table (Series, Time, Value) instead of a graph, and no graph is drawn anywhere. VoiceOver reads each table's name ("CPU history samples" and so on) and its rows as a series, a time and a value with its unit, never "0%" while the worker is busy. The drill-down's table lists the selected process's CPU and resident memory. | | |
| 18 | Quit the client with Command-Q. In the session Terminal press Enter. | The client quits. The script removes the alias and reports both boxes down and nothing left tagged. | | |

## Send back

- This file, filled in.
- `sw_vers -productVersion` and `git rev-parse HEAD`.
- Optional: a screenshot of the window after item 10 and after item 12, window only.

Tester: ______  Date: ______  macOS: ______  Revision: ______
