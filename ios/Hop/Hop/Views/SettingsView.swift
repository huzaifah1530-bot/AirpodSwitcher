import SwiftUI

struct SettingsView: View {
    @Environment(HopModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var confirmingForget = false

    private static let quietChoices = [0, 5, 10, 30, 60]

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Name", value: model.deskName)
                    LabeledContent("Status", value: statusText)
                    if let version = model.desk?.appVersion {
                        LabeledContent("Hop for Windows", value: version)
                    }
                } header: {
                    Text("PC")
                }

                Section {
                    Toggle("Move When PC Plays Audio", isOn: rule(\.autoClaim))
                    Picker("Release When PC Is Quiet", selection: quietMinutes) {
                        ForEach(Self.quietChoices, id: \.self) { minutes in
                            Text(minutes == 0 ? "Never" : "After \(minutes) min").tag(minutes)
                        }
                    }
                    Toggle("Make Default Output on PC", isOn: rule(\.makeDefault))
                } header: {
                    Text("Automatic Switching")
                } footer: {
                    Text("When your PC starts playing sound, your AirPods move to it. Moving them back to iPhone pauses this until the PC goes quiet.")
                }
                .disabled(!model.isOnline)

                Section {
                    NavigationLink("Use with Shortcuts") {
                        ShortcutsHelpView()
                    }
                } footer: {
                    Text("Switch from Siri, the Action button, or an automation, like moving your AirPods back when you open Music.")
                }

                Section {
                    Button("Forget This PC", role: .destructive) {
                        confirmingForget = true
                    }
                }

                Section {
                    LabeledContent("Version", value: Bundle.main.shortVersion)
                    Button("Get Hop for Windows") {
                        openURL(HopLinks.releases)
                    }
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .confirmationDialog("Forget \(model.deskName)?", isPresented: $confirmingForget, titleVisibility: .visible) {
                Button("Forget PC", role: .destructive) {
                    dismiss()
                    model.forgetDesk()
                }
            } message: {
                Text("You'll need to pair again with a code from your PC.")
            }
        }
    }

    private var statusText: String {
        switch model.connection {
        case .online: "Connected"
        case .connecting: "Connecting…"
        case .offline: "Not Connected"
        }
    }

    private func rule(_ keyPath: WritableKeyPath<Rules, Bool>) -> Binding<Bool> {
        Binding(
            get: { model.rules[keyPath: keyPath] },
            set: { value in
                var rules = model.rules
                rules[keyPath: keyPath] = value
                model.setRules(rules)
            }
        )
    }

    private var quietMinutes: Binding<Int> {
        Binding(
            get: { model.rules.autoRelease ? model.rules.idleMinutes : 0 },
            set: { minutes in
                var rules = model.rules
                rules.autoRelease = minutes > 0
                if minutes > 0 { rules.idleMinutes = minutes }
                model.setRules(rules)
            }
        )
    }
}

private struct ShortcutsHelpView: View {
    @Environment(\.openURL) private var openURL

    var body: some View {
        List {
            Section {
                step("1", "Open the Shortcuts app and go to Automation.")
                step("2", "Tap New Automation and choose App, then pick an app such as Music or Spotify.")
                step("3", "Add the Hop action “Move AirPods to iPhone” and set it to run immediately.")
            } header: {
                Text("Bring AirPods back automatically")
            }

            Section {
                Label("“Move my AirPods to my PC with Hop”", systemImage: "mic")
                Label("Assign a Hop action to the Action button in Settings", systemImage: "button.horizontal.top.press")
            } header: {
                Text("Other ways to switch")
            }

            Section {
                Button("Open Shortcuts") {
                    openURL(URL(string: "shortcuts://")!)
                }
            }
        }
        .navigationTitle("Shortcuts")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func step(_ number: String, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(number)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.white)
                .frame(width: 24, height: 24)
                .background(Circle().fill(Color.accentColor))
            Text(text)
        }
        .padding(.vertical, 2)
    }
}

enum HopLinks {
    static let releases = URL(string: "https://github.com/huzaifah1530-bot/AirpodSwitcher/releases/latest")!
}

extension Bundle {
    var shortVersion: String {
        infoDictionary?["CFBundleShortVersionString"] as? String ?? "1.0"
    }
}
