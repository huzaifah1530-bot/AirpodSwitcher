import AppIntents

// Compiled into both the app and the HopControls extension, because Control
// Center controls must reference their intents from the extension.
//
// The intents adopt `AudioPlaybackIntent`, so iOS always performs them in the
// app's process (launching it in the background if needed), never in the
// extension. That way they reuse the app's paired, encrypted link to the PC;
// the extension has no network code and needs no shared storage, which
// unsigned sideloaded builds can't rely on.

enum HopControlKind {
    static let location = "com.huzaifah.hop.control.location"
    static let toPC = "com.huzaifah.hop.control.to-pc"
    static let toIPhone = "com.huzaifah.hop.control.to-iphone"
}

/// The extension's copy of each `perform` never runs (see above); this is
/// what it would say if iOS ever chose it.
private let extensionFallback = "Open Hop once, then try again."

struct MoveToPCIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Move AirPods to PC"
    static let description = IntentDescription("Connects your AirPods to your Windows PC.")
    static let openAppWhenRun = false

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        #if HOP_APP
        let message = await HopModel.shared.runShortcut(to: .pc)
        #else
        let message = extensionFallback
        #endif
        return .result(dialog: "\(message)")
    }
}

struct MoveToIPhoneIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Move AirPods to iPhone"
    static let description = IntentDescription("Releases your AirPods from your PC so they come back to this iPhone.")
    static let openAppWhenRun = false

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        #if HOP_APP
        let message = await HopModel.shared.runShortcut(to: .iPhone)
        #else
        let message = extensionFallback
        #endif
        return .result(dialog: "\(message)")
    }
}

/// Backs the "AirPods" toggle: on = on the PC, off = on this iPhone.
@available(iOS 18.0, *)
struct SetAirPodsOnPCIntent: SetValueIntent, AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Set AirPods Location"
    static let description = IntentDescription("Moves your AirPods to your PC when on, or back to this iPhone when off.")
    static let openAppWhenRun = false
    static let isDiscoverable = false

    @Parameter(title: "On PC")
    var value: Bool

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult {
        #if HOP_APP
        _ = await HopModel.shared.runShortcut(to: value ? .pc : .iPhone)
        HopModel.shared.refreshControls()
        #endif
        return .result()
    }
}

/// Backs the "PC" toggle. Turning it on moves the AirPods to the PC. Tapping
/// it while it's lit does nothing: the lit tile already is where they are,
/// and the reload puts it back on.
@available(iOS 18.0, *)
struct SelectPCIntent: SetValueIntent, AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Select PC"
    static let openAppWhenRun = false
    static let isDiscoverable = false

    @Parameter(title: "Selected")
    var value: Bool

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult {
        #if HOP_APP
        if value { _ = await HopModel.shared.runShortcut(to: .pc) }
        HopModel.shared.refreshControls()
        #endif
        return .result()
    }
}

/// Backs the "iPhone" toggle; same behaviour as `SelectPCIntent`.
@available(iOS 18.0, *)
struct SelectIPhoneIntent: SetValueIntent, AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Select iPhone"
    static let openAppWhenRun = false
    static let isDiscoverable = false

    @Parameter(title: "Selected")
    var value: Bool

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult {
        #if HOP_APP
        if value { _ = await HopModel.shared.runShortcut(to: .iPhone) }
        HopModel.shared.refreshControls()
        #endif
        return .result()
    }
}
