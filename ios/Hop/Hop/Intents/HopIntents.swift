import AppIntents

struct MoveToPCIntent: AppIntent {
    static let title: LocalizedStringResource = "Move AirPods to PC"
    static let description = IntentDescription("Connects your AirPods to your Windows PC.")
    static let openAppWhenRun = false

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = await HopModel.shared.runShortcut(to: .pc)
        return .result(dialog: "\(message)")
    }
}

struct MoveToIPhoneIntent: AppIntent {
    static let title: LocalizedStringResource = "Move AirPods to iPhone"
    static let description = IntentDescription("Releases your AirPods from your PC so they come back to this iPhone.")
    static let openAppWhenRun = false

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = await HopModel.shared.runShortcut(to: .iPhone)
        return .result(dialog: "\(message)")
    }
}

struct HopShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: MoveToPCIntent(),
            phrases: [
                "Move my AirPods to my PC with \(.applicationName)",
                "\(.applicationName) to PC",
            ],
            shortTitle: "Move to PC",
            systemImageName: "pc"
        )
        AppShortcut(
            intent: MoveToIPhoneIntent(),
            phrases: [
                "Move my AirPods to my iPhone with \(.applicationName)",
                "\(.applicationName) to iPhone",
            ],
            shortTitle: "Move to iPhone",
            systemImageName: "iphone"
        )
    }
}
