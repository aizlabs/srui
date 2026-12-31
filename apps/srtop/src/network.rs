//! The network activity section (design §§6–8, 12, 22, 29; PX-056): a
//! `Column` under the disk activity section holding three `Text` lines —
//! the scope and aggregate rule, the host total, and the interface count —
//! and a standard, read-only `Table` over its own model, one row per network
//! interface. These are host and interface figures, never per-process ones.
//!
//! The section is published by [`crate::devtable`], as the disk section is:
//! a dense model the generic client renders with its native, virtualized
//! table view, charged a fixed reserve in every catch-up snapshot
//! ([`NETWORK_RESERVE_BYTES`]) so the process rows that fit never depend on
//! how many interfaces a host has. Rows are listed in the kernel's order
//! while their charges fit [`NETWORK_ROWS_BUDGET_BYTES`] (a container host
//! with hundreds of veths lists a prefix), and the interfaces line counts
//! the rest; the host total covers every interface read, listed or not.
//!
//! A row is keyed by its interface's index and sysfs directory where sysfs
//! states them, and by its name where it does not: a renamed interface
//! keeps its row and item ID, and one recreated under its name is a new
//! row. [`crate::netio`] holds the rules and the wording.
use crate::devtable::{self, RowKey, Section};
use crate::metric::{self, MetricDefinition};
use crate::netio;
use crate::source::{NetFigure, MAX_NET_INTERFACES};
use srui_sdk::{ColumnSensitivity, ModelId, NodeId, Value};
use std::hash::{Hash, Hasher};

/// The section's own column, right under the disk activity section.
pub const NETWORK: NodeId = NodeId::new(144);
/// What the figures are and which interfaces the host total adds.
pub const NETWORK_SCOPE: NodeId = NodeId::new(145);
/// The host total.
pub const NETWORK_TOTAL: NodeId = NodeId::new(146);
/// How many interfaces were read, added, left out or not read.
pub const NETWORK_INTERFACES: NodeId = NodeId::new(147);
/// The interface table.
pub const NETWORK_TABLE: NodeId = NodeId::new(148);
/// The interface table's model.
pub const NETWORK_MODEL: ModelId = ModelId::new(4);

/// The section's lines, in published order.
pub const NETWORK_LINES: [NodeId; 3] = [NETWORK_SCOPE, NETWORK_TOTAL, NETWORK_INTERFACES];

/// How many nodes the section adds to the shell: its column, its lines and
/// its table, numbered consecutively from [`NETWORK`].
pub const NODE_COUNT: usize = 2 + NETWORK_LINES.len();
const _: () = assert!(NETWORK_TABLE.get() - NETWORK.get() + 1 == NODE_COUNT as u64);

/// The most rows the table holds: one per interface a sample reads.
pub const MAX_INTERFACE_ROWS: usize = MAX_NET_INTERFACES;

/// The table's columns, in published order; each heading is its
/// definition's label. Bytes and packets are separate columns.
pub const INTERFACE_COLUMNS: [MetricDefinition; 11] = [
    metric::NET_INTERFACE,
    metric::NET_KIND,
    metric::NET_COUNTED,
    metric::NET_RECEIVE_RATE,
    metric::NET_SEND_RATE,
    metric::NET_RECEIVE_PACKETS,
    metric::NET_SEND_PACKETS,
    metric::NET_RECEIVED_TOTAL,
    metric::NET_SENT_TOTAL,
    metric::NET_RATE_BASELINE,
    metric::NET_IDENTITY,
];

/// The longest text of each column's cell, in bytes, before the cut mark.
/// A byte rate is at most `1023.9 KiB/s`, `Warming up` or `Too large`; a
/// packet rate at most a 64-bit count of tenths and ` packets/s`; a byte
/// total at most `1023.9 KiB`; the baseline at most a 64-bit interval and a
/// rename; the identity two 32-bit indices. A kind with many lower
/// interfaces is cut, never dropped. `every_cell_fits_its_column` checks
/// them at the extremes.
pub const CELL_BYTES: [usize; 11] = [16, 160, 64, 12, 12, 32, 32, 12, 12, 72, 40];

/// The columns whose cells change only with the interface itself (its
/// name, kind, host-total status and identity): a row is charged these as
/// they are, and every other cell at its bound.
const STABLE_COLUMNS: [usize; 4] = [0, 1, 2, 10];

/// The most one row can encode to inside a model operation.
pub const MAX_INTERFACE_ROW_BYTES: usize = devtable::max_row_bytes(&CELL_BYTES);

/// What the section's nodes are charged in every catch-up snapshot: its
/// column, three lines at [`crate::summary::MAX_SUMMARY_TEXT_BYTES`], the
/// table with its headings, label and description, and the model's creation
/// and the range operation its rows travel in.
pub const NETWORK_SECTION_BYTES: usize = 4 * 1024;

/// What the interface rows are charged in every catch-up snapshot, at most:
/// at least 47 rows at the widest cells, about 75 of typical widths. Kept
/// small because every byte of it is taken from the process rows a
/// snapshot can carry.
pub const NETWORK_ROWS_BUDGET_BYTES: usize = 28 * 1024;

/// What the section is charged in every catch-up snapshot (PX-056), whatever
/// the host has. `the_widest_section_fits_its_reserve` checks it on the
/// protocol's encoder.
pub const NETWORK_RESERVE_BYTES: usize = NETWORK_SECTION_BYTES + NETWORK_ROWS_BUDGET_BYTES;
const _: () = assert!(MAX_INTERFACE_ROW_BYTES <= NETWORK_ROWS_BUDGET_BYTES);

/// The table's accessible label.
pub const TABLE_LABEL: &str = "Network interfaces";
/// The table's accessible description.
pub const TABLE_DESCRIPTION: &str = "One row per network interface of this host's network \
     namespace, in the kernel's order: host and interface activity, not per process. Rates \
     are per second between two reads, bytes and packets apart; In host total says whether \
     the interface is added to the host total and why not.";

/// The table's headings.
pub fn headings() -> Vec<Value> {
    INTERFACE_COLUMNS
        .iter()
        .map(|column| Value::String(column.label.to_string()))
        .collect()
}

/// The table's `column_sensitivities`: each column's catalogued sensitivity
/// (PX-094).
pub fn sensitivities() -> Vec<ColumnSensitivity> {
    crate::catalogue::declared_sensitivities(&INTERFACE_COLUMNS)
}

/// The `column_units` of the dashboard window's table (PX-073-G15).
pub fn window_units() -> Vec<srui_sdk::ColumnUnit> {
    crate::catalogue::window_units(&INTERFACE_COLUMNS)
}

/// Who a row stands for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Identity {
    /// An interface sysfs stated an index and directory for: a rename keeps
    /// both, a recreation changes one.
    Indexed { ifindex: u32, instance: Option<u64> },
    /// An interface known by its name alone.
    Named(String),
}

/// What one row stands for: an interface instance. Two keys are the same
/// row when their identities are; the name is what the row shows.
#[derive(Debug, Clone)]
pub struct InterfaceKey {
    pub identity: Identity,
    pub name: String,
}

impl PartialEq for InterfaceKey {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

impl Eq for InterfaceKey {}

impl Hash for InterfaceKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.identity.hash(state);
    }
}

impl RowKey for InterfaceKey {
    const SECTION: Section = Section {
        column: NETWORK,
        label: "Network activity",
        lines: NETWORK_LINES,
        table: NETWORK_TABLE,
        model: NETWORK_MODEL,
        table_label: TABLE_LABEL,
        table_description: TABLE_DESCRIPTION,
        headings,
        sensitivities,
        window_units,
    };

    fn name(&self) -> &str {
        &self.name
    }
}

/// What the section should show: its lines and its rows, in table order.
pub type Target = devtable::Target<InterfaceKey>;

/// The section as the client holds it, and the allocator of its rows' item
/// IDs.
pub type NetworkView = devtable::SectionView<InterfaceKey>;

/// The operations that take `Rate baseline` and `Identity` off the table
/// (PX-073-G16): the Network page's inspector states them.
pub fn window_columns() -> Vec<srui_sdk::Operation> {
    devtable::window_columns::<InterfaceKey>()
}

/// The section before any sample: no row.
pub fn unsampled() -> Target {
    Target {
        lines: netio::unsampled(),
        rows: Vec::new(),
    }
}

/// The interface instance one sample's interface stands for: its row's key,
/// and the identity a dashboard interface series is bound to (PX-073-G01).
pub fn interface_key(interface: &crate::source::NetInterface) -> InterfaceKey {
    let identity = match &interface.topology {
        Ok(topology) => Identity::Indexed {
            ifindex: topology.ifindex,
            instance: topology.instance,
        },
        Err(_) => Identity::Named(interface.counters.name.clone()),
    };
    InterfaceKey {
        identity,
        name: interface.counters.name.clone(),
    }
}

/// The section one sample's network figure states. A figure the sample
/// could not read has no rows: rows of an earlier read would be stale. Rows
/// are listed in the kernel's order while their charges fit
/// [`NETWORK_ROWS_BUDGET_BYTES`]; the interfaces line counts those left out.
pub fn target(network: &NetFigure) -> Target {
    let mut rows = Vec::new();
    let mut unlisted = 0;
    if let Ok(activity) = network {
        let cells: Vec<Vec<Value>> = activity
            .interfaces
            .iter()
            .map(|interface| devtable::bounded_cells(netio::cells(interface), &CELL_BYTES))
            .collect();
        let charges: Vec<usize> = cells.iter().map(|cells| row_charge(cells)).collect();
        let listed =
            devtable::listed_prefix(&charges, NETWORK_ROWS_BUDGET_BYTES, MAX_INTERFACE_ROWS);
        unlisted = activity.interfaces.len() - listed;
        for (interface, cells) in activity.interfaces.iter().zip(cells).take(listed) {
            rows.push((interface_key(interface), Value::List(cells)));
        }
    }
    Target {
        lines: netio::describe(network, unlisted),
        rows,
    }
}

/// What a row of `cells` is charged against [`NETWORK_ROWS_BUDGET_BYTES`].
pub fn row_charge(cells: &[Value]) -> usize {
    devtable::row_charge(cells, &CELL_BYTES, &STABLE_COLUMNS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounded;
    use crate::devtable::Lines;
    use crate::diskio::{TOO_LARGE, WARMING_UP};
    use crate::source::{
        InterfaceGap, NetActivity, NetCounters, NetInterface, NetInterval, NetKind, NetRate,
        NetTopology, NetWarmUp, SysfsCheck,
    };
    use crate::summary::{Line, MAX_SUMMARY_TEXT_BYTES};
    use srui_sdk::{ItemId, Operation};
    use srui_semantic_tree::ModelItem;
    use srui_sessiond::Session;
    use std::collections::HashMap;
    use std::time::Duration;

    fn counters(name: &str, value: u64) -> NetCounters {
        NetCounters {
            name: name.to_string(),
            rx_bytes: value,
            rx_packets: value,
            tx_bytes: value,
            tx_packets: value,
        }
    }

    fn topology(kind: NetKind, ifindex: u32, instance: u64) -> NetTopology {
        NetTopology {
            kind,
            ifindex,
            iflink: ifindex,
            instance: Some(instance),
            lower: Vec::new(),
            lower_omitted: 0,
            master: None,
        }
    }

    fn interface(name: &str, ifindex: u32, instance: u64, rate: NetRate) -> NetInterface {
        NetInterface {
            counters: counters(name, 1000),
            topology: Ok(topology(NetKind::Hardware { bus: None }, ifindex, instance)),
            rate,
        }
    }

    fn measured(bytes: u64) -> NetRate {
        NetRate::Measured {
            interval: NetInterval {
                elapsed: Duration::from_secs(1),
                rx_bytes: bytes,
                rx_packets: 1,
                tx_bytes: bytes,
                tx_packets: 1,
            },
            renamed_from: None,
        }
    }

    fn activity(interfaces: Vec<NetInterface>) -> NetFigure {
        Ok(NetActivity {
            interfaces,
            not_read: 0,
            truncated: false,
            sysfs: SysfsCheck::Matches,
        })
    }

    /// A session holding the uncollected shell, whose network section is
    /// the unsampled one, and the view that matches it.
    fn shell() -> (Session, NetworkView) {
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let (view, ..) = NetworkView::start(unsampled(), 1);
        (session, view)
    }

    fn model(session: &Session) -> Vec<(ItemId, Value)> {
        session.with_store(|store| {
            let model = store.get_model(NETWORK_MODEL).unwrap();
            (0..model.item_count())
                .map(|index| {
                    let item = model.get_item_by_index(index).expect("a dense model");
                    (item.item_id, item.value.clone())
                })
                .collect()
        })
    }

    fn first_cell(value: &Value) -> String {
        match value {
            Value::List(cells) => match &cells[0] {
                Value::String(text) => text.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// A renamed interface (same index, same sysfs directory) keeps its row
    /// and item ID and shows its new name; one recreated under the same name
    /// and index (another directory) is a new row; one that left is deleted.
    #[test]
    fn a_rename_keeps_the_row_and_a_recreation_is_a_new_row() {
        let (session, mut view) = shell();
        let first = activity(vec![
            interface("eth0", 2, 20, measured(10)),
            interface("eth1", 3, 30, measured(10)),
        ]);
        view.publish(&session, target(&first)).unwrap();
        let ids: HashMap<String, ItemId> = view.rows().into_iter().collect();
        // eth0 renamed wan0; eth1 deleted and created again with index 3.
        let mut renamed = interface("wan0", 2, 20, measured(10));
        if let NetRate::Measured { renamed_from, .. } = &mut renamed.rate {
            *renamed_from = Some("eth0".to_string());
        }
        let second = activity(vec![
            renamed,
            interface("eth1", 3, 31, NetRate::WarmingUp(NetWarmUp::Recreated)),
        ]);
        view.publish(&session, target(&second)).unwrap();
        let rows = view.rows();
        assert_eq!(
            rows[0],
            ("wan0".to_string(), ids["eth0"]),
            "renamed in place"
        );
        assert_eq!(rows[1].0, "eth1");
        assert_ne!(rows[1].1, ids["eth1"], "a recreated interface is a new row");
        let shown = model(&session);
        assert_eq!(
            shown
                .iter()
                .map(|(id, value)| (*id, first_cell(value)))
                .collect::<Vec<_>>(),
            rows.iter()
                .map(|(name, id)| (*id, name.clone()))
                .collect::<Vec<_>>()
        );
        // An unchanged target commits nothing.
        let revision = session.current_revision();
        assert_eq!(view.publish(&session, target(&second)).unwrap(), 0);
        assert_eq!(session.current_revision(), revision);
        // A failed read empties the table and says why in both lines.
        view.publish(
            &session,
            target(&Err(crate::source::FigureGap::Unread(
                crate::source::MissingReason::Denied,
            )
            .into())),
        )
        .unwrap();
        assert!(model(&session).is_empty());
        assert_eq!(
            view.lines().total.text,
            "Host network total: Denied (reading /proc/net/dev was refused)"
        );
    }

    /// Every cell this app writes fits its column at the extremes, and a
    /// row's charge is never below what it encodes to.
    #[test]
    fn every_cell_fits_its_column() {
        let mut rates = Vec::new();
        for (count, nanos) in [(u64::MAX, 1), (u64::MAX, u64::MAX), (1, 1), (0, 1), (1, 3)] {
            for renamed_from in [None, Some("n".repeat(crate::source::MAX_NET_NAME_BYTES))] {
                rates.push(NetRate::Measured {
                    interval: NetInterval {
                        elapsed: Duration::from_nanos(nanos),
                        rx_bytes: count,
                        rx_packets: count,
                        tx_bytes: count,
                        tx_packets: count,
                    },
                    renamed_from,
                });
            }
        }
        for why in [
            NetWarmUp::FirstRead,
            NetWarmUp::NewInterface,
            NetWarmUp::Recreated,
            NetWarmUp::IdentityUnknown,
            NetWarmUp::CountersWentBack,
            NetWarmUp::NoInterval,
        ] {
            rates.push(NetRate::WarmingUp(why));
        }
        let mut seen_too_large = false;
        let name = "n".repeat(crate::source::MAX_NET_NAME_BYTES);
        let mut carried = topology(
            NetKind::Carried {
                bus: Some("b".repeat(96)),
                by: u32::MAX,
            },
            u32::MAX,
            u64::MAX,
        );
        carried.iflink = 0;
        let topologies = [
            Ok(carried),
            Err(InterfaceGap::Renamed {
                sysfs: name.clone(),
            }),
            Err(InterfaceGap::Unusable("directory listing")),
        ];
        for topology in &topologies {
            for rate in &rates {
                let interface = NetInterface {
                    counters: NetCounters {
                        name: name.clone(),
                        rx_bytes: u64::MAX,
                        rx_packets: u64::MAX,
                        tx_bytes: u64::MAX,
                        tx_packets: u64::MAX,
                    },
                    topology: topology.clone(),
                    rate: rate.clone(),
                };
                let cells = netio::cells(&interface);
                assert_eq!(cells.len(), INTERFACE_COLUMNS.len());
                for (column, cell) in cells.iter().enumerate() {
                    let Value::String(text) = cell else {
                        panic!("{cell:?}")
                    };
                    seen_too_large |= text == TOO_LARGE;
                    // Stable cells are charged as they are; they fit too,
                    // except a kind with many lower interfaces, which is cut.
                    assert!(
                        text.len() <= CELL_BYTES[column],
                        "column {column} ({}): {text:?} is {} bytes, above {}",
                        INTERFACE_COLUMNS[column].label,
                        text.len(),
                        CELL_BYTES[column]
                    );
                }
                let bounded = devtable::bounded_cells(cells, &CELL_BYTES);
                let item =
                    ModelItem::with_value(ItemId::new(u64::MAX), Value::List(bounded.clone()));
                let encoded = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                    msg: Some(srui_protocol::srui_message::Msg::Transaction(
                        srui_protocol::Transaction {
                            base_revision: 0,
                            new_revision: 0,
                            priority: 0,
                            operations: vec![
                                Operation::model_insert(NETWORK_MODEL, 0, [item]).to_wire()
                            ],
                        },
                    )),
                });
                assert!(row_charge(&bounded) + 64 >= encoded, "{encoded}");
                assert!(row_charge(&bounded) <= MAX_INTERFACE_ROW_BYTES);
            }
        }
        assert!(seen_too_large);
        let cells = netio::cells(&interface(
            "eth0",
            2,
            20,
            NetRate::WarmingUp(NetWarmUp::FirstRead),
        ));
        for cell in &cells[3..=6] {
            assert_eq!(*cell, Value::from(WARMING_UP));
        }
    }

    /// The table lists rows while their charges fit its share of a
    /// snapshot, a prefix in the kernel's order; the interfaces line counts
    /// the rest, and the host total still covers them.
    #[test]
    fn a_large_interface_set_is_listed_up_to_its_share_and_the_rest_are_counted() {
        let interfaces: Vec<NetInterface> = (0..MAX_INTERFACE_ROWS as u32)
            .map(|index| {
                interface(
                    &format!("eth{index}"),
                    index + 1,
                    u64::from(index),
                    measured(1),
                )
            })
            .collect();
        let figure = activity(interfaces);
        let shown = target(&figure);
        let listed = shown.rows.len();
        assert!(listed > 40 && listed < MAX_INTERFACE_ROWS, "{listed}");
        let charged: usize = shown
            .rows
            .iter()
            .map(|(_, value)| match value {
                Value::List(cells) => row_charge(cells),
                other => panic!("{other:?}"),
            })
            .sum();
        assert!(charged <= NETWORK_ROWS_BUDGET_BYTES);
        for (index, (key, _)) in shown.rows.iter().enumerate() {
            assert_eq!(key.name, format!("eth{index}"), "a prefix in order");
        }
        assert!(
            shown.lines.devices.text.contains(&format!(
                "{} not listed in the table, whose share of a client's snapshot is full (still \
                 in the host total where added)",
                MAX_INTERFACE_ROWS - listed
            )),
            "{}",
            shown.lines.devices.text
        );
        assert!(shown.lines.total.text.starts_with(
            "Host network total (1024 interfaces: eth0, eth1, eth2, eth3 and 1020 more)"
        ));
        // Faster rates do not change which rows fit.
        let mut faster = figure.clone().unwrap();
        for interface in &mut faster.interfaces {
            interface.rate = measured(u64::MAX / 2048);
        }
        assert_eq!(target(&Ok(faster)).rows.len(), listed);
    }

    /// The section's nodes and widest rows, encoded, fit its reserve, and so
    /// does what they add to a fresh client's catch-up snapshot.
    #[test]
    fn the_widest_section_fits_its_reserve() {
        let widest_line = Line::new(
            bounded(
                &"\u{20000}".repeat(MAX_SUMMARY_TEXT_BYTES),
                MAX_SUMMARY_TEXT_BYTES,
            ),
            srui_sdk::TextRole::Warning,
        );
        let cells: Vec<Value> = CELL_BYTES
            .iter()
            .map(|limit| Value::String(bounded(&"\u{20000}".repeat(*limit), *limit)))
            .collect();
        let charge = row_charge(&cells);
        assert_eq!(charge, MAX_INTERFACE_ROW_BYTES);
        let rows: Vec<(InterfaceKey, Value)> = (0..NETWORK_ROWS_BUDGET_BYTES / charge)
            .map(|index| {
                (
                    InterfaceKey {
                        identity: Identity::Indexed {
                            ifindex: u32::MAX - index as u32,
                            instance: Some(u64::MAX),
                        },
                        name: format!("i{index}"),
                    },
                    Value::List(cells.clone()),
                )
            })
            .collect();
        let target = Target {
            lines: Lines {
                scope: widest_line.clone(),
                total: widest_line.clone(),
                devices: widest_line,
            },
            rows,
        };
        let (_, model_ops, node_ops) = NetworkView::start(target.clone(), 10_000);
        let encoded = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                srui_protocol::Transaction {
                    base_revision: u64::MAX,
                    new_revision: u64::MAX,
                    priority: u32::MAX,
                    operations: model_ops
                        .iter()
                        .chain(&node_ops)
                        .map(Operation::to_wire)
                        .collect(),
                },
            )),
        });
        assert!(
            encoded <= NETWORK_RESERVE_BYTES,
            "the widest network section encodes to {encoded} bytes, above its \
             {NETWORK_RESERVE_BYTES} byte reserve"
        );
        assert!(
            encoded > NETWORK_RESERVE_BYTES * 8 / 10,
            "measured against a wide section: {encoded}"
        );
        let frame = |session: &Session| {
            let hello = srui_protocol::ClientHello {
                core_version: "0.5.0".to_string(),
                profiles: vec!["org.srui.standard-widgets/1".to_string()],
                limits: None,
                client_instance_id: vec![1, 2, 3],
                client_metadata: Default::default(),
                known_resource_hashes: vec![],
            };
            let snapshot = session
                .bootstrap_fresh_client(&hello)
                .unwrap()
                .snapshot
                .unwrap();
            srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                msg: Some(srui_protocol::srui_message::Msg::Transaction(snapshot)),
            })
        };
        let (session, mut view) = shell();
        let empty = frame(&session);
        view.publish(&session, target).unwrap();
        let wide = frame(&session);
        assert!(wide - empty <= NETWORK_RESERVE_BYTES, "{wide} - {empty}");
        println!(
            "PX-056 network section at its widest: encoded={encoded} snapshot growth={} \
             reserve={NETWORK_RESERVE_BYTES} rows={}",
            wide - empty,
            view.rows().len()
        );
    }
}
