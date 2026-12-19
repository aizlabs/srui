//
// ClientProfileOffer.swift
// Session
//
// The profiles this generic client offers in CLIENT_HELLO and CLIENT_RESUME (§15), and the
// launch option that takes an optional one out of that offer (PX-073-G05).
//
// Spec sections implemented:
// - §15 Capability negotiation: the active set is the server's required profiles plus the
//   intersection of its optional profiles with the client's offer. A profile left out of the offer
//   is therefore not active: the server serves this client as one that does not implement it, and
//   the client's own negotiation (`CapabilitySet.negotiate`, on the same offer) never enables it.
// - §11.1 Fallback rule: a client without an extension profile is a base client for it and renders
//   the server's Standard Widget fallback. Declining `io.github.aizlabs.srui.metrics/1` is how a
//   person runs the shipped client on the numeric fallback (dashboard.md §11.3, VoiceOver).
// - §4 inv. 13: a decline that cannot be honoured is refused explicitly, never ignored: a
//   malformed name, the Standard Widget profile every session requires (§7, §15), or a profile
//   this client does not offer.
//
// The option is local to one launch: nothing is persisted and nothing reaches the protocol except
// the smaller `profiles` list. No protocol, registry or server semantics change.
//

import Foundation
import Metrics
import SemanticModel

public enum ClientProfileOffer {
    /// Every profile this client implements, offered by default (§15).
    public static let implemented: CapabilitySet = [
        Profile.standardWidgetsV1, Profile.terminalV1, MetricsProfile.profileV1,
    ]

    /// The launch option, repeatable: `--decline-profile NAME/VERSION`.
    public static let declineOption = "--decline-profile"

    public enum DeclineError: Error, Equatable, Sendable, CustomStringConvertible {
        /// `--decline-profile` without a following value.
        case missingValue
        /// Not a canonical `NAME/VERSION` (§6.4), or the unsupported `--decline-profile=VALUE` form.
        case malformed(String)
        /// The Standard Widget profile, which every session requires (§7, §15).
        case required(String)
        /// A profile this client does not offer, so declining it could not change anything.
        case notOffered(String, offered: [String])

        public var description: String {
            switch self {
            case .missingValue:
                return "\(ClientProfileOffer.declineOption) needs a profile NAME/VERSION"
            case .malformed(let value):
                return "\(ClientProfileOffer.declineOption): \"\(value)\" is not a profile NAME/VERSION "
                    + "(write \(ClientProfileOffer.declineOption) NAME/VERSION)"
            case .required(let value):
                return "\(ClientProfileOffer.declineOption): \(value) is required by every SRUI session and cannot be declined"
            case .notOffered(let value, let offered):
                return "\(ClientProfileOffer.declineOption): this client does not offer \(value); "
                    + "it offers \(offered.joined(separator: ", "))"
            }
        }
    }

    /// `offered` without each profile in `declined`, which must be canonical `NAME/VERSION`
    /// strings naming optional profiles that `offered` contains. Declining one twice is the same
    /// as declining it once.
    public static func declining(
        _ declined: [String],
        from offered: CapabilitySet = implemented
    ) throws -> CapabilitySet {
        var remaining = offered
        for value in declined {
            guard let profile = try? Profile.parse(value), profile.description == value else {
                throw DeclineError.malformed(value)
            }
            guard profile.name != StandardProfiles.standardWidgets else {
                throw DeclineError.required(value)
            }
            guard offered.contains(profile) else {
                throw DeclineError.notOffered(value, offered: offered.toStringArray())
            }
            remaining.remove(profile)
        }
        return remaining
    }

    /// The values of every `--decline-profile NAME/VERSION` in a launch's arguments (the first,
    /// the executable, is skipped); other arguments are left to their own parser.
    public static func declinedValues(inLaunchArguments arguments: [String]) throws -> [String] {
        var values: [String] = []
        var index = arguments.index(after: arguments.startIndex)
        while index < arguments.endIndex {
            let argument = arguments[index]
            if argument.hasPrefix(declineOption + "=") {
                throw DeclineError.malformed(argument)
            }
            if argument == declineOption {
                let next = arguments.index(after: index)
                guard next < arguments.endIndex else { throw DeclineError.missingValue }
                values.append(arguments[next])
                index = arguments.index(after: next)
                continue
            }
            index = arguments.index(after: index)
        }
        return values
    }

    /// The offer for one launch: `offered` without every profile its arguments decline.
    public static func fromLaunchArguments(
        _ arguments: [String],
        offered: CapabilitySet = implemented
    ) throws -> CapabilitySet {
        try declining(declinedValues(inLaunchArguments: arguments), from: offered)
    }
}
