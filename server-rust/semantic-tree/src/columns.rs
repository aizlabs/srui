//! Per-column metadata of a `Table` or `Tree`: units and sensitivity (§4 inv. 13, §6.3, §8, §26).
//!
//! Two optional standard properties, each a list parallel to `columns` (property 29), admitted
//! only on `Table` and `Tree` (PX-094-G01, user decision 2026-12-18, option C):
//!
//! - property 36 `column_units`: one unit token per column from the closed set [`ColumnUnit`]
//!   (the metrics profile's spellings where they overlap; no free-text unit);
//! - property 37 `column_sensitivities`: one `ColumnSensitivity` (enum 14) value per column,
//!   `public` or `sensitive`.
//!
//! A non-list value, a wrong entry kind, an unknown unit token or a value outside
//! `ColumnSensitivity` is refused at decode ([`crate::value::wire::validate_decoded_property`]) and
//! at apply, with the same rules, order and messages as the Swift replica
//! (`client-macos/SemanticModel/ColumnMetadata.swift`). While `columns` and either list are both
//! present at the end of a commit their lengths are equal; the store checks that after the last
//! operation of a transaction that touches the node's `columns`, `column_units` or
//! `column_sensitivities`, so a commit that changes `columns` alone to another length is refused
//! (never silently invalidated). Both are §26-bounded like `columns`: by `max_list_elements`.
//!
//! Neither carries rendering: they are metadata a local client command (export) reads. A
//! collection without them is *undeclared* for every column ([`column_metadata`]), never public.

use crate::ids::{PropertyRef, StandardColumnSensitivity, TypeRef};
use crate::store::Node;
use crate::value::Value;
use std::fmt;

/// Registry id of the `ColumnSensitivity` enum (protocol/registry.yaml `enums[].id`).
pub const COLUMN_SENSITIVITY_ENUM_ID: u32 = 14;

/// The closed unit set of `column_units`, in registry order (§8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnUnit {
    /// Text and identifiers: no numeric unit.
    None,
    /// A dimensionless count.
    Count,
    /// Bytes.
    Bytes,
    /// Bytes per second.
    BytesPerSecond,
    /// Percent.
    Percent,
    /// Seconds.
    Seconds,
    /// Milliseconds.
    Milliseconds,
    /// Hertz.
    Hertz,
    /// Watts.
    Watts,
    /// Degrees Celsius.
    DegreesCelsius,
}

impl ColumnUnit {
    /// Every unit, in registry order.
    pub const ALL: [Self; 10] = [
        Self::None,
        Self::Count,
        Self::Bytes,
        Self::BytesPerSecond,
        Self::Percent,
        Self::Seconds,
        Self::Milliseconds,
        Self::Hertz,
        Self::Watts,
        Self::DegreesCelsius,
    ];

    /// The wire token.
    pub const fn token(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Count => "count",
            Self::Bytes => "bytes",
            Self::BytesPerSecond => "bytes_per_second",
            Self::Percent => "percent",
            Self::Seconds => "seconds",
            Self::Milliseconds => "milliseconds",
            Self::Hertz => "hertz",
            Self::Watts => "watts",
            Self::DegreesCelsius => "degrees_celsius",
        }
    }

    /// Parses an exact wire token; anything else (case, spacing, free text) is `None`.
    pub fn from_token(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.token() == token)
    }
}

impl fmt::Display for ColumnUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.token())
    }
}

impl From<ColumnUnit> for Value {
    fn from(unit: ColumnUnit) -> Self {
        Value::String(unit.token().to_string())
    }
}

/// Why a `column_units` value is refused (§4 inv. 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnUnitsError {
    /// The value is not a list.
    NotAList,
    /// Entry `index` is not a string.
    NotAString { index: usize },
    /// Entry `index` is a string outside the closed unit set.
    UnknownToken { index: usize },
}

impl fmt::Display for ColumnUnitsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The Swift replica formats the same text, byte for byte (malformed vectors compare it).
        // The offending token is never echoed: it may be up to the §26 string limit long.
        match self {
            Self::NotAList => write!(
                f,
                "column_units must be a list of unit tokens, got a non-list value"
            ),
            Self::NotAString { index } => {
                write!(f, "column_units entry {index} must be a unit token string")
            }
            Self::UnknownToken { index } => write!(
                f,
                "column_units entry {index} is not a unit token (none, count, bytes, \
                 bytes_per_second, percent, seconds, milliseconds, hertz, watts, degrees_celsius)"
            ),
        }
    }
}

impl std::error::Error for ColumnUnitsError {}

/// Why a `column_sensitivities` value is refused (§4 inv. 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnSensitivitiesError {
    /// The value is not a list.
    NotAList,
    /// Entry `index` is not an enum token.
    NotAnEnumValue { index: usize },
    /// Entry `index` is an enum token outside `ColumnSensitivity`.
    UnknownValue {
        index: usize,
        enum_id: u32,
        value_id: u32,
    },
}

impl fmt::Display for ColumnSensitivitiesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The Swift replica formats the same text, byte for byte (malformed vectors compare it).
        let expected = "must be ColumnSensitivity public (14:1) or sensitive (14:2)";
        match self {
            Self::NotAList => write!(
                f,
                "column_sensitivities must be a list of ColumnSensitivity values, got a non-list value"
            ),
            Self::NotAnEnumValue { index } => write!(
                f,
                "column_sensitivities entry {index} {expected}, got a non-enum value"
            ),
            Self::UnknownValue {
                index,
                enum_id,
                value_id,
            } => write!(
                f,
                "column_sensitivities entry {index} {expected}, got enum {enum_id} value {value_id}"
            ),
        }
    }
}

impl std::error::Error for ColumnSensitivitiesError {}

/// Returns `true` for the node types that admit `column_units` and `column_sensitivities`.
pub fn admits_column_metadata(node_type: TypeRef) -> bool {
    node_type == TypeRef::TABLE || node_type == TypeRef::TREE
}

/// Returns `true` for `column_units` and `column_sensitivities`.
pub fn is_column_metadata_property(property: PropertyRef) -> bool {
    property == PropertyRef::COLUMN_UNITS || property == PropertyRef::COLUMN_SENSITIVITIES
}

/// Returns `true` for `columns`, `column_units` and `column_sensitivities`: the properties whose
/// lengths are compared at the end of a commit.
pub fn affects_column_metadata_length(property: PropertyRef) -> bool {
    property == PropertyRef::COLUMNS || is_column_metadata_property(property)
}

/// Which of a node's column properties one commit set or cleared (§8, §12.1).
///
/// `created` means the commit created the node, which counts as setting every property. When
/// the commit sets or clears `columns` on a node that, after the commit, holds `column_units` or
/// `column_sensitivities`, it must also set or clear each list it holds: otherwise the lists would
/// keep their old positions under a reordered or renamed `columns`, and a sensitive column could
/// read as public (verification finding F1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColumnTouch {
    /// The commit created the node.
    pub created: bool,
    /// The commit set or cleared `columns`.
    pub columns: bool,
    /// The commit set or cleared `column_units`.
    pub units: bool,
    /// The commit set or cleared `column_sensitivities`.
    pub sensitivities: bool,
}

impl ColumnTouch {
    /// Records that `property` was set or cleared; other properties are ignored.
    pub fn note(&mut self, property: PropertyRef) {
        if property == PropertyRef::COLUMNS {
            self.columns = true;
        } else if property == PropertyRef::COLUMN_UNITS {
            self.units = true;
        } else if property == PropertyRef::COLUMN_SENSITIVITIES {
            self.sensitivities = true;
        }
    }

    /// Combines the touches of two operations on the same node.
    pub fn merge(&mut self, other: Self) {
        self.created |= other.created;
        self.columns |= other.columns;
        self.units |= other.units;
        self.sensitivities |= other.sensitivities;
    }

    /// Whether the commit restated `property` (set it, cleared it, or created the node).
    pub fn restates(self, property: PropertyRef) -> bool {
        self.created
            || (property == PropertyRef::COLUMN_UNITS && self.units)
            || (property == PropertyRef::COLUMN_SENSITIVITIES && self.sensitivities)
    }
}

/// The registry name of a column metadata property, for error messages.
pub fn column_metadata_property_name(property: PropertyRef) -> &'static str {
    if property == PropertyRef::COLUMN_UNITS {
        "column_units"
    } else {
        "column_sensitivities"
    }
}

/// Parses a `column_units` value: a list of tokens from the closed unit set.
pub fn parse_column_units(value: &Value) -> Result<Vec<ColumnUnit>, ColumnUnitsError> {
    let Value::List(entries) = value else {
        return Err(ColumnUnitsError::NotAList);
    };
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let Value::String(token) = entry else {
                return Err(ColumnUnitsError::NotAString { index });
            };
            ColumnUnit::from_token(token).ok_or(ColumnUnitsError::UnknownToken { index })
        })
        .collect()
}

/// Parses a `column_sensitivities` value: a list of `ColumnSensitivity` tokens.
pub fn parse_column_sensitivities(
    value: &Value,
) -> Result<Vec<StandardColumnSensitivity>, ColumnSensitivitiesError> {
    let Value::List(entries) = value else {
        return Err(ColumnSensitivitiesError::NotAList);
    };
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let Value::EnumToken(token) = entry else {
                return Err(ColumnSensitivitiesError::NotAnEnumValue { index });
            };
            StandardColumnSensitivity::try_from(*token).map_err(|()| {
                ColumnSensitivitiesError::UnknownValue {
                    index,
                    enum_id: token.enum_id,
                    value_id: token.value_id,
                }
            })
        })
        .collect()
}

/// Parses either column metadata property, reporting the refusal as text (§4 inv. 13).
///
/// Any other property is `Ok`.
pub fn check_column_metadata_value(property: PropertyRef, value: &Value) -> Result<(), String> {
    if property == PropertyRef::COLUMN_UNITS {
        parse_column_units(value)
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else if property == PropertyRef::COLUMN_SENSITIVITIES {
        parse_column_sensitivities(value)
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

/// What a collection declares about one column. `None` means *undeclared*: never `none` and
/// never public.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnMetadata {
    /// The column's unit, or `None` when undeclared.
    pub unit: Option<ColumnUnit>,
    /// The column's sensitivity, or `None` when undeclared (to be treated as not public).
    pub sensitivity: Option<StandardColumnSensitivity>,
}

/// One [`ColumnMetadata`] per column of a `Table` or `Tree`.
///
/// The column count is the length of `columns`, or, without `columns`, of the longer metadata
/// list. A list that is absent (or that a store would refuse) leaves every column undeclared for
/// that field. Any other node type has no columns.
pub fn column_metadata(node: &Node) -> Vec<ColumnMetadata> {
    if !admits_column_metadata(node.node_type) {
        return Vec::new();
    }
    let units = node
        .get_property(PropertyRef::COLUMN_UNITS)
        .and_then(|value| parse_column_units(value).ok());
    let sensitivities = node
        .get_property(PropertyRef::COLUMN_SENSITIVITIES)
        .and_then(|value| parse_column_sensitivities(value).ok());
    let count = node
        .get_property(PropertyRef::COLUMNS)
        .and_then(Value::as_list)
        .map(<[Value]>::len)
        .unwrap_or_else(|| {
            let units = units.as_ref().map_or(0, Vec::len);
            let sensitivities = sensitivities.as_ref().map_or(0, Vec::len);
            units.max(sensitivities)
        });
    (0..count)
        .map(|column| ColumnMetadata {
            unit: units.as_ref().and_then(|u| u.get(column).copied()),
            sensitivity: sensitivities.as_ref().and_then(|s| s.get(column).copied()),
        })
        .collect()
}
