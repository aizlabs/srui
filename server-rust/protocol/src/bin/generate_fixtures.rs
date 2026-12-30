use prost::Message;
use srui_protocol::*;
use std::fs;
use std::path::Path;

fn main() {
    if std::env::var("SRUI_WRITE_FIXTURES").as_deref() != Ok("1") {
        eprintln!(
            "Refusing to overwrite conformance vectors.\n\
             Set SRUI_WRITE_FIXTURES=1 if you intentionally need to regenerate golden bytes."
        );
        std::process::exit(1);
    }

    let out_dir = Path::new("../../protocol/conformance-vectors");
    fs::create_dir_all(out_dir).expect("create conformance-vectors dir");

    // 1. Construct golden NodeRecord
    let node_record = NodeRecord {
        node_id: 42,
        r#type: Some(TypeRef {
            namespace_id: STANDARD_NAMESPACE_ID,
            local_id: StandardNodeType::NodeTypeButton as u32,
        }),
        parent_id: 1,
        child_index: 0,
        properties: vec![
            Property {
                property: Some(PropertyRef {
                    namespace_id: STANDARD_NAMESPACE_ID,
                    local_id: StandardProperty::PropertyLabel as u32,
                }),
                value: Some(Value {
                    value: Some(value::Value::StringValue("Delete".to_string())),
                }),
            },
            Property {
                property: Some(PropertyRef {
                    namespace_id: STANDARD_NAMESPACE_ID,
                    local_id: StandardProperty::PropertyRole as u32,
                }),
                value: Some(Value {
                    value: Some(value::Value::EnumValue(EnumValue {
                        enum_id: 2, // ActionRole
                        value_id: ActionRole::Destructive as u32,
                    })),
                }),
            },
            Property {
                property: Some(PropertyRef {
                    namespace_id: STANDARD_NAMESPACE_ID,
                    local_id: StandardProperty::PropertyEnabled as u32,
                }),
                value: Some(Value {
                    value: Some(value::Value::BoolValue(true)),
                }),
            },
        ],
    };

    let mut node_bytes = Vec::new();
    node_record
        .encode(&mut node_bytes)
        .expect("encode NodeRecord");
    fs::write(out_dir.join("golden_node_record.bin"), &node_bytes)
        .expect("write golden_node_record.bin");
    println!("Wrote golden_node_record.bin ({} bytes)", node_bytes.len());

    // 2. Construct golden Transaction
    let transaction = Transaction {
        base_revision: 104,
        new_revision: 105,
        priority: 1,
        operations: vec![
            Operation {
                op: Some(operation::Op::CreateNode(CreateNodeOp {
                    node: Some(NodeRecord {
                        node_id: 19,
                        r#type: Some(TypeRef {
                            namespace_id: STANDARD_NAMESPACE_ID,
                            local_id: StandardNodeType::NodeTypeText as u32,
                        }),
                        parent_id: 2,
                        child_index: 3,
                        properties: vec![Property {
                            property: Some(PropertyRef {
                                namespace_id: STANDARD_NAMESPACE_ID,
                                local_id: StandardProperty::PropertyText as u32,
                            }),
                            value: Some(Value {
                                value: Some(value::Value::StringValue(
                                    "27 tests passed".to_string(),
                                )),
                            }),
                        }],
                    }),
                })),
            },
            Operation {
                op: Some(operation::Op::SetProperty(SetPropertyOp {
                    node_id: 4,
                    property: Some(PropertyRef {
                        namespace_id: STANDARD_NAMESPACE_ID,
                        local_id: StandardProperty::PropertyValue as u32,
                    }),
                    value: Some(Value {
                        value: Some(value::Value::FloatValue(0.71)),
                    }),
                })),
            },
            Operation {
                op: Some(operation::Op::BatchPropertySet(BatchPropertySetOp {
                    node_id: 19,
                    properties: vec![Property {
                        property: Some(PropertyRef {
                            namespace_id: STANDARD_NAMESPACE_ID,
                            local_id: StandardProperty::PropertyMinimumSize as u32,
                        }),
                        value: Some(Value {
                            value: Some(value::Value::SizeValue(SizeVal {
                                width: 120.0,
                                height: 24.0,
                            })),
                        }),
                    }],
                })),
            },
        ],
    };

    let mut tx_bytes = Vec::new();
    transaction
        .encode(&mut tx_bytes)
        .expect("encode Transaction");
    fs::write(out_dir.join("golden_transaction.bin"), &tx_bytes)
        .expect("write golden_transaction.bin");
    println!("Wrote golden_transaction.bin ({} bytes)", tx_bytes.len());

    // 3. Construct golden Framed SruiMessage
    let framed_message = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(transaction)),
    };
    let framed_bytes = encode_framed(&framed_message).expect("encode framed SruiMessage");
    fs::write(out_dir.join("golden_framed_message.bin"), &framed_bytes)
        .expect("write golden_framed_message.bin");
    println!(
        "Wrote golden_framed_message.bin ({} bytes)",
        framed_bytes.len()
    );

    // 4. Construct golden Framed ServerEventAck (§18.2)
    let event_ack = SruiMessage {
        msg: Some(srui_message::Msg::ServerEventAck(ServerEventAck {
            client_instance_id: b"c17".to_vec(),
            event_id: b"e123".to_vec(),
            last_processed_event_seq: 593,
            status: EventAckStatus::Processed as i32,
            revision_after_effect: 1843,
            reject_reason: String::new(),
            session_id: "s-91c".to_string(),
            settled_event_seq: 593,
        })),
    };
    let event_ack_bytes = encode_framed(&event_ack).expect("encode framed ServerEventAck");
    fs::write(out_dir.join("golden_event_ack.bin"), &event_ack_bytes)
        .expect("write golden_event_ack.bin");
    println!(
        "Wrote golden_event_ack.bin ({} bytes)",
        event_ack_bytes.len()
    );

    // 5. Construct Malformed Fixture: Overlong Varint (11 bytes, exceeds 64-bit 10-byte limit)
    let overlong_varint_bytes = vec![
        0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01,
    ];
    fs::write(
        out_dir.join("malformed_overlong_varint.bin"),
        &overlong_varint_bytes,
    )
    .expect("write malformed_overlong_varint.bin");
    println!(
        "Wrote malformed_overlong_varint.bin ({} bytes)",
        overlong_varint_bytes.len()
    );

    // 6. Construct Malformed Fixture: Truncated Frame (declares 100 bytes length, has only 4)
    let truncated_frame_bytes = vec![0x64, 0x01, 0x02, 0x03, 0x04];
    fs::write(
        out_dir.join("malformed_truncated_frame.bin"),
        &truncated_frame_bytes,
    )
    .expect("write malformed_truncated_frame.bin");
    println!(
        "Wrote malformed_truncated_frame.bin ({} bytes)",
        truncated_frame_bytes.len()
    );

    // 7. Construct golden framed ClientModelRangeRequest (§8, §22.7)
    let range_request = SruiMessage {
        msg: Some(srui_message::Msg::ClientModelRangeRequest(
            ClientModelRangeRequest {
                node_id: 7,
                model_id: 11,
                start_index: 128,
                count: 64,
                observed_revision: 5,
            },
        )),
    };
    let range_bytes = encode_framed(&range_request).expect("encode framed ClientModelRangeRequest");
    fs::write(
        out_dir.join("golden_client_model_range_request.bin"),
        &range_bytes,
    )
    .expect("write golden_client_model_range_request.bin");
    println!(
        "Wrote golden_client_model_range_request.bin ({} bytes)",
        range_bytes.len()
    );

    // 8. Construct golden framed TEXT_EDIT (§18.3, §22.6).
    let text_edit_event = SruiMessage {
        msg: Some(srui_message::Msg::Event(Event {
            client_instance_id: b"client-29".to_vec(),
            event_seq: 29,
            event_id: b"event-text-29".to_vec(),
            observed_revision: 41,
            node_id: 7,
            event_type: Some(TypeRef {
                namespace_id: STANDARD_NAMESPACE_ID,
                local_id: StandardEvent::EventTextEdit as u32,
            }),
            arguments: vec![Property {
                property: Some(PropertyRef {
                    namespace_id: STANDARD_NAMESPACE_ID,
                    local_id: StandardProperty::PropertyText as u32,
                }),
                value: Some(Value {
                    value: Some(value::Value::StringValue("composed text".to_string())),
                }),
            }],
            edit_seq: 3,
        })),
    };
    let text_edit_bytes = encode_framed(&text_edit_event).expect("encode framed TEXT_EDIT event");
    fs::write(out_dir.join("golden_text_edit_event.bin"), &text_edit_bytes)
        .expect("write golden_text_edit_event.bin");
    println!(
        "Wrote golden_text_edit_event.bin ({} bytes)",
        text_edit_bytes.len()
    );

    // 9. Construct protobuf-valid TEXT_EDIT missing its required positive edit_seq.
    let malformed_text_edit = SruiMessage {
        msg: Some(srui_message::Msg::Event(Event {
            client_instance_id: b"client-29".to_vec(),
            event_seq: 30,
            event_id: b"bad-text-zero".to_vec(),
            observed_revision: 41,
            node_id: 7,
            event_type: Some(TypeRef {
                namespace_id: STANDARD_NAMESPACE_ID,
                local_id: StandardEvent::EventTextEdit as u32,
            }),
            arguments: vec![Property {
                property: Some(PropertyRef {
                    namespace_id: STANDARD_NAMESPACE_ID,
                    local_id: StandardProperty::PropertyText as u32,
                }),
                value: Some(Value {
                    value: Some(value::Value::StringValue("rejected text".to_string())),
                }),
            }],
            edit_seq: 0,
        })),
    };
    let malformed_text_edit_bytes =
        encode_framed(&malformed_text_edit).expect("encode malformed framed TEXT_EDIT event");
    fs::write(
        out_dir.join("malformed_text_edit_zero_edit_seq.bin"),
        &malformed_text_edit_bytes,
    )
    .expect("write malformed_text_edit_zero_edit_seq.bin");
    println!(
        "Wrote malformed_text_edit_zero_edit_seq.bin ({} bytes)",
        malformed_text_edit_bytes.len()
    );

    // 10. Construct protobuf-valid ACTIVATE carrying a forbidden edit_seq.
    let malformed_activate = SruiMessage {
        msg: Some(srui_message::Msg::Event(Event {
            client_instance_id: b"client-29".to_vec(),
            event_seq: 31,
            event_id: b"bad-activate-seq".to_vec(),
            observed_revision: 41,
            node_id: 7,
            event_type: Some(TypeRef {
                namespace_id: STANDARD_NAMESPACE_ID,
                local_id: StandardEvent::EventActivate as u32,
            }),
            arguments: Vec::new(),
            edit_seq: 1,
        })),
    };
    let malformed_activate_bytes =
        encode_framed(&malformed_activate).expect("encode malformed framed ACTIVATE event");
    fs::write(
        out_dir.join("malformed_activate_nonzero_edit_seq.bin"),
        &malformed_activate_bytes,
    )
    .expect("write malformed_activate_nonzero_edit_seq.bin");
    println!(
        "Wrote malformed_activate_nonzero_edit_seq.bin ({} bytes)",
        malformed_activate_bytes.len()
    );

    // 11–14. Terminal compatibility envelopes (§21)
    let terminal_data = SruiMessage {
        msg: Some(srui_message::Msg::TerminalData(TerminalData {
            stream_id: 7,
            byte_offset: 4096,
            data: b"pty-ok".to_vec(),
        })),
    };
    let terminal_data_bytes = encode_framed(&terminal_data).expect("encode framed TerminalData");
    fs::write(
        out_dir.join("golden_terminal_data.bin"),
        &terminal_data_bytes,
    )
    .expect("write golden_terminal_data.bin");
    println!(
        "Wrote golden_terminal_data.bin ({} bytes)",
        terminal_data_bytes.len()
    );

    let terminal_input = SruiMessage {
        msg: Some(srui_message::Msg::TerminalInput(TerminalInput {
            stream_id: 7,
            data: b"ls\n".to_vec(),
        })),
    };
    let terminal_input_bytes = encode_framed(&terminal_input).expect("encode framed TerminalInput");
    fs::write(
        out_dir.join("golden_terminal_input.bin"),
        &terminal_input_bytes,
    )
    .expect("write golden_terminal_input.bin");
    println!(
        "Wrote golden_terminal_input.bin ({} bytes)",
        terminal_input_bytes.len()
    );

    let terminal_resize = SruiMessage {
        msg: Some(srui_message::Msg::TerminalResize(TerminalResize {
            stream_id: 7,
            columns: 80,
            rows: 24,
            pixel_width: 1280,
            pixel_height: 720,
        })),
    };
    let terminal_resize_bytes =
        encode_framed(&terminal_resize).expect("encode framed TerminalResize");
    fs::write(
        out_dir.join("golden_terminal_resize.bin"),
        &terminal_resize_bytes,
    )
    .expect("write golden_terminal_resize.bin");
    println!(
        "Wrote golden_terminal_resize.bin ({} bytes)",
        terminal_resize_bytes.len()
    );

    let terminal_resync = SruiMessage {
        msg: Some(srui_message::Msg::TerminalResyncRequired(
            TerminalResyncRequired {
                stream_id: 7,
                requested_offset: 100,
                retained_from_offset: 64,
                resume_at_offset: 240,
                reason: TerminalResyncReason::RetentionLoss as i32,
            },
        )),
    };
    let terminal_resync_bytes =
        encode_framed(&terminal_resync).expect("encode framed TerminalResyncRequired");
    fs::write(
        out_dir.join("golden_terminal_resync_required.bin"),
        &terminal_resync_bytes,
    )
    .expect("write golden_terminal_resync_required.bin");
    println!(
        "Wrote golden_terminal_resync_required.bin ({} bytes)",
        terminal_resync_bytes.len()
    );

    // 15. Protobuf-valid TERMINAL_INPUT carrying no payload: forbidden by §21 (the
    // server must never enqueue an empty write onto a PTY master).
    let malformed_terminal_input = SruiMessage {
        msg: Some(srui_message::Msg::TerminalInput(TerminalInput {
            stream_id: 20,
            data: Vec::new(),
        })),
    };
    let malformed_terminal_input_bytes =
        encode_framed(&malformed_terminal_input).expect("encode malformed framed TerminalInput");
    fs::write(
        out_dir.join("malformed_terminal_input_empty.bin"),
        &malformed_terminal_input_bytes,
    )
    .expect("write malformed_terminal_input_empty.bin");
    println!(
        "Wrote malformed_terminal_input_empty.bin ({} bytes)",
        malformed_terminal_input_bytes.len()
    );

    // 16. Protobuf-valid TERMINAL_DATA carrying no payload: forbidden by §21 (an empty
    // frame advances no offset and must be rejected instead of silently applied).
    let malformed_terminal_data = SruiMessage {
        msg: Some(srui_message::Msg::TerminalData(TerminalData {
            stream_id: 20,
            byte_offset: 4096,
            data: Vec::new(),
        })),
    };
    let malformed_terminal_data_bytes =
        encode_framed(&malformed_terminal_data).expect("encode malformed framed TerminalData");
    fs::write(
        out_dir.join("malformed_terminal_data_empty.bin"),
        &malformed_terminal_data_bytes,
    )
    .expect("write malformed_terminal_data_empty.bin");
    println!(
        "Wrote malformed_terminal_data_empty.bin ({} bytes)",
        malformed_terminal_data_bytes.len()
    );

    // 17–20. Multi-envelope snapshot delivery (PX-004-G01 extension; §26): the client's staging bound, the
    // decisions that announce a split snapshot, and the refusal of an undeliverable one.
    for (name, message) in snapshot_framing_vectors() {
        let bytes = encode_framed(&message).expect("encode framed snapshot-framing vector");
        fs::write(out_dir.join(name), &bytes).expect("write snapshot-framing vector");
        println!("Wrote {name} ({} bytes)", bytes.len());
    }

    // 21–23. Protobuf-valid transactions whose standard `shortcut` (property 31) is outside the
    // closed canonical grammar (PX-016-G01; §4 inv. 13, §26). Every decode path refuses them
    // before any store sees them.
    for (name, shortcut) in malformed_shortcut_vectors() {
        let message = SruiMessage {
            msg: Some(srui_message::Msg::Transaction(Transaction {
                base_revision: 7,
                new_revision: 8,
                priority: 0,
                operations: vec![Operation {
                    op: Some(operation::Op::SetProperty(SetPropertyOp {
                        node_id: 2,
                        property: Some(PropertyRef {
                            namespace_id: STANDARD_NAMESPACE_ID,
                            local_id: StandardProperty::PropertyShortcut as u32,
                        }),
                        value: Some(Value {
                            value: Some(value::Value::StringValue(shortcut.to_string())),
                        }),
                    })),
                }],
            })),
        };
        let bytes = encode_framed(&message).expect("encode framed malformed shortcut vector");
        fs::write(out_dir.join(name), &bytes).expect("write malformed shortcut vector");
        println!("Wrote {name} ({} bytes)", bytes.len());
    }

    // 24–25. The standard Split container (PX-070-G02; §4 inv. 13, §26).
    for (name, message) in malformed_split_vectors() {
        let bytes = encode_framed(&message).expect("encode framed malformed split vector");
        fs::write(out_dir.join(name), &bytes).expect("write malformed split vector");
        println!("Wrote {name} ({} bytes)", bytes.len());
    }

    // 26–30. Per-column units and sensitivity of a Table or Tree (PX-094-G01; §4 inv. 13, §8).
    for (name, message) in malformed_column_metadata_vectors() {
        let bytes = encode_framed(&message).expect("encode framed malformed column vector");
        fs::write(out_dir.join(name), &bytes).expect("write malformed column vector");
        println!("Wrote {name} ({} bytes)", bytes.len());
    }

    // 31–32. The shell command strips and the `icon` property (PX-016-G02; §4 inv. 13).
    for (name, message) in malformed_shell_vectors() {
        let bytes = encode_framed(&message).expect("encode framed malformed shell vector");
        fs::write(out_dir.join(name), &bytes).expect("write malformed shell vector");
        println!("Wrote {name} ({} bytes)", bytes.len());
    }
}

fn string_value(text: &str) -> Value {
    Value {
        value: Some(value::Value::StringValue(text.to_string())),
    }
}

fn enum_value(enum_id: StandardEnum, value_id: u32) -> Value {
    Value {
        value: Some(value::Value::EnumValue(EnumValue {
            enum_id: enum_id as u32,
            value_id,
        })),
    }
}

fn list_value(values: Vec<Value>) -> Value {
    Value {
        value: Some(value::Value::ListValue(ValueList { values })),
    }
}

fn set_property_transaction(property: StandardProperty, value: Value) -> SruiMessage {
    SruiMessage {
        msg: Some(srui_message::Msg::Transaction(Transaction {
            base_revision: 7,
            new_revision: 8,
            priority: 0,
            operations: vec![Operation {
                op: Some(operation::Op::SetProperty(SetPropertyOp {
                    node_id: 2,
                    property: standard_property(property),
                    value: Some(value),
                })),
            }],
        })),
    }
}

/// Malformed `column_units` / `column_sensitivities` vectors (PX-094-G01):
///
/// - `malformed_column_units_unknown_token.bin`: entry 1 is `bits_per_second`, outside the closed
///   unit set (refused at decode);
/// - `malformed_column_units_non_string_entry.bin`: entry 1 is an unsigned integer (decode);
/// - `malformed_column_sensitivities_unknown_value.bin`: entry 1 is `ColumnSensitivity` value 3,
///   which the enum does not define (decode);
/// - `malformed_column_sensitivities_not_a_list.bin`: a bare `sensitive` token, not a list
///   (decode);
/// - `malformed_column_units_length_mismatch.bin`: creates a Surface and a Table with three
///   `columns` and three `column_units`, then sets `columns` alone to two entries. It decodes (a
///   stateless decoder cannot know the node's other properties); applying it refuses operation 2
///   with `column_metadata_length_mismatch`, committing nothing.
fn malformed_column_metadata_vectors() -> [(&'static str, SruiMessage); 5] {
    let units = StandardProperty::PropertyColumnUnits;
    let sensitivities = StandardProperty::PropertyColumnSensitivities;
    let sensitivity = StandardEnum::EnumColumnSensitivity;
    let unknown_token = set_property_transaction(
        units,
        list_value(vec![string_value("none"), string_value("bits_per_second")]),
    );
    let non_string = set_property_transaction(
        units,
        list_value(vec![
            string_value("none"),
            Value {
                value: Some(value::Value::UintValue(3)),
            },
        ]),
    );
    let unknown_value = set_property_transaction(
        sensitivities,
        list_value(vec![enum_value(sensitivity, 1), enum_value(sensitivity, 3)]),
    );
    let not_a_list = set_property_transaction(sensitivities, enum_value(sensitivity, 2));

    let three = |make: fn(&str) -> Value, a: &str, b: &str, c: &str| {
        list_value(vec![make(a), make(b), make(c)])
    };
    let mut table = create_node_op(2, StandardNodeType::NodeTypeTable, 1);
    if let Some(operation::Op::CreateNode(CreateNodeOp {
        node: Some(record), ..
    })) = table.op.as_mut()
    {
        record.properties = vec![
            Property {
                property: standard_property(StandardProperty::PropertyColumns),
                value: Some(three(string_value, "Command", "PID", "CPU")),
            },
            Property {
                property: standard_property(units),
                value: Some(three(string_value, "none", "none", "percent")),
            },
        ];
    }
    let mismatch = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(Transaction {
            base_revision: 0,
            new_revision: 1,
            priority: 0,
            operations: vec![
                create_node_op(1, StandardNodeType::NodeTypeSurface, 0),
                table,
                Operation {
                    op: Some(operation::Op::SetProperty(SetPropertyOp {
                        node_id: 2,
                        property: standard_property(StandardProperty::PropertyColumns),
                        value: Some(list_value(vec![
                            string_value("Command"),
                            string_value("PID"),
                        ])),
                    })),
                },
            ],
        })),
    };
    [
        ("malformed_column_units_unknown_token.bin", unknown_token),
        ("malformed_column_units_non_string_entry.bin", non_string),
        (
            "malformed_column_sensitivities_unknown_value.bin",
            unknown_value,
        ),
        ("malformed_column_sensitivities_not_a_list.bin", not_a_list),
        ("malformed_column_units_length_mismatch.bin", mismatch),
    ]
}

fn standard_property(id: StandardProperty) -> Option<PropertyRef> {
    Some(PropertyRef {
        namespace_id: STANDARD_NAMESPACE_ID,
        local_id: id as u32,
    })
}

fn create_node_op(node_id: u64, node_type: StandardNodeType, parent_id: u64) -> Operation {
    Operation {
        op: Some(operation::Op::CreateNode(CreateNodeOp {
            node: Some(NodeRecord {
                node_id,
                r#type: Some(TypeRef {
                    namespace_id: STANDARD_NAMESPACE_ID,
                    local_id: node_type as u32,
                }),
                parent_id,
                // u32::MAX means "append" (no explicit child index).
                child_index: u32::MAX,
                properties: Vec::new(),
            }),
        })),
    }
}

/// Malformed `Split` vectors (PX-070-G02):
///
/// - `malformed_split_axis_unknown_value.bin` sets `split_axis` to `SplitAxis` value 3, which the
///   enum does not define; every decode path refuses it.
/// - `malformed_split_ninth_pane.bin` creates a Surface, a Split under it and nine Text panes.
///   It is protobuf-valid and decodes (a stateless decoder cannot know a parent's type); applying
///   it refuses the ninth pane (operation 10) with `max_split_panes_exceeded`, committing nothing.
fn malformed_split_vectors() -> [(&'static str, SruiMessage); 2] {
    let unknown_axis = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(Transaction {
            base_revision: 7,
            new_revision: 8,
            priority: 0,
            operations: vec![Operation {
                op: Some(operation::Op::SetProperty(SetPropertyOp {
                    node_id: 2,
                    property: standard_property(StandardProperty::PropertySplitAxis),
                    value: Some(Value {
                        value: Some(value::Value::EnumValue(EnumValue {
                            enum_id: StandardEnum::EnumSplitAxis as u32,
                            value_id: 3,
                        })),
                    }),
                })),
            }],
        })),
    };
    // NodeRecord parent_id 0 means "no parent" (a root).
    let mut operations = vec![
        create_node_op(1, StandardNodeType::NodeTypeSurface, 0),
        create_node_op(2, StandardNodeType::NodeTypeSplit, 1),
    ];
    operations.extend((3..=11).map(|id| create_node_op(id, StandardNodeType::NodeTypeText, 2)));
    let ninth_pane = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(Transaction {
            base_revision: 0,
            new_revision: 1,
            priority: 0,
            operations,
        })),
    };
    [
        ("malformed_split_axis_unknown_value.bin", unknown_axis),
        ("malformed_split_ninth_pane.bin", ninth_pane),
    ]
}

/// Malformed shell vectors (PX-016-G02):
///
/// - `malformed_icon_unknown_value.bin` sets `icon` to `Icon` value 14, which the enum does not
///   define; every decode path refuses it.
/// - `malformed_menu_without_placement.bin` creates a Surface, a Row under it and a Menu under
///   the Row. It is protobuf-valid and decodes (a stateless decoder cannot know a parent's type);
///   applying it refuses the Menu (operation 2) with `menu_placement_not_admitted`, committing
///   nothing.
fn malformed_shell_vectors() -> [(&'static str, SruiMessage); 2] {
    let unknown_icon = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(Transaction {
            base_revision: 7,
            new_revision: 8,
            priority: 0,
            operations: vec![Operation {
                op: Some(operation::Op::SetProperty(SetPropertyOp {
                    node_id: 2,
                    property: standard_property(StandardProperty::PropertyIcon),
                    value: Some(enum_value(StandardEnum::EnumIcon, 14)),
                })),
            }],
        })),
    };
    // NodeRecord parent_id 0 means "no parent" (a root).
    let misplaced_menu = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(Transaction {
            base_revision: 0,
            new_revision: 1,
            priority: 0,
            operations: vec![
                create_node_op(1, StandardNodeType::NodeTypeSurface, 0),
                create_node_op(2, StandardNodeType::NodeTypeRow, 1),
                create_node_op(3, StandardNodeType::NodeTypeMenu, 2),
            ],
        })),
    };
    [
        ("malformed_icon_unknown_value.bin", unknown_icon),
        ("malformed_menu_without_placement.bin", misplaced_menu),
    ]
}

/// Malformed `shortcut` values: over-length (33 bytes), an unknown token, a duplicate modifier.
fn malformed_shortcut_vectors() -> [(&'static str, &'static str); 3] {
    [
        (
            "malformed_shortcut_over_length.bin",
            "primary+shift+alt+page_down+xxxxx",
        ),
        ("malformed_shortcut_unknown_token.bin", "cmd+r"),
        (
            "malformed_shortcut_duplicate_modifier.bin",
            "primary+primary+r",
        ),
    ]
}

/// Authored messages for the snapshot-framing golden vectors (PX-004-G01 extension; §26).
///
/// `protocol/tests/conformance_test.rs` re-authors the same messages and asserts they encode to
/// the committed bytes.
fn snapshot_framing_vectors() -> [(&'static str, SruiMessage); 4] {
    [
        (
            "golden_snapshot_parts_client_hello.bin",
            SruiMessage {
                msg: Some(srui_message::Msg::ClientHello(ClientHello {
                    core_version: "0.5.0".to_string(),
                    profiles: vec!["org.srui.standard-widgets/1".to_string()],
                    limits: Some(ClientLimits {
                        max_frame_size: 16_777_216,
                        max_snapshot_parts: 16,
                        ..ClientLimits::default()
                    }),
                    client_instance_id: b"c17".to_vec(),
                    client_metadata: Default::default(),
                    known_resource_hashes: vec![],
                })),
            },
        ),
        (
            "golden_snapshot_parts_welcome.bin",
            SruiMessage {
                msg: Some(srui_message::Msg::ServerWelcome(ServerWelcome {
                    core_version: "0.5.0".to_string(),
                    required_profiles: vec!["org.srui.standard-widgets/1".to_string()],
                    optional_profiles: vec![],
                    session_id: "abc".to_string(),
                    initial_revision: 17,
                    extension_namespaces: vec![ExtensionNamespaceMapping {
                        extension_uri: "org.srui.standard-widgets".to_string(),
                        namespace_id: 0,
                    }],
                    limits: None,
                    snapshot_parts: 2,
                })),
            },
        ),
        (
            "golden_snapshot_parts_resync_required.bin",
            SruiMessage {
                msg: Some(srui_message::Msg::ServerResyncRequired(
                    ServerResyncRequired {
                        session_id: "abc".to_string(),
                        snapshot_revision: 2210,
                        reason: "journal_gap".to_string(),
                        continuity: SessionContinuity::SameSession as i32,
                        last_processed_event_seq: 593,
                        discarded_text_edits: vec![],
                        required_profiles: vec!["org.srui.standard-widgets/1".to_string()],
                        optional_profiles: vec![],
                        extension_namespaces: vec![ExtensionNamespaceMapping {
                            extension_uri: "org.srui.standard-widgets".to_string(),
                            namespace_id: 0,
                        }],
                        snapshot_parts: 3,
                    },
                )),
            },
        ),
        (
            "golden_handshake_refused.bin",
            SruiMessage {
                msg: Some(srui_message::Msg::ServerHandshakeRefused(
                    ServerHandshakeRefused {
                        reason: HandshakeRefusalReason::SnapshotUndeliverable as i32,
                        detail: "snapshot needs 2 envelopes; client stages at most 1".to_string(),
                    },
                )),
            },
        ),
    ]
}
