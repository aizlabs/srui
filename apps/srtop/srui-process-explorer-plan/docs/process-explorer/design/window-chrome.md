# Process Explorer window: native chrome and visual design (PX-073-G13)

Status: specification, approved by the person on 2026-12-30. It supersedes `dashboard.md` section 4's composition for the session window (the two-pane panel/process layout and its in-content layout controls); `dashboard.md`'s panel contents, rules, budgets and evaluation protocol (sections 5 to 11) stay in force unless a row below says otherwise.

Amended 2027-01-01 (PX-073-G20): the owner examined the built window, found History and Follow confusing and approved section 12, which replaces them here with recordings the user starts and the page Recorded. The rows below that it changes say so.

Sources: SRUI design v0.6 §§7.2, 7.3, 22, 23; `dashboard.md`; PX-073-G06 checklist runs 1 and 2 (`../evidence/PX-073-G06/`); Apple's Human Interface Guidelines for windows, toolbars, menus, disclosure controls and sheets.

## 1. Why

The person's verdict on the dashboard after checklist run 2: it looks bad. The cause is structural. `Menu` and `Toolbar` are deferred and unrendered (§7.3), and so are `Dialog`, `ChoiceGroup`, `Select` and `Tabs`, so every command the shell offers is a `Button` in the content and every explanation is visible text.

Inventory of the dashboard window, generated from its accessibility tree during run 2 (1728 by 1084 points, all panels shown, one process selected):

| Kind | Count | Notes |
| --- | --- | --- |
| Buttons in the content | 77 | 49 show/hide/move for meters, panels and columns; 4 compact/expand; 5 saved views; 4 sort; 5 find and scope; 3 sampling; 3 tags; 2 process action; 2 Live/History |
| Checkboxes | 4 | Follow selected process, Show process tree, Show user threads, Show kernel threads |
| Text fields | 7 | Refresh interval, Filter processes, User, PID set, Find processes, PID to find, View name |
| Visible text lines | 155 | 11 are explanations longer than 120 characters |
| Tables | 3 | processes, block devices, network interfaces |

58 of the 77 buttons are configuration. Section 6 maps every one of them.

## 2. Process followed

Each step was shown to the person before the next.

1. **Inventory** (above), generated, not hand-counted.
2. **Tasks and information architecture** (section 3).
3. **Low-fidelity wireframes**: three layouts at 1728 by 1084 and 760 by 560. A, table first (Activity Monitor's pattern). B, overview sidebar (closest to today). C, graphs on top with tabbed tables (btop's pattern). The person chose **C** and added one requirement: "one should be able to collapse all those graphs with a click".
4. **High-fidelity mocks** of C, light and dark, with the keyboard and VoiceOver order. The person asked whether the collapse control is obvious and standard; a toolbar toggle was added beside the disclosure button. The person then approved ("ok i approve go on").
5. **Walkthrough** of E1 to E4 on the mocks (section 8).

The sheets are committed beside this file in `window-chrome/`, each as a self-contained HTML page and a PNG render of it:

| Sheet | Files (`.html`, `.png`) |
| --- | --- |
| Wireframes A, B, C at both sizes | `wireframe-{a,b,c}-1728x1084`, `wireframe-{a,b,c}-760x560` |
| Menus, context menus and dialogs (wireframe) | `wireframe-menus` |
| C, light, graphs shown | `mock-c-light` |
| C, light, graphs collapsed | `mock-c-light-collapsed` |
| C, dark, graphs shown | `mock-c-dark` |
| C, light, Disks tab | `mock-c-disks` |
| C, light, filter bar open and a search running | `mock-c-find-filter-bar` |
| C, keyboard and VoiceOver order | `mock-c-keyboard-voiceover-order` |
| C at 760 by 560, light | `mock-c-760x560-light` |
| C at 760 by 560, dark, graphs collapsed | `mock-c-760x560-dark-collapsed` |
| Recording a process, and the page Recorded (wireframe, approved 2027-01-01; section 12) | `wireframe-recording` |

Values in the mocks are illustrative. Toolbar icons are placeholders for system symbols. The Find field in the tab strip and the filter bar were drawn after the approval, to place the five fields the approved sheets left out; they follow the same components. The Find field is always shown, not revealed by ⌘F, because a shortcut can only focus a field that is visible (§22.5) and the server cannot move focus.

![Option C, light, graphs shown](window-chrome/mock-c-light.png)

## 3. Tasks and information architecture

The tasks are `dashboard.md`'s workflows W1 to W4 and its evaluation tasks E1 to E4.

| Task | Needs on screen without a click | One click or key away | Configuration (menu or dialog) |
| --- | --- | --- | --- |
| W1 host at a glance | meter line, four graphs with current figures | hide the graphs | which meters and graphs, their order |
| W2 / E1 find a busy process | process table sorted by CPU, filter field, inspector | find bar, scope (my processes, all users), tree, tags | columns, sort key, threads |
| W3 / E2 inspect a trend | CPU graph, the selected process's graphs in the inspector | Pause; Start Recording, and the page Recorded to compare up to four processes (section 12) | update interval |
| E3 disk and network activity | Disk and Network graphs with read/written and in/out figures | Disks tab, Network tab, a device's series in the inspector | — |
| W4 / E4 recover after disconnect | window subtitle (client-owned), status bar sample time | — | — |

Rules that follow:

- **Data, status and labels are the only visible text.** An explanation is the control's or group's `accessible_description` (VoiceOver help, tooltip) and the body of its About dialog; it is never a visible paragraph.
- **A command used in a task is a toolbar item and a menu item.** A command that configures the window is a menu item or a dialog control, never a content button.
- **Every command is in the menu bar**, so it has a keyboard route and a VoiceOver route whether or not it is in the toolbar.
- **The content area keeps only controls that act on what is beside them**: the Graphs disclosure button, an info button per graph card, the tab strip with its Find field, the filter bar's fields, the inspector's Start Recording, Tag and Terminate… buttons, and Stop or Remove beside each recording on the page Recorded (section 12).

## 4. The window (option C)

Top to bottom. Heights are the mocks' values at the default size and are targets for PX-073-G15, not wire values: the server sends no geometry.

| Region | Height | Contents | Standard nodes |
| --- | --- | --- | --- |
| Toolbar | system (52) | section 5.1; the title is the application's, the subtitle is PX-022-G01's and PX-095's client-owned text | `Toolbar` with `Button`, `Toggle`, `ChoiceGroup`, `Select`, `TextInput` (search role) |
| Meter line | 34 | Graphs disclosure button, then one compact meter per shown meter: label, value, and a small bar for CPU, memory and configured swap | `Row` of `Button`, `Text`, `Progress` |
| Graph band | 208 | up to four cards (CPU, Memory, Disk, Network): name, current figures, graph, time-axis ends, info button. Collapsed as one unit | `Row` (labelled group) of labelled groups; `Text`, the PX-073 graph node, `Button` |
| Tab strip | 40 | Processes, Disks, Network, Recorded (section 12). At its right end on Processes: the match count, the Find field, Previous and Next, and the filter-bar toggle. On Disks and Network: one status line for the table | `Tabs`; `Row` of `Text`, `TextInput`, `Button`, `Toggle` |
| Filter bar | 40, hidden by default | Go to PID with its Go button; User; PIDs; Done | `Row` of `TextInput`, `Button` |
| Table and inspector | rest | the tab's table on the left, the inspector on the right (340 wide, resizable, can be hidden). The process table opens sorted by CPU, descending (PX-073-G17) | `Split` of `Table` or `Tree`, and `Scroll` of `Column` |
| Status bar | 24 | left: row count, selection, filter summary; right: last sample time, interval, source | `Row` of `Text` (status role) |

**Graphs collapsed.** The graph band has `visibility` `collapsed`. The meter line then also carries the disk rates (read, written) and the network rates (in, out), so no current figure is lost. Three controls do this and stay in step: the toolbar's Graphs toggle, the meter line's Graphs disclosure button, and View › Hide Graphs / Show Graphs. The state belongs to the saved view. The change must not recreate the window or move the table's scroll position, selection or keyboard focus (PX-073-G11, PX-073-G12).

**Tabs.** Processes shows the process table (or the tree, when View › As Process Tree is on) and the process inspector. Disks shows the block-device table and, for the selected device, its identity, totals and read/written series in the inspector. Network does the same for interfaces. Recorded (amended 2027-01-01, section 12) shows the processes the user recorded; it is always there, with the number of recordings held in its title, where History had a tab only while it was chosen. The device and interface tables keep their current columns except `Rate baseline` and `Identity`, which move to the inspector and the tab strip's status line. `dashboard.md` E3(e) is read as: selecting a device and showing its series changes structure exactly once.

**Inspector (Processes).** Name and state; Tag and Terminate…, right under them since PX-073-G20 (at the end of the pane they were cut in half by its edge in a window 800 points high), with one line under them that says what became of the last request (PX-073-G21); the exited-process line; owner, parent, start time, CPU, resident memory, tags; the command line and executable (the existing selectable text, ⌘I); History, since 2027-01-01 the title "Last 15 minutes" with the button Start Recording or Stop Recording (section 12). History is two graphs on one time axis, CPU and resident memory, each with its own value axis; today's single graph with a percent axis and a byte axis is not kept, because two value axes on one plot invite reading a crossing that means nothing. (Amended 2027-01-01 after the owner's review of the window, PX-073-G19: the CPU graph's axis is a share of one CPU, from 0 to 100% and for a process that used more to the next doubling that holds its shown samples; it was scaled to the process's own largest value, so a process at 0.4% filled it. The memory graph stays scaled from zero to its data.) The exited-process state keeps today's wording as one status line under the name.

**Small window (760 by 560).** The toolbar keeps Pause, Refresh, the Graphs toggle and the filter field; AppKit's overflow menu holds the rest. The meter line shows CPU, memory, load and process count. Graph cards shrink to name, one figure and a sparkline. The inspector is hidden until asked for.

**Times.** Every time on screen and in accessibility text is in one zone and names it (UTC, the server clock), including graph axis ends and VoiceOver's sample times. Run 2 found UTC in the text and unlabelled local time in the graphs' accessibility values. Amended 2027-01-01 after the owner's review of the window (PX-073-G19): the readout beside the pointer, which is the client's own, states the sample's time on this Mac's clock, named as local, with the UTC time beside it; where a row of it has a time of its own (a gap's start, a series read at another moment) that is in UTC and says so.

**Scales.** (Added 2027-01-01 after the owner's review, PX-073-G19.) Every graph of the window states the value of its top line with its unit, small, on that line at the left: the four cards, the selected process's two graphs, the Recorded page's two and the device graphs alike. CPU is a share of all logical CPUs, Memory of the host's total, a process's CPU of one CPU; Disk, Network, a device's rates and a process's memory have no natural maximum and are scaled from zero to what they show, in steps that are round in their unit and not below 1 KiB or 1 KiB/s, so that noise does not look like load. A process's CPU scale is that of the samples its graph still keeps, whatever the history holds.

**Card widths.** (Added 2027-01-01, PX-073-G19.) Each card states a preferred width (CPU 170, Memory 200, Disk and Network 150 points, the room of a usual headline) and the cards share the line from there. A width taken from the words changed by a few points with every sample, and moved every card after it.

## 5. Commands

Existing shortcuts are kept (`apps/srtop/README.md`, "Keyboard"): ⌥⌘P, ⌘R, ⌥⌘F, ⌥⌘U, ⌘F, ⌘G, ⇧⌘G, ⌘1 to ⌘4, ⌥⌘R, ⌘T, ⇧⌘T, ⇧⌘D, ⌘L, ⌘I, ⌥⌘I, ⌥⌘N. This design adds none, and ⇧⌘F went with Follow (section 12). A shortcut moves with its command to the menu item, which shows it.

### 5.1 Toolbar, left to right

| Item | Control | State and behaviour |
| --- | --- | --- |
| Pause | `Button`, icon | label and icon become Resume while paused; ⌥⌘P |
| Refresh | `Button`, icon | disabled while paused; ⌘R |
| My processes, All users | `ChoiceGroup`, two segments | what today's Only my processes and All visible users buttons do; ⌥⌘U selects All users |
| (flexible space) | | |
| Tag | `Button`, icon | tag or untag the selection; disabled without one; ⇧⌘T |
| Terminate… | `Button`, icon | opens the Terminate sheet; disabled when no action applies, with the reason as its help |
| Saved view | `Select` | the saved views; the active one is selected |
| Graphs | `Toggle`, icon | on while the graph band is shown |
| Inspector | `Toggle`, icon | on while the inspector is shown |
| Filter | `TextInput`, search role | today's Filter processes field; ⌥⌘F |

Every icon item has a text label, used as its tooltip and accessibility label and shown by AppKit in the overflow menu and in "Icon and Text" mode. While the session is stale every item is disabled (PX-022-G02's rule, applied to the toolbar).

### 5.2 Menu bar

The application, File, Edit, Window and Help menus are the client's own. The server publishes two menus.

**View**

| Item | Kind | Notes |
| --- | --- | --- |
| Pause Updates / Resume Updates | command | ⌥⌘P |
| Refresh Now | command | ⌘R |
| Update Interval › 250 ms, 500 ms, 1 s, 2 s, 5 s, 10 s, 30 s, 60 s, Other… | one checked | Other… opens a dialog with today's Refresh interval field (50 to 300000 ms) and its server-side refusal text |
| My Processes Only, All Users | one checked | ⌥⌘U on All Users |
| As Process Tree | checked while on | ⌘T |
| Show User Threads, Show Kernel Threads | checked while on | |
| Sort By › PID, Name, Resident, CPU | one checked, with its direction in the title | ⌘1 to ⌘4; choosing the checked item reverses the order |
| Columns › one item per column, Restore Default Columns | checked while shown | ⌥⌘R on Restore |
| Meters › one item per meter, Hide All Meters, Restore Default Meters | checked while shown | |
| Graphs › CPU, Memory, Disk, Network, Restore Default Graphs | checked while shown | which cards the band holds |
| Hide Graphs / Show Graphs | command | the whole band |
| Hide Inspector / Show Inspector | command | |
| Customize Layout… | command | dialog, section 5.4 |
| Show Disks, Show Network, Show Recorded | command | the page (⌥⌘I, ⌥⌘N; Show Recorded has no shortcut; section 12) |
| Saved Views › one item per view, Save as New View…, Rename Active View…, Delete Active View, Restore Default Views | one checked | the two … items open a dialog with the View name field |

**Process**

| Item | Notes |
| --- | --- |
| Find | ⌘F is the Find field's own shortcut and focuses it; the menu shows it for discovery |
| Find Next, Find Previous | ⌘G, ⇧⌘G; disabled with no match |
| Show Filter Bar / Hide Filter Bar | the same as the tab strip's toggle; Go to PID (with its Go button), User and PIDs are in the bar |
| Filter… | ⌥⌘F; focuses the toolbar's filter field |
| Focus Process Table, Focus Command Line, Focus Disk Table, Focus Interface Table | ⌘L, ⌘I, ⌥⌘I, ⌥⌘N; the two table items also select their tab |
| Start Recording / Stop Recording | the one that applies to the selected process (section 12) |
| Tag or Untag Selected, Tag Selected and Descendants, Clear All Tags | ⇧⌘T, ⇧⌘D |
| Terminate… | opens the Terminate sheet |

### 5.3 Context menu

On a process row: Start Recording or Stop Recording (section 12), Tag or Untag, Tag with Descendants, Terminate…. It is the same commands as the Process menu, attached to the table node; in neither are they disabled for the sake of the selected process (section 12, R9).

### 5.4 Dialogs

All are window sheets (`Dialog`), dismissed by Escape and by their Cancel or Done button (Customize Layout's Done holds `escape`: its changes apply at once).

| Dialog | Contents |
| --- | --- |
| Customize Layout… | a three-way choice (Meters, Graphs, Columns); the chosen list with one row per item: a checkbox (shown), the name, and for meters a Bar or Text choice; Move Up and Move Down act on the selected row; Restore Defaults; Done |
| Terminate… | one question, asked as the sheet opens (PX-073-G21, decision D9): `Terminate rdash-busy (PID 4410)?`; one line naming the owner and saying that Terminate asks the process to quit; Cancel (Escape) and Terminate, which is marked destructive and has no key. A dry run adds one line that this is a test. A process that cannot be terminated: the reason in one sentence and Close. An expired question: that nothing was sent, Cancel, and at the row's other end Ask Again (Return), so that a double-click on it never lands on the Terminate that follows. Terminate closes the sheet; a refusal stays in it. A click on the sheet counts for the question it was made on, and the question goes with its sheet |
| Save as New View…, Rename Active View… | the View name field with its existing limits; Cancel and Save |
| Update Interval › Other… | the interval field; Cancel and Apply |
| About the <panel> figures | the panel's explanation paragraphs, which today are visible text; Done |

## 6. Where everything goes

### 6.1 The 77 buttons

"Route" is where the command lives; every row also has its menu route, so all are reachable by keyboard through the menu bar and by VoiceOver.

| # | Today's button | Kind | New place | Shortcut |
| --- | --- | --- | --- | --- |
| 1 | Pause view | sampling | Toolbar: Pause (becomes Resume while paused); View › Pause Updates | ⌥⌘P |
| 2 | Refresh now | sampling | Toolbar: Refresh; View › Refresh Now | ⌘R |
| 3 | Apply interval | sampling | View › Update Interval › a preset, or Other… (dialog with the number field) |  |
| 4 | Hide CPU meter | layout | View › Meters › CPU (checked while shown) |  |
| 5 | Move CPU meter earlier | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 6 | Move CPU meter later | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 7 | Show CPU meter as text | layout | Customize Layout… › Meters: the row's Bar or Text choice |  |
| 8 | Hide Memory meter | layout | View › Meters › Memory (checked while shown) |  |
| 9 | Move Memory meter earlier | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 10 | Move Memory meter later | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 11 | Show Memory meter as text | layout | Customize Layout… › Meters: the row's Bar or Text choice |  |
| 12 | Hide Swap meter | layout | View › Meters › Swap (checked while shown) |  |
| 13 | Move Swap meter earlier | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 14 | Move Swap meter later | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 15 | Show Swap meter as text | layout | Customize Layout… › Meters: the row's Bar or Text choice |  |
| 16 | Hide Load meter | layout | View › Meters › Load (checked while shown) |  |
| 17 | Move Load meter earlier | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 18 | Move Load meter later | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 19 | Hide Uptime meter | layout | View › Meters › Uptime (checked while shown) |  |
| 20 | Move Uptime meter earlier | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 21 | Move Uptime meter later | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 22 | Hide Processes meter | layout | View › Meters › Processes (checked while shown) |  |
| 23 | Move Processes meter earlier | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 24 | Move Processes meter later | layout | Customize Layout… › Meters: Move Up, Move Down, or drag |  |
| 25 | Hide meters | layout | View › Meters › Hide All Meters |  |
| 26 | Restore default meters | layout | View › Meters › Restore Default Meters |  |
| 27 | Hide CPU panel | layout | View › Graphs › CPU (checked while shown) |  |
| 28 | Move CPU panel earlier | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 29 | Move CPU panel later | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 30 | Hide Memory and swap panel | layout | View › Graphs › Memory and swap (checked while shown) |  |
| 31 | Move Memory and swap panel earlier | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 32 | Move Memory and swap panel later | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 33 | Hide Disk panel | layout | View › Graphs › Disk (checked while shown) |  |
| 34 | Move Disk panel earlier | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 35 | Move Disk panel later | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 36 | Hide Network panel | layout | View › Graphs › Network (checked while shown) |  |
| 37 | Move Network panel earlier | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 38 | Move Network panel later | layout | Customize Layout… › Graphs: Move Up, Move Down, or drag |  |
| 39 | Restore default panels | layout | View › Graphs › Restore Default Graphs |  |
| 40 | Compact CPU panel | panel size | Removed. One Graphs control shows or hides all four graphs (toolbar toggle, the Graphs button, View › Hide Graphs); the device tables are the Disks and Network tabs |  |
| 41 | Compact Memory and swap panel | panel size | Removed. One Graphs control shows or hides all four graphs (toolbar toggle, the Graphs button, View › Hide Graphs); the device tables are the Disks and Network tabs |  |
| 42 | Expand Disk panel | panel size | Removed. One Graphs control shows or hides all four graphs (toolbar toggle, the Graphs button, View › Hide Graphs); the device tables are the Disks and Network tabs |  |
| 43 | Expand Network panel | panel size | Removed. One Graphs control shows or hides all four graphs (toolbar toggle, the Graphs button, View › Hide Graphs); the device tables are the Disks and Network tabs |  |
| 44 | Only my processes | find / scope | Toolbar: My processes segment; View › My Processes Only |  |
| 45 | All visible users | find / scope | Toolbar: All users segment; View › All Users | ⌥⌘U |
| 46 | Previous match | find / scope | Tab strip: Previous, beside the Find field; Process › Find Previous | ⇧⌘G |
| 47 | Next match | find / scope | Tab strip: Next, beside the Find field; Process › Find Next | ⌘G |
| 48 | Go to PID | find / scope | Filter bar: the Go button beside the Go to PID field (a field emits only `TEXT_EDIT`, so the command keeps its button) |  |
| 49 | Sort by PID | sort | View › Sort By › PID; the same item again reverses the order | ⌘1 |
| 50 | Sort by Name | sort | View › Sort By › Name; the same item again reverses the order | ⌘2 |
| 51 | Sort by Resident | sort | View › Sort By › Resident; the same item again reverses the order | ⌘3 |
| 52 | Sort by CPU ↓ | sort | View › Sort By › CPU; the same item again reverses the order | ⌘4 |
| 53 | Hide PID column | layout | View › Columns › PID (checked while shown) |  |
| 54 | Move PID column left | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 55 | Move PID column right | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 56 | Hide Name column | layout | View › Columns › Name (checked while shown) |  |
| 57 | Move Name column left | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 58 | Move Name column right | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 59 | Hide Resident column | layout | View › Columns › Resident (checked while shown) |  |
| 60 | Move Resident column left | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 61 | Move Resident column right | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 62 | Hide CPU column | layout | View › Columns › CPU (checked while shown) |  |
| 63 | Move CPU column left | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 64 | Move CPU column right | layout | Customize Layout… › Columns: Move Up, Move Down, or drag |  |
| 65 | Restore default columns | layout | View › Columns › Restore Default Columns | ⌥⌘R |
| 66 | Tag or untag selected | tags | Toolbar: Tag; Process › Tag or Untag Selected; row menu; inspector Tag button | ⇧⌘T |
| 67 | Tag selected and descendants | tags | Process › Tag Selected and Descendants; row menu | ⇧⌘D |
| 68 | Clear tags | tags | Process › Clear All Tags |  |
| 69 | View: Default (active) | saved views | Toolbar: saved-view pop-up; View › Saved Views › the view (checked while active) |  |
| 70 | Save as new view | saved views | View › Saved Views › Save as New View… (dialog with the name field) |  |
| 71 | Rename active view | saved views | View › Saved Views › Rename Active View… (dialog with the name field) |  |
| 72 | Delete active view | saved views | View › Saved Views › Delete Active View |  |
| 73 | Restore default views | saved views | View › Saved Views › Restore Default Views |  |
| 74 | Prepare dry run: terminate selected | process action | Toolbar: Terminate…; Process › Terminate…; row menu; inspector button. Each opens the Terminate sheet, which prepares and asks at once (PX-073-G21) |  |
| 75 | Cancel | process action | Terminate sheet: Cancel (Escape) |  |
| 76 | Live | other | Removed 2027-01-01 (section 12): the window is always live |  |
| 77 | History | other | Removed 2027-01-01 (section 12): the page Recorded |  |

The four Compact/Expand buttons were the only commands removed until section 12 (Live, History and the history's stepping and comparison commands). What they offered (a panel's detail) is now always one click away on the Disks and Network tabs, and the Graphs control replaces them for saving space.

### 6.2 Checkboxes and fields

| Today | New place |
| --- | --- |
| Follow selected process | Removed 2027-01-01 (section 12) |
| Show process tree | View › As Process Tree (⌘T) |
| Show user threads, Show kernel threads | View › Show User Threads, View › Show Kernel Threads |
| Filter processes | toolbar filter field (⌥⌘F) |
| Find processes, with Previous match and Next match | tab strip, right end (⌘F, ⌘G, ⇧⌘G) |
| PID to find, with Go to PID | filter bar: the field and its Go button |
| User, PID set | filter bar; while either is set and the bar is hidden, the status bar names the filter |
| Refresh interval (ms), with Apply interval | View › Update Interval, and its Other… dialog |
| View name | the Save as New View… and Rename Active View… dialogs |
| Command line and executable (selectable text) | inspector (⌘I) |

### 6.3 Explanations longer than 120 characters

| Today's visible text | New place |
| --- | --- |
| Memory detail; Host memory; Memory by kind; Swap detail; Huge pages | Memory card: current figures on the card; the rest in About the Memory figures and as the card's help |
| Meters shown · group 1: … | removed; the meter line is the list |
| Disk activity, from the sample …; Host disk total …; Devices: 12 read · … | Disk card figures; the tab strip's status line on the Disks tab; About the Disk figures |
| Network activity of this host's interfaces … | Network card figures; the status line on the Network tab; About the Network figures |
| Selected process: … exited … | one status line under the inspector's name |
| Process history: recording … started …, kept up to 15 min … | one caption under the graphs: `Live: not recorded.` or since when it is recorded (section 12); the rest is the group's help |
| Showing: Live · the process table, inspector … | removed; the status bar says it |
| Last successful sample: … · source: … | status bar, right |

## 7. Keyboard and VoiceOver

Tab order with macOS Keyboard navigation on (`mock-c-keyboard-voiceover-order`): toolbar items left to right; the Graphs disclosure button; the four info buttons (skipped while the band is collapsed); the tab strip (one stop, arrows switch), then the Find field, Previous, Next and the filter-bar toggle; the filter bar's fields, Go and Done when shown; the table (one stop); the inspector's Tag and Terminate…, command line and Start Recording (skipped while hidden). On the page Recorded: after the tab strip each entry's Stop or Remove (section 12). Scroll bars, text and graphs take no stop (run 2, item 9).

VoiceOver order is the same regions in the same order, then the status bar. The meter line is a group named Host summary in which each meter is one phrase. Each graph card is one group whose label is the panel's name and whose value is its current figures; the graph's samples stay reachable inside it as PX-073 built them. No group has the same label as its only child (run 2, item 11). VoiceOver verification with a person is deferred by the person's instruction of 2026-12-30; the accessibility-tree checks in section 10 are not.

## 8. Walkthrough

Actions are counted from the default state at 1728 by 1084, as `dashboard.md` section 11 counts them. "Today" is the shipped dashboard as run 2 drove it.

| Task | Today | New design |
| --- | --- | --- |
| E1 locate a busy process | The worker is the first row. One click selects it. The inspector is below the table in the same scrolling pane, so reading it can need a scroll (run 2, items 4 and 16: the pane was left scrolled past its rows). Filter: ⌥⌘F, type | One click on the first row; the inspector is beside the table and always in view. Filter: ⌥⌘F, type. Within E1(b)'s three actions |
| E2 inspect a trend | Select the worker. The CPU panel is in the left pane and the history is below the inspector in the right pane; each can need its own scroll. Pause is a button at the top of the left pane | Select the worker: the CPU card and both history graphs are in view with no scroll. Pause is the toolbar's first item, or ⌥⌘P |
| E3 disk and network | Scroll the left pane to the Disk panel, press Expand Disk panel, find the device row, press Show series of the device (run 2, item 9: Tab cannot reach that button from the table) | The Disk card already shows read and written. For a device: click Disks, click the row; its series is in the inspector. By keyboard: ⌥⌘I, arrows |
| E4 recover after disconnect | The subtitle names the stale revision; controls stay enabled-looking in places (run 2, item 13: the filter stays enabled, Prepare's help gives no reason) | Same subtitle. Every toolbar item and field is disabled while stale, with the reason as help. After reconnect, focus returns to the control that had it (PX-073-G12; run 2, item 14) |

No task takes more actions than today, and E2 and E3 lose their scrolling.

## 9. What the generic runtime still lacks

Reviewed at `c9db1adb`. "Registry only" means the node type exists in `protocol/registry.yaml` with a §22.4 native mapping in the design, but `ControlFactory.makeHandle` has no case for it and the SDK has no builder.

| The design needs | In this checkout | Owner |
| --- | --- | --- |
| Toolbar with buttons, toggles, a search field | `Toolbar` registry only, tier `deferred` | PX-016-G02 |
| Menu bar menus with checked items, submenus, shortcuts; a context menu on a node | `Menu` registry only, tier `deferred` | PX-016-G02 |
| An icon on a toolbar item | no way to name one | PX-016-G02 decides; the smallest change that lets a `Button` or `Toggle` in a `Toolbar` carry an image resource or a named system symbol |
| Segmented choices (Live/History, scope), also as toolbar items | `ChoiceGroup` registry only | **PX-016-G03** (new) |
| Pop-up choice (saved view), also as a toolbar item | `Select` registry only | **PX-016-G03** |
| Tab strip switching the table | `Tabs` registry only | **PX-016-G03** |
| Sheets (Customize Layout…, Terminate…, names, interval, About) | `Dialog` registry only | **PX-016-G03** |
| A card: a labelled group drawn with a background and rounded border | labelled groups exist for accessibility (PX-073-G04) and draw nothing | PX-073-G15 |
| Alternating row backgrounds, compact row height, right-aligned figures | the table is native; alignment and striping are unset | PX-073-G15 |
| Sorting by clicking a column header; choosing or reordering columns from the header | the `Table` emits only `SELECTION_CHANGED`; a header click reaches no node | not in this track: it needs a new event. Sorting and columns are in the View menu. The header shows the sort key and direction in the column title |
| Split, graphs, shortcuts, client-owned subtitle | present | — |

PX-016-G03 adds no node type and no semantics: the four types and their events are already in the registry. It adds SDK builders, AppKit mappings, conformance vectors and tests, as PX-070-G02 did for `Split`.

## 10. Acceptance checks for the tickets that build this

Checks are on the default state at 1728 by 1084 unless they say otherwise, read from the srtop tree (server tests) and from the native accessibility tree (client tests, the rdash client check).

**PX-073-G14 (commands) and PX-073-G16 (layout)**

1. In the content area (everything under the toolbar) the only buttons are: Graphs; one info button per shown graph card; Previous and Next beside the Find field; Go and Done while the filter bar is shown; the inspector's Start Recording, Tag and Terminate…; on the page Recorded one Stop or Remove per row. With the filter bar hidden, four cards and a process selected on the page Processes that is 10 (9 before section 12). Before this design it was 77.
2. Every row of 6.1 and 6.2 resolves: the named menu item, toolbar item or dialog control exists with that title, is enabled exactly when today's control is, and its activation reaches the same server handler as today's control (same handler, not a copy).
3. Every shortcut in section 5 still works and is shown on its menu item.
4. No visible text in the window is longer than 120 characters; each visible text is a value, a label or a status line. The explanations of 6.3 are each present as an `accessible_description` and in an About dialog.
5. Showing or hiding the graphs changes one node's `visibility` and nothing else structural, in one transaction, from each of its three controls, and all three show the new state.
6. The tab order is section 7's; no scroll bar, text or graph is a stop.
7. No accessibility group has the same label as its only child group.
8. The rdash gate (`apps/srtop/rdash/`) and E1 to E4 pass with their thresholds unchanged, with the checks' selectors updated to the new tree.
9. At 760 by 560 nothing is clipped horizontally and the table shows at least ten rows with the graphs shown.
10. While stale, every toolbar item, menu command and field is disabled.

**PX-073-G15 (visual pass)**

1. Light and dark both match the mocks' structure: regions, their order, card and table treatment. Compared by screenshot review on this Mac at both sizes.
2. Text contrast is at least 4.5:1 in both appearances; graph series colours are the mocks' (blue `#257de0`, orange `#f47230` on light; `#338ced`, `#e76624` on dark) or the system's equivalents, and a two-series graph always labels each series beside its figure.
3. Figures are right-aligned with tabular digits in every table; every figure has its unit.
4. Every time shown or spoken is UTC and says so.
5. Wording found by run 2 is fixed ("CPU paused of one CPU"; the cut-off Connections error text).
6. The window's frame is restored when it reopens.

## 11. Decisions

The person delegated the remaining choices on 2026-12-30 ("continue to end to end implementaion, check and correct resulting UI on this machine on your own, don't ask for my feedback until you sure you did the right things; ignore voiceover verification for now"). They are recorded here so they can be overturned.

| # | Decision | Alternative rejected |
| --- | --- | --- |
| D1 | Layout C; graphs collapsible from a toolbar toggle, a disclosure button and the View menu | A, B (the person's choice) |
| D2 | Add PX-016-G03 to render `Dialog`, `ChoiceGroup`, `Select` and `Tabs` | Imitating them with buttons and toggles, which is what the window does today |
| D3 | Per-panel Compact/Expand is removed; device tables become tabs | Keeping expandable panels inside the graph band |
| D4 | Header-click sorting is left out of this track | Adding a table header event now; it is a protocol change with its own review |
| D5 | Update interval is a menu of presets plus Other… | A number field in the toolbar |
| D6 | Process history is two graphs, not one graph with two value axes | Keeping the dual-axis graph |
| D7 | Split the build into PX-073-G16 (layout) then PX-073-G14 (commands) | One ticket for both |
| D8 | No new shortcuts; existing ones move to menu items | The wireframe's proposed ⌘1/⌘2 for Live/History and ⌥⌘I for the inspector, which collide with existing bindings |
| D9 | Terminate… asks one question; the separate Prepare step is gone from the window, and a dry run has the same two buttons (the owner, 2027-01-01, after trying the window; PX-073-G21). The server's checks are PX-028 to PX-031's, unchanged | The three clicks of Terminate…, Prepare Dry Run, Confirm Dry Run |
| D10 | The package's standard start offers real Terminate; `--read-only` starts it without (the owner, 2027-01-01; PX-073-G21) | A read-only standard start, as R1's |

Node budget: `dashboard.md` section 7 allows 96 dashboard nodes beyond the shell, 18 of them panel controls. This design removes about 58 control nodes from the content and adds menu and toolbar item nodes. PX-073-G14 restates the bound with the measured counts; no byte bound changes.

## 12. Recording processes (approved 2027-01-01, PX-073-G20)

**Why.** The owner looked for what History recorded and how to control it, and for Follow Selected Process, and could tell neither from the window. A process was recorded because it was selected or followed, a mode (Live or History) changed what the window showed and switched the process actions off, and nothing in the list said which processes were recorded. The owner's words: recording is a good idea, "but it should be controlled more clearly, with right click menu, or on the process panel in the right"; "shouldn't there be just start recording, and stop recording?". The drawing below was approved ("looks good, implement all the changes").

![Recording a process, and the page Recorded](window-chrome/wireframe-recording.png)

**The page drawn anew (approved 2027-01-01).** After trying the page the owner had it drawn again: one row per recording, each with two graphs of its own, in place of a list beside two graphs that had a line per recording and a key to tell them apart. The drawing below replaces the one above for the page Recorded; the button, the menus and the mark are as above. It shows two, four and sixteen recordings. This release holds four; sixteen is a later ticket, for which the profile's limit of 16 graphs in a session has to change first.

![The page Recorded, with two, four and sixteen recordings](window-chrome/wireframe-recorded-page.png)

**Rules.**

1. A process is recorded only if the user started it. Selecting one shows its two graphs as a live view, from the selection on; selecting another ends it, at once, also when the first is selected again before the next sample.
2. Above the graphs: the title "Last 15 minutes" (srtop's window, `--process-history`) and one button, **Start Recording** or **Stop Recording**. The same command is the first item of the row's context menu, in the list and in the tree, and an item of the Process menu. Directly under that line, over the graphs (amended 2027-01-02; it stood under them, out of sight at ordinary heights): `Live: not recorded.`, or `Recording since 13:59:26 UTC.`, or, after an exit, when it ended and whether it was recorded, or, where Start Recording is off, why: the words of the button's help. Starting keeps what the live graphs already show as the recording's beginning.
3. A process being recorded has the cell `🔴` in a narrow column of its own before its name, in the list and the tree. The column has no title while nothing is recorded, and `Rec` while something is. Tags are not touched. The cells and the heading change in one commit, as the tags' do, and nothing but the commits of the rows writes the headings; a sort's arrow moves in the commit that begins to reorder them. The names take and give back exactly the column's width.
4. Recording goes on whatever is selected, sorted, filtered or shown, and while no client is attached. Stop adds no more values and takes the mark away; the recording stays on the page until the user removes it or its end is older than the window. A process that ends stays there too, with the time it ended. Until then a stopped or ended recording is kept whole; its time runs by the clock, also while the view is paused or a scan hangs. Starting a stopped one again continues it, with a gap for the time between: what the live view read meanwhile is not part of it, unless the process was selected anew, whose samples since then are kept as at any Start.
5. The page **Recorded**, always beside Network, its tab titled with the number of recordings held, `Recorded 3`, with no number at zero and with `Recorded 4 of 4` where there is no room for another. One row per recording over the page's whole width, in the order they were started. At the left, in a column whose width no text changes: the name, `PID 4410`, and `🔴 Recording since 14:36 UTC`, `Stopped 14:49:30 UTC` or `Ended 14:46:12 UTC`, and the one button that applies, **Stop** or **Remove**. Then two graphs of one width, CPU and resident memory. Over each one line: the newest value while it is recorded, `average 97% · peak 99%` (of memory `peak 3.2 MiB`; an average is of the time the samples measured: a longer one counts for more, and a pause, a stop or a failed read for nothing), and at the right the value of the graph's top line: 100% of one CPU, doubled until it holds the largest sample; a round number at least a tenth above the peak of memory. One line of headings stands over the rows (`Process`, `CPU, % of one CPU`, `Resident memory`) and one time axis under them (`15 min ago`, `now`), and all graphs cover the same time. No key, no band and no word mark an end: the line ends, the newest value goes, average and peak stay.
   The rows share the page's height, whatever their number. A graph is never lower than 62 points; where the rows need more than there is, they alone scroll. Starting, stopping, an exit or a removal moves no other row: the row that comes up is the last.
   Empty: `To record a process, select it and choose Start Recording above its graphs, or right-click it in the list.` Under both: `Keeps the last 15 minutes of up to 4 processes in srtop's memory. Nothing is written to disk.`
6. At most four recordings are held, stopped and ended ones included. At four, Start Recording is disabled, and the line under it, its help and, for the menus' items, the status bar say in the same words why and what to do: `4 of 4 recordings in use. Remove one on the Recorded page to record this process.` So do the other reasons, a process that has ended and a memory that is full or too small for the process. The line is in sight without scrolling in a window from 630 points high on (about 20 more on macOS 15, whose buttons are taller), with a command line of two lines; in the least window, 560 points high, the button itself is cut and one scroll brings both. Nothing is dropped to make room. An exit comes first: of a process that has ended the caption says that, whatever is held.
7. A recording is of a process instance. A new process under the same PID is not recorded, and it has no mark.
8. Gone from this window: the Live | History switch and menu items, History Time with its stepping and comparison commands, both history tables, and Follow Selected Process with ⇧⌘F. Nothing can turn Follow on here: the server refuses it, its controls do not exist, and one that was on is turned off when the window is installed. No mode takes the process actions off; they are enabled by their own rules on every page. Nothing on the page Recorded acts on a process, and its help says so. srtop without `--dashboard` keeps History and Follow.

**What the generic client can and cannot show.** No client code knows of recordings.

| The drawing has | Standard widgets offer | Here |
| --- | --- | --- |
| a red dot before the name | a table cell is a value, without a colour, an image or a description of its own | the cell's text is a red circle character, as high as a letter, in a column headed `Rec`: VoiceOver reads the column's heading and "red circle" |
| a small flat red dot before `Recording since` | a Text has one colour | the mark of the process list, `🔴`, at the height of the line |
| times without a zone | srtop does not know the client's zone, and every time of the window is UTC and says so (section 10) | `UTC` after each time; the left column is 168 points wide for it, where the drawing has 150 |
| `now` at the axis's end, always | a graph's axis ends at a sample, never at a clock (`metrics-profile.md` 5.7) | `now` while the last thing read of any recording is a sample. Where nothing is recorded any more, or nothing can be read, for whatever reason, the graphs stand still, and the axis says when the last sample was: `15 min before`, `14:49:30 UTC`; the next one brings `now` back |
| no line under the rows where all of them fit | no widget says whether a Scroll scrolls | the line is always there, as the one over the rows is |

**What the generic client does for it**, by roles and hints the registry has (PX-073-G20): a graph in a de-emphasized group of a de-emphasized group is a part of that figure, without a scale or an axis of its own, and the parts with one timeline end at the newest value of any of them; a series that nothing follows simply ends, and a reading after its last value is `no sample`; a graph that is hidden, out of sight or empty does not move; a child of a Scroll that grows has the height its content leaves over; a Row beside a Scroll is as wide as what the Scroll shows, so that headings stay over their columns with the system's scroll bar too, which is there only where there is something to scroll; an Importance on a Text is the emphasis of body text. A table in a column narrower than 320 points scrolls sideways where it reached over its neighbour.

**Keyboard and VoiceOver.** The button is a tab stop after Tag, Terminate… and the command line; on Recorded each row's button is one, after the tab strip. Where a Stop becomes a Remove, or a button waits its moment (R3), the keyboard focus stays in the row; where its row is removed it goes to the next one's button, or to the one before. Every command is in the Process or View menu, so it has a route without the mouse; View › Show Recorded shows the page. No shortcut is added. The group over the graphs is named like its title and its help says what is live and what is kept; each Recorded graph's name says whose it is (`CPU of rdash-busy, PID 4410`) and its sentence the newest value, average and peak, or when it ended; a row is named `rdash-busy, PID 4410, recording since 14:36 UTC`, and its button's help names the process. The status bar says on this page `3 of 4 recordings · 2 running`.

**Every client.** Recordings, the mark and the page are srtop's, like the rest of the window: each attached client sees and controls the same, and a reconnect or a resynchronization brings them back. A restarted srtop has none. A client without the metrics profile has a table in the place of each graph, under the same figures: a row for each of the newest 60 samples (the profile's `MAX_FALLBACK_SAMPLES`), however many the recording keeps, with the time and the value or gap; the table's name says whose it is.

**Decided where the drawing is silent.**

| # | Decision | Alternative rejected |
| --- | --- | --- |
| R1 | One recording per process instance; starting a stopped one continues it | A second entry for the same process, which would use up a place |
| R2 | A stopped or ended recording ages as a whole, by its end | Dropping its samples one by one, so that a comparison changes while it is read |
| R3 | A button of the page is disabled until it has stood in its place, for what it does, for 0.6 s (amended 2027-01-01: it was enabled and ignored the click) | Nothing: Stop becomes Remove under the pointer, and the next entry comes up where a removed one was, so a double click would lose or stop a recording. The client may have drawn the change by then, so the revision of the click does not tell |
| R4 | A command is about the process its user means, or is refused in words (R8) (amended 2027-01-02, which replaces three earlier rules). Every event of the client says which revision its window showed, and srtop remembers what the window said from which revision on and what each client selected. (1) Where the last selection anybody made is this user's own, a row he selected or the match of his own search that his window shows, the command is about that process, in every place and over any delay. (2) Otherwise a button of the inspector is about the process the inspector named to him, if it still names it and he has not selected another one himself since he read that. (3) Otherwise a command of a row's context menu is about the row his window shows selected, and brings the inspector back to it (which is no selection of his: what he is shown next is not covered by (1)), and one of the Process menu or the toolbar, which stand over both, needs both to be one process; where nothing is selected in his window, the inspector's. A selection that arrives after something has replaced it in his window (the match of a search, the other list) is not taken, and until the window shows what replaced it his own selection is unknown, and (1) does not hold. Start or Stop has to be what applies to the process, and Stop is only for the recording that was there when it was chosen. Tag and Terminate… follow the same rule. A button of the page is for the process instance, the recording of it and the place it was offered for | Starting or stopping what another user selected meanwhile, or the recording that took the place of the one the user saw; asking a single user to wait for a round trip he cannot see; more rules to guess what a command could have meant |
| R5 | The command works for a thread's row and while the view is paused. A recorded thread is read while user threads are hidden | Refusing them |
| R6 | A recording takes its process's new name at most every 10 s, in the list and the graphs alike | A process that renames itself at every sample has its lines renamed at every sample |
| R7 | Tag and Terminate… are under the process's name and PID line, with the outcome of the last request under them | At the end of the pane, where a window 800 points high cut them in half |
| R8 | Why a command was not carried out is in the status bar's left side, in the warning style, on every page, for 10 s or until the next command that is | Nothing, which looks like a broken button; a sheet, which has to be closed |
| R9 | In the row's context menu and in the Process menu Start or Stop Recording, Tag, Tag with Descendants and Terminate… are not disabled for what the selected process is (the Process menu's since 2027-01-02): a menu opens before srtop knows of its row, or stands open while another client selects, so what it says first may be of another process. A choice that cannot be is refused in words (the status bar; Terminate…'s sheet). They are disabled where no process at all can be acted on. The buttons of the inspector and the toolbar, which the user sees change, are disabled with their reason | A grey item for a process that can be recorded, and a click that the server rejects unseen because the item has been disabled meanwhile |

**Checks.** `apps/srtop/tests/recording_test.rs` has a test for each rule; `aProcessIsRecordedFromItsMenuStoppedAndRemovedOnTheRecordedPage` and `recordingWorksForAClientWithoutTheMetricsProfile` drive the commands in the native window; `theRecordedRowsFillThePageAndScrollAloneWhereTheyDoNotFit` measures the page there, and `FigurePartsRenderingTests` what the client does for it; section 10's checks 1, 2, 3 and 6 are read with the changes above, and check 2's rows for Live, History and Follow are void.
