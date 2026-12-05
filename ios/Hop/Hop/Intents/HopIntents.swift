import AppIntents

// The intents themselves live in Shared/HopActionIntents.swift so the
// Control Center extension can use them too.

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
