// MIT (c) Gaurav Kumar Yadav, urmate.tech
import SwiftUI

@main
struct UrmateGatewayCompanionApp: App {
    @StateObject private var model = CompanionModel()

    var body: some Scene {
        MenuBarExtra {
            CompanionView(model: model)
        } label: {
            Image(systemName: model.healthy ? "bolt.circle.fill" : "bolt.circle")
        }
        .menuBarExtraStyle(.window)
    }
}

@MainActor
final class CompanionModel: ObservableObject {
    @Published var healthy = false
    @Published var modelCount: Int?
    private var timer: Timer?

    init() { refresh(); timer = Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { [weak self] _ in
        Task { @MainActor in self?.refresh() }
    } }

    func refresh() {
        Task {
            healthy = await GatewayClient.shared.health()
            modelCount = healthy ? await GatewayClient.shared.modelCount() : nil
        }
    }
}

struct CompanionView: View {
    @ObservedObject var model: CompanionModel
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Urmate Local Gateway").font(.headline)
            Text(model.healthy ? "Running on 127.0.0.1:20200" : "Not reachable — run `ulg start`")
                .foregroundStyle(.secondary)
            if let n = model.modelCount { Text("\(n) models available") }
            HStack {
                Button("Open Dashboard") {
                    NSWorkspace.shared.open(URL(string: "http://127.0.0.1:20200")!)
                }
                Button("Refresh") { model.refresh() }
                Button("Quit") { NSApp.terminate(nil) }
            }
        }
        .padding(14)
        .frame(width: 300)
    }
}
