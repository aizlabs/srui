# Process Explorer window: native chrome and visual design (PX-073-G13)

Status: specification, approved by the person on 2026-12-30. It supersedes `dashboard.md` section 4's composition for the session window (the two-pane panel/process layout and its in-content layout controls); `dashboard.md`'s panel contents, rules, budgets and evaluation protocol (sections 5 to 11) stay in force unless a row below says otherwise.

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

Values in the mocks are illustrative. Toolbar icons are placeholders for system symbols. The Find field in the tab strip and the filter bar were drawn after the approval, to place the five fields the approved sheets left out; they follow the same components. The Find field is always shown, not revealed by ⌘F, because a shortcut can only focus a field that is visible (§22.5) and the server cannot move focus.

![Option C, light, graphs shown](window-chrome/mock-c-light.png)

## 3. Tasks and information architecture

The tasks are `dashboard.md`'s workflows W1 to W4 and its evaluation tasks E1 to E4.

| Task | Needs on screen without a click | One click or key away | Configuration (menu or dialog) |
| --- | --- | --- | --- |
| W1 host at a glance | meter line, four graphs with current figures | hide the graphs | which meters and graphs, their order |
| W2 / E1 find a busy process | process table sorted by CPU, filter field, inspector | find bar, scope (my processes, all users), tree, tags | columns, sort key, threads |
| W3 / E2 inspect a trend | CPU graph, the selected process's history in the inspector | Pause, Live or History | update interval |
| E3 disk and network activity | Disk and Network graphs with read/written and in/out figures | Disks tab, Network tab, a device's series in the inspector | — |
| W4 / E4 recover after disconnect | window subtitle (client-owned), status bar sample time | — | — |

Rules that follow:

- **Data, status and labels are the only visible text.** An explanation is the control's or group's `accessible_description` (VoiceOver help, tooltip) and the body of its About dialog; it is never a visible paragraph.
- **A command used in a task is a toolbar item and a menu item.** A command that configures the window is a menu item or a dialog control, never a content button.
- **Every command is in the menu bar**, so it has a keyboard route and a VoiceOver route whether or not it is in the toolbar.
- **The content area keeps only controls that act on what is beside them**: the Graphs disclosure button, an info button per graph card, the tab strip with its Find field, the filter bar's fields, and the inspector's Tag and Terminate… buttons.

## 4. The window (option C)

Top to bottom. Heights are the mocks' values at the default size and are targets for PX-073-G15, not wire values: the server sends no geometry.

| Region | Height | Contents | Standard nodes |
| --- | --- | --- | --- |
| Toolbar | system (52) | section 5.1; the title is the application's, the subtitle is PX-022-G01's and PX-095's client-owned text | `Toolbar` with `Button`, `Toggle`, `ChoiceGroup`, `Select`, `TextInput` (search role) |
| Meter line | 34 | Graphs disclosure button, then one compact meter per shown meter: label, value, and a small bar for CPU, memory and configured swap | `Row` of `Button`, `Text`, `Progress` |
| Graph band | 208 | up to four cards (CPU, Memory, Disk, Network): name, current figures, graph, time-axis ends, info button. Collapsed as one unit | `Row` (labelled group) of labelled groups; `Text`, the PX-073 graph node, `Button` |
| Tab strip | 40 | Processes, Disks, Network. At its right end on Processes: the match count, the Find field, Previous and Next, and the filter-bar toggle. On Disks and Network: one status line for the table | `Tabs`; `Row` of `Text`, `TextInput`, `Button`, `Toggle` |
| Filter bar | 40, hidden by default | Go to PID with its Go button; User; PIDs; Done | `Row` of `TextInput`, `Button` |
| Table and inspector | rest | the tab's table on the left, the inspector on the right (340 wide, resizable, can be hidden). The process table opens sorted by CPU, descending (PX-073-G17) | `Split` of `Table` or `Tree`, and `Scroll` of `Column` |
| Status bar | 24 | left: row count, selection, filter summary; right: last sample time, interval, source | `Row` of `Text` (status role) |

**Graphs collapsed.** The graph band has `visibility` `collapsed`. The meter line then also carries the disk rates (read, written) and the network rates (in, out), so no current figure is lost. Three controls do this and stay in step: the toolbar's Graphs toggle, the meter line's Graphs disclosure button, and View › Hide Graphs / Show Graphs. The state belongs to the saved view. The change must not recreate the window or move the table's scroll position, selection or keyboard focus (PX-073-G11, PX-073-G12).

**Tabs.** Processes shows the process table (or the tree, when View › As Process Tree is on) and the process inspector. Disks shows the block-device table and, for the selected device, its identity, totals and read/written series in the inspector. Network does the same for interfaces. The device and interface tables keep their current columns except `Rate baseline` and `Identity`, which move to the inspector and the tab strip's status line. `dashboard.md` E3(e) is read as: selecting a device and showing its series changes structure exactly once.

**Inspector (Processes).** Name and state; owner, parent, start time, CPU, resident memory, tags; the command line and executable (the existing selectable text, ⌘I); History; then Tag and Terminate…, with the two existing action status lines under them. History is two graphs on one time axis, CPU and resident memory, each with its own value axis; today's single graph with a percent axis and a byte axis is not kept, because two value axes on one plot invite reading a crossing that means nothing. (Amended 2027-01-01 after the owner's review of the window, PX-073-G19: the CPU graph's axis is a share of one CPU, from 0 to 100% and for a process that used more to the next doubling that holds its shown samples; it was scaled to the process's own largest value, so a process at 0.4% filled it. The memory graph stays scaled from zero to its data.) The exited-process state keeps today's wording as one status line under the name.

**Small window (760 by 560).** The toolbar keeps Pause, Refresh, Live/History, the Graphs toggle and the filter field; AppKit's overflow menu holds the rest. The meter line shows CPU, memory, load and process count. Graph cards shrink to name, one figure and a sparkline. The inspector is hidden until asked for.

**Times.** Every time on screen and in accessibility text is in one zone and names it (UTC, the server clock), including graph axis ends and VoiceOver's sample times. Run 2 found UTC in the text and unlabelled local time in the graphs' accessibility values. Amended 2027-01-01 after the owner's review of the window (PX-073-G19): the readout beside the pointer, which is the client's own, states the sample's time on this Mac's clock, named as local, with the UTC time beside it; where a row of it has a time of its own (a gap's start, a series read at another moment) that is in UTC and says so.

**Scales.** (Added 2027-01-01 after the owner's review, PX-073-G19.) Every graph of the window states the value of its top line with its unit, small, on that line at the left: the four cards, the two History graphs and the device graphs alike. CPU is a share of all logical CPUs, Memory of the host's total, a process's CPU of one CPU; Disk, Network, a device's rates and a process's memory have no natural maximum and are scaled from zero to what they show, in steps that are round in their unit and not below 1 KiB or 1 KiB/s, so that noise does not look like load. The process's CPU scale is that of the samples its graph still keeps, whatever the history holds.

**Card widths.** (Added 2027-01-01, PX-073-G19.) Each card states a preferred width (CPU 170, Memory 200, Disk and Network 150 points, the room of a usual headline) and the cards share the line from there. A width taken from the words changed by a few points with every sample, and moved every card after it.

## 5. Commands

Existing shortcuts are kept (`apps/srtop/README.md`, "Keyboard"): ⌥⌘P, ⌘R, ⌥⌘F, ⌥⌘U, ⌘F, ⌘G, ⇧⌘G, ⌘1 to ⌘4, ⌥⌘R, ⇧⌘F, ⌘T, ⇧⌘T, ⇧⌘D, ⌘L, ⌘I, ⌥⌘I, ⌥⌘N. This design adds none. A shortcut moves with its command to the menu item, which shows it.

### 5.1 Toolbar, left to right

| Item | Control | State and behaviour |
| --- | --- | --- |
| Pause | `Button`, icon | label and icon become Resume while paused; ⌥⌘P |
| Refresh | `Button`, icon | disabled while paused; ⌘R |
| Live, History | `ChoiceGroup`, two segments | what today's Live and History buttons do |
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
| Live, History | one checked | |
| My Processes Only, All Users | one checked | ⌥⌘U on All Users |
| As Process Tree | checked while on | ⌘T |
| Follow Selected Process | checked while on | ⇧⌘F |
| Show User Threads, Show Kernel Threads | checked while on | |
| Sort By › PID, Name, Resident, CPU | one checked, with its direction in the title | ⌘1 to ⌘4; choosing the checked item reverses the order |
| Columns › one item per column, Restore Default Columns | checked while shown | ⌥⌘R on Restore |
| Meters › one item per meter, Hide All Meters, Restore Default Meters | checked while shown | |
| Graphs › CPU, Memory, Disk, Network, Restore Default Graphs | checked while shown | which cards the band holds |
| Hide Graphs / Show Graphs | command | the whole band |
| Hide Inspector / Show Inspector | command | |
| Customize Layout… | command | dialog, section 5.4 |
| Saved Views › one item per view, Save as New View…, Rename Active View…, Delete Active View, Restore Default Views | one checked | the two … items open a dialog with the View name field |

**Process**

| Item | Notes |
| --- | --- |
| Find | ⌘F is the Find field's own shortcut and focuses it; the menu shows it for discovery |
| Find Next, Find Previous | ⌘G, ⇧⌘G; disabled with no match |
| Show Filter Bar / Hide Filter Bar | the same as the tab strip's toggle; Go to PID (with its Go button), User and PIDs are in the bar |
| Filter… | ⌥⌘F; focuses the toolbar's filter field |
| Focus Process Table, Focus Command Line, Focus Disk Table, Focus Interface Table | ⌘L, ⌘I, ⌥⌘I, ⌥⌘N; the two table items also select their tab |
| Tag or Untag Selected, Tag Selected and Descendants, Clear All Tags | ⇧⌘T, ⇧⌘D |
| Terminate… | opens the Terminate sheet |

### 5.3 Context menu

On a process row: Tag or Untag, Tag with Descendants, Terminate…. It is the same commands as the Process menu, attached to the table node.

### 5.4 Dialogs

All are window sheets (`Dialog`), dismissed by Escape and by their Cancel or Done button (Customize Layout's Done holds `escape`: its changes apply at once).

| Dialog | Contents |
| --- | --- |
| Customize Layout… | a three-way choice (Meters, Graphs, Columns); the chosen list with one row per item: a checkbox (shown), the name, and for meters a Bar or Text choice; Move Up and Move Down act on the selected row; Restore Defaults; Done |
| Terminate… | the selected process's name and PID; one line saying a dry run comes first and sends nothing; Cancel and Prepare Dry Run (default). After the dry run the sheet shows today's outcome text and whatever today's flow offers next |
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
| 74 | Prepare dry run: terminate selected | process action | Toolbar: Terminate…; Process › Terminate…; row menu; inspector button. Each opens the Terminate sheet, whose default button is Prepare Dry Run |  |
| 75 | Cancel | process action | Terminate sheet: Cancel (Escape) |  |
| 76 | Live | other | Toolbar: Live segment; View › Live |  |
| 77 | History | other | Toolbar: History segment; View › History |  |

The four Compact/Expand buttons are the only commands removed. What they offered (a panel's detail) is now always one click away on the Disks and Network tabs, and the Graphs control replaces them for saving space.

### 6.2 Checkboxes and fields

| Today | New place |
| --- | --- |
| Follow selected process | View › Follow Selected Process (⇧⌘F) |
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
| Process history: recording … started …, kept up to 15 min … | one caption under the history graphs (recording start, retention); the rest is the History group's help |
| Showing: Live · the process table, inspector … | removed; the Live/History control and the status bar say it |
| Last successful sample: … · source: … | status bar, right |

## 7. Keyboard and VoiceOver

Tab order with macOS Keyboard navigation on (`mock-c-keyboard-voiceover-order`): toolbar items left to right; the Graphs disclosure button; the four info buttons (skipped while the band is collapsed); the tab strip (one stop, arrows switch), then the Find field, Previous, Next and the filter-bar toggle; the filter bar's fields, Go and Done when shown; the table (one stop); the inspector's command line, Tag and Terminate… (skipped while hidden). Scroll bars, text and graphs take no stop (run 2, item 9).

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

1. In the content area (everything under the toolbar) the only buttons are: Graphs; one info button per shown graph card; Previous and Next beside the Find field; Go and Done while the filter bar is shown; the inspector's Tag and Terminate…. With the filter bar hidden and four cards shown that is 9. Today it is 77.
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

Node budget: `dashboard.md` section 7 allows 96 dashboard nodes beyond the shell, 18 of them panel controls. This design removes about 58 control nodes from the content and adds menu and toolbar item nodes. PX-073-G14 restates the bound with the measured counts; no byte bound changes.
