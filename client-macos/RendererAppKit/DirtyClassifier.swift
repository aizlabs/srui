import SemanticModel

public enum DirtyClassification: Equatable, Sendable {
    case contentOnly(nodeID: NodeId, property: PropertyRef)
    case appearanceRole(nodeID: NodeId, property: PropertyRef)
    case layoutAffecting(nodeID: NodeId, property: PropertyRef)
    case accessibilityOnly(nodeID: NodeId, property: PropertyRef)
    case resourceArrival(nodeID: NodeId, property: PropertyRef)
    /// Replica-only metadata the renderer draws nothing from (`column_sensitivities`,
    /// PX-094-G01): no view is rebuilt or touched.
    case metadataOnly(nodeID: NodeId, property: PropertyRef)
    case modelContent(modelID: ModelId)
    case structureAffecting(operation: Operation)

    public var isStructureAffecting: Bool {
        if case .structureAffecting = self { return true }
        return false
    }
}

/// Conservative §23 dirty classification. Scalar node properties and model content mutations
/// remain eligible for in-place mutation; graph mutations and model creation take the structural path.
public enum DirtyClassifier {
    public static func classify(_ operation: Operation) -> [DirtyClassification] {
        switch operation {
        case .setProperty(let nodeID, let property, _),
             .clearProperty(let nodeID, let property):
            // A Split's `split_axis` re-lays out its panes on the other axis (PX-070-G02, §22.4).
            // The store admits it only on a Split, so this names that Split's operation alone.
            if property == .splitAxis {
                return [.structureAffecting(operation: operation)]
            }
            return [classify(nodeID: nodeID, property: property)]

        case .batchPropertySet(let nodeID, let properties):
            return properties.map {
                $0.property == .splitAxis
                    ? .structureAffecting(operation: operation)
                    : classify(nodeID: nodeID, property: $0.property)
            }

        case .modelInsert(let id, _, _),
             .modelDelete(let id, _, _, _),
             .modelUpdate(let id, _, _),
             .modelResetRange(let id, _, _, _):
            return [.modelContent(modelID: id)]

        case .createNode,
             .deleteNode,
             .moveNode,
             .reorderChildren,
             .createModel:
            return [.structureAffecting(operation: operation)]
        }
    }

    public static func classify(_ transaction: Transaction) -> [DirtyClassification] {
        transaction.operations.flatMap(classify)
    }

    private static func classify(
        nodeID: NodeId,
        property: PropertyRef
    ) -> DirtyClassification {
        switch property {
        // `icon` restyles the existing Button or Toggle (PX-016-G02; §23).
        case .role, .presentationHint, .validationState, .icon:
            return .appearanceRole(nodeID: nodeID, property: property)

        case .visibility,
             .horizontalAlignment,
             .verticalAlignment,
             .grow,
             .shrink,
             .minimumSize,
             .maximumSize,
             .preferredSize,
             .spacingRole,
             .paddingRole:
            return .layoutAffecting(nodeID: nodeID, property: property)

        case .accessibleDescription, .valueDescription, .actions:
            return .accessibilityOnly(nodeID: nodeID, property: property)

        // A shortcut rebinds the handle's key equivalent and its tooltip/help in place; it never
        // changes the view tree (PX-016-G01; §7.7, §22.8, §23).
        case .shortcut:
            return .accessibilityOnly(nodeID: nodeID, property: property)

        case .resource:
            return .resourceArrival(nodeID: nodeID, property: property)

        // A column's unit makes it numeric: its cells and heading are right-aligned with
        // tabular figures, restyled in place (PX-073-G15; §8, §23). No cell text, heading text,
        // selection or scroll position changes.
        case .columnUnits:
            return .appearanceRole(nodeID: nodeID, property: property)

        // Column sensitivity is kept by the replica for local client commands (export);
        // setting, changing or clearing it changes nothing drawn (PX-094-G01; §8, §23).
        case .columnSensitivities:
            return .metadataOnly(nodeID: nodeID, property: property)

        default:
            return .contentOnly(nodeID: nodeID, property: property)
        }
    }
}
