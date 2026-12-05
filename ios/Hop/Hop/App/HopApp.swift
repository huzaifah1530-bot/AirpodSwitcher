import SwiftUI

@main
struct HopApp: App {
    @State private var model = HopModel.shared
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
        }
        .onChange(of: scenePhase) { _, phase in
            switch phase {
            case .active: model.sceneBecameActive()
            case .background: model.sceneEnteredBackground()
            default: break
            }
        }
    }
}

private struct RootView: View {
    @Environment(HopModel.self) private var model

    var body: some View {
        HomeView()
            .fullScreenCover(isPresented: needsSetup) {
                SetupFlow()
                    .environment(model)
                    .interactiveDismissDisabled()
            }
    }

    private var needsSetup: Binding<Bool> {
        Binding(get: { model.pairing == nil }, set: { _ in })
    }
}
