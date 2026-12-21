//
// ClientProfileOfferTests.swift
// SRUITests
//
// PX-073-G05: the launch option `--decline-profile NAME/VERSION` takes exactly the named optional
// profile out of the generic client's offer (§15) and refuses a decline it cannot honour (§4
// inv. 13): the Standard Widget profile, a malformed name, or a profile the client does not offer.
// The wire (CLIENT_HELLO, CLIENT_RESUME) is covered in ConnectionManagerTests and, against srtop's
// dashboard, in ProcessExplorerDeclinedProfileTests.
//

import Foundation
import Metrics
import SemanticModel
import Session
import Testing

@Suite("Client profile offer (PX-073-G05, §15)")
struct ClientProfileOfferTests {
    static let standard = "org.srui.standard-widgets/1"
    static let terminal = "org.srui.terminal/1"
    static let metrics = "io.github.aizlabs.srui.metrics/1"

    @Test("Without the option the client offers every profile it implements, as before")
    func defaultOfferIsUnchanged() throws {
        #expect(ClientProfileOffer.implemented.toStringArray() == [Self.metrics, Self.standard, Self.terminal])
        #expect(MetricsProfile.uri == Self.metrics)
        for arguments in [["srui-client"], ["srui-client", "--ssh", "host", "--user", "srui"], []] {
            #expect(try ClientProfileOffer.fromLaunchArguments(arguments) == ClientProfileOffer.implemented, "\(arguments)")
        }
    }

    @Test("Declining an optional profile removes exactly that profile")
    func declineRemovesExactlyTheNamedProfile() throws {
        let offer = try ClientProfileOffer.fromLaunchArguments(["srui-client", "--decline-profile", Self.metrics])
        #expect(offer.toStringArray() == [Self.standard, Self.terminal])
        #expect(!offer.contains(MetricsProfile.profileV1))
        // Among other options, either side of them, and declined twice: the same offer.
        #expect(try ClientProfileOffer.fromLaunchArguments(
            ["srui-client", "--ssh", "host", "--decline-profile", Self.metrics, "--port", "22", "--decline-profile", Self.metrics]
        ) == offer)
        // Any optional profile the client offers, one at a time or together.
        #expect(try ClientProfileOffer.declining([Self.terminal]).toStringArray() == [Self.metrics, Self.standard])
        #expect(try ClientProfileOffer.declining([Self.terminal, Self.metrics]).toStringArray() == [Self.standard])
    }

    @Test("The Standard Widget profile, which every session requires, is refused", arguments: [
        "org.srui.standard-widgets/1", "org.srui.standard-widgets/2",
    ])
    func standardWidgetsIsRefused(value: String) {
        #expect(throws: ClientProfileOffer.DeclineError.required(value)) {
            try ClientProfileOffer.fromLaunchArguments(["srui-client", "--decline-profile", value])
        }
    }

    @Test("A malformed name is refused, never ignored", arguments: [
        "", "io.github.aizlabs.srui.metrics", "io.github.aizlabs.srui.metrics/", "io.github.aizlabs.srui.metrics/0",
        "io.github.aizlabs.srui.metrics/01", "io.github.aizlabs.srui.metrics/+1", " io.github.aizlabs.srui.metrics/1",
        "io.github.aizlabs.srui.metrics/1 ", "/1", "metrics/-1", "--ssh",
    ])
    func malformedNameIsRefused(value: String) {
        #expect(throws: ClientProfileOffer.DeclineError.malformed(value)) {
            try ClientProfileOffer.fromLaunchArguments(["srui-client", "--decline-profile", value])
        }
    }

    @Test("A profile this client does not offer is refused: declining it could change nothing", arguments: [
        "org.example.unknown/1", "io.github.aizlabs.srui.metrics/2", "org.srui.richtext/1",
    ])
    func unknownProfileIsRefused(value: String) {
        #expect(throws: ClientProfileOffer.DeclineError.notOffered(value, offered: [Self.metrics, Self.standard, Self.terminal])) {
            try ClientProfileOffer.fromLaunchArguments(["srui-client", "--decline-profile", value])
        }
    }

    @Test("A missing value and the unsupported `=` form are refused")
    func missingValueAndEqualsFormAreRefused() {
        #expect(throws: ClientProfileOffer.DeclineError.missingValue) {
            try ClientProfileOffer.fromLaunchArguments(["srui-client", "--decline-profile"])
        }
        #expect(throws: ClientProfileOffer.DeclineError.malformed("--decline-profile=\(Self.metrics)")) {
            try ClientProfileOffer.fromLaunchArguments(["srui-client", "--decline-profile=\(Self.metrics)"])
        }
        // One bad decline refuses the launch even beside a good one.
        #expect(throws: ClientProfileOffer.DeclineError.required(Self.standard)) {
            try ClientProfileOffer.fromLaunchArguments(
                ["srui-client", "--decline-profile", Self.metrics, "--decline-profile", Self.standard])
        }
        #expect(ClientProfileOffer.DeclineError.required(Self.standard).description
            == "--decline-profile: org.srui.standard-widgets/1 is required by every SRUI session and cannot be declined")
    }
}
