# R-Dashboard keyboard and VoiceOver checklist (PX-073-G02)

About 30 minutes, by a person, on this Mac. It is the keyboard-only and VoiceOver runs of
dashboard.md section 11.3's tasks E1-E4 that no automated test can hear or see. The automated
T35 runs of the same tasks are `ProcessExplorerDashboardGateTests`
([README.md](README.md)); the R1 checklist
([../r1/voiceover-keyboard-checklist.md](../r1/voiceover-keyboard-checklist.md)) stays the R1
package's.

The gate stays open until this file comes back filled in. Do not mark an item PASS unless you
saw or heard it yourself.

## Set up

1. AWS credentials for the account (`aws sts get-caller-identity` works) and about 45 minutes
   of two `c7i.xlarge` boxes (well under $1).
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
| 1 | In the Connections window, Add Connection: Host `srtop-devbox`, Remote User `srui`, Return. Open the entry. | The Process Explorer window shows, from the top: the meter line (the Graphs button, then CPU, Memory, Swap, Load, Uptime, Processes), four graph cards (CPU, Memory, Disk, Network), the tabs Processes, Disks, Network (and Commands, see below) with live rows and the inspector to the right of the table, and the status bar (row count on the left, "Sampled … UTC · every 1 s · …" on the right). The titlebar line reads "srui@… · session …". | | |
| 2 | Keyboard: in the session Terminal type `busy` and Enter. In the window press Command-4 (Sort by CPU), then Command-L, then Up Arrow until the first row. | Within about 3 s the worker `rdash-b-…` is the first row. The inspector, beside the table, names its PID and start time. Three keys or fewer after `busy`. | | |
| 3 | VO: with the first row selected, move the VoiceOver cursor to the inspector lines and to the CPU card. | VoiceOver reads "Selected process: PID … · rdash-b-…", the state and start time, and the CPU card as a group named "CPU" inside the group "Graphs", whose graph speaks a sentence with the percentage, "every 1 s" and a time in UTC. | | |
| 4 | Keyboard: Option-Command-F, type `rdash`. | Each letter shows at once. The status bar then reads "… of … processes · … · filter "rdash"". Only the worker rows are listed. | | |
| 5 | Terminal: `trend`. Keyboard: Command-L, select the `rdash-t-…` row with the arrow keys. Wait one minute. | Under History the caption reads "Recording since … UTC · kept 15 min". The CPU graph alternates between about 100% and about 0% every 10 s; the Resident memory graph under it is on the same time axis. | | |
| 6 | VO: read the two History graphs and the CPU card's graph. Then interact with (VO-Shift-Down) a History graph's fallback table, if VoiceOver offers it, and read a few rows. | VoiceOver reads the History group's help (the recording, its start in UTC and what is kept) and each graph's sentence (CPU and resident memory, "sampled … UTC", "recorded since … UTC"). Rows, if offered, read a series, a time and a value, never "0%" during a busy phase. | | |
| 7 | Keyboard: Option-Command-P (Pause view), wait 3 s, Option-Command-P again. | While paused the status bar's right side starts with "Paused" and the CPU card's graph says "paused". After Resume the graph shows a break, and its fallback has a row "paused 3s". No dip to zero. | | |
| 8 | Wait for the trend worker to end (about 3 minutes after `trend`). | The History graphs still show its history and say "exited: read-only, no action applies to it". Note whether the Prepare button in the inspector looks enabled (the automated run found it enabled; the server refuses it). | | |
| 9 | Keyboard: with Keyboard navigation on, Tab to the tab strip and press Right Arrow to Disks (or click it). Option-Command-I, Down Arrow to `nvme0n1`. Then the Network tab, Option-Command-N, Down Arrow to the box's interface (`enp39s0` or `ens5`). | The inspector beside each table names the selected device: its kind and whether the host total adds it, its identity, its totals and what its rates were measured over, and under Activity its two series (read and written, or received and sent), recorded from when it was selected. The line under the tab strip counts the devices read and added to the host total. | | |
| 10 | Terminal: `disk`, then when it says done, `net`. VO: read the Disk and Network cards during each. | The Disk card's Written figure rises to about 20 MiB/s, the Network card's In figure to about 10 MiB/s. Each graph's sentence names its unit, "host", "every 1 s" and a time in UTC, and no process. | | |
| 11 | Press the Graphs button at the left of the meter line (Tab to it, Space), then again. VO: listen to the meter line while the graphs are hidden. | One press hides all four cards and the table takes their place; the meter line now also says "Disk … read · … written" and "Network … in · … out"; the selection and the table's scroll position do not move. The second press brings the cards back. VoiceOver names the line "Host summary" and the button "Show graphs" or "Hide graphs". | | |
| 12 | Select a worker row (Terminal: `busy` first if none is listed). Terminal: `cut`. | Within about 1 s the subtitle reads "disconnected — showing data from revision N (stale)", and VoiceOver announces it. Values stay. | | |
| 13 | While it is disconnected, press Down Arrow in the table; Tab to Prepare in the inspector and press Space. | The highlight does not move. Note whether Prepare looks enabled (the automated run found it enabled; pressing it sends nothing). | | |
| 14 | After 10 s press Connect on the entry in the Connections window. | "connecting — …", then the subtitle clears within about 3 s. The selection, the filter text, the shown tab and the scroll position are as before. | | |
| 15 | Terminal: `replace`. Then press Connect on the entry. | A "Session Replaced" alert names the new session; VoiceOver reads it. The titlebar line shows the new session. The History caption names a new recording start. No earlier "Prepared" intent is shown. | | |
| 16 | Resize the window to about 760 by 560 points, with the graphs shown. | The table still shows at least ten rows; the cards shrink to their current figures; the meter line wraps to a second line and nothing is cut off at the window's right edge. Note anything you need for E1-E4 that cannot be reached. | | |
| 17 | Numeric fallback with VoiceOver (PX-073-G05). In the session Terminal type `fallback`: the client quits and opens again as `srui-client --decline-profile io.github.aizlabs.srui.metrics/1`. Open the `srtop-devbox` entry. Terminal: `busy`. VO: move to the CPU card, interact with (VO-Shift-Down) its table and read a few rows; then select the `rdash-b-…` row and read the two tables under History. | Every card and both History groups show a table (Series, Time, Value) instead of a graph, and no graph is drawn anywhere. VoiceOver reads each table's name ("CPU history samples, times in UTC" and so on) and its rows as a series, a time and a value with its unit, never "0%" while the worker is busy. The History tables list the selected process's CPU and its resident memory. | | |
| 18 | VO: with one card left in the band (Commands tab: Hide CPU panel, Hide Memory and swap panel, Hide Disk panel; then Restore default panels), listen to the band's name. | The band is "Graphs" holding the one card "Network": no group is named like the only group it holds (run 2, item 11). | | |
| 19 | Quit the client with Command-Q. In the session Terminal press Enter. | The client quits. The script removes the alias and reports both boxes down and nothing left tagged. | | |

The **Commands** tab is temporary (PX-073-G16): it holds the commands the approved window has no
place for yet (sampling and the interval, Live/History, scope, sort, columns, meters, panels,
saved views, tags, the checkboxes, the action Cancel), each with the shortcut it always had, until
PX-073-G14 moves them to the toolbar and the menus. Their shortcuts work only while the Commands tab is shown (the client refuses the shortcut of a control on a page that is not shown).

## Send back

- This file, filled in.
- `sw_vers -productVersion` and `git rev-parse HEAD`.
- Optional: a screenshot of the window after item 10, item 11 and item 12, window only.

Tester: ______  Date: ______  macOS: ______  Revision: ______
