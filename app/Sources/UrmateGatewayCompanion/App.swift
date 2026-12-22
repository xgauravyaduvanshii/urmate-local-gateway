// Urmate Local Gateway menu-bar companion — MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Polls the loopback gateway, shows status / providers / models / usage,
// opens the dashboard, toggles launch-at-login (SMAppService), notifies
// on up/down transitions, and keeps the WidgetKit widget's snapshot
// fresh via the App Group suite.

import AppKit
import ServiceManagement
import SwiftUI
#if canImport(UrmateGatewayCore)
import UrmateGatewayCore
#endif
import UserNotifications
#if canImport(WidgetKit)
import WidgetKit
#endif

@main
struct UrmateGatewayCompanionApp: App {
    @StateObject private var model = CompanionModel()

    var body: some Scene {
        MenuBarExtra {
            CompanionView(model: model)
        } label: {
            Image(systemName: model.snapshot.healthy ? "bolt.circle.fill" : "bolt.circle")
                .accessibilityLabel(
                    model.snapshot.healthy
                        ? "Urmate Local Gateway running"
                        : "Urmate Local Gateway not reachable"
                )
        }
        .menuBarExtraStyle(.window)
    }
}

@MainActor
final class CompanionModel: ObservableObject {
    @Published private(set) var snapshot: GatewaySnapshot
    @Published private(set) var launchAtLogin: Bool
    @Published var notifyOnChange: Bool {
        didSet { UserDefaults.standard.set(notifyOnChange, forKey: "notifyOnChange") }
    }

    private let client = GatewayClient.shared
    private let store = SnapshotStore()
    private var timer: Timer?
    private var wasHealthy: Bool?

    init() {
        snapshot = SnapshotStore().load() ?? .offline
        launchAtLogin = SMAppService.mainApp.status == .enabled
        notifyOnChange = UserDefaults.standard.bool(forKey: "notifyOnChange")
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.refresh() }
        }
    }

    func refresh() {
        Task {
            let fresh = await client.snapshot()
            let transitioned = wasHealthy != nil && wasHealthy != fresh.healthy
            wasHealthy = fresh.healthy
            snapshot = fresh
            store.save(fresh)
            #if canImport(WidgetKit)
            WidgetCenter.shared.reloadTimelines(ofKind: "UrmateGatewayWidget")
            #endif
            if transitioned && notifyOnChange {
                notify(
                    title: fresh.healthy
                        ? "Urmate Local Gateway is running"
                        : "Urmate Local Gateway stopped",
                    body: fresh.statusLine
                )
            }
        }
    }

    func setLaunchAtLogin(_ enabled: Bool) {
        do {
            if enabled {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
        } catch {
            NSLog("UrmateGatewayCompanion: launch-at-login toggle failed: \(error)")
        }
        launchAtLogin = SMAppService.mainApp.status == .enabled
    }

    func requestNotificationPermission() {
        UNUserNotificationCenter.current()
            .requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    private func notify(title: String, body: String) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        let request = UNNotificationRequest(
            identifier: "gateway-state-\(Date().timeIntervalSince1970)",
            content: content,
            trigger: nil
        )
        UNUserNotificationCenter.current().add(request)
    }
}

struct CompanionView: View {
    @ObservedObject var model: CompanionModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: model.snapshot.healthy ? "bolt.circle.fill" : "bolt.circle")
                    .foregroundStyle(model.snapshot.healthy ? .pink : .secondary)
                    .font(.title2)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Urmate Local Gateway").font(.headline)
                    Text(model.snapshot.statusLine)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            if model.snapshot.healthy {
                Divider()
                if let enabled = model.snapshot.providersEnabled,
                   let total = model.snapshot.providersTotal {
                    LabeledContent("Providers", value: "\(enabled)/\(total) enabled")
                }
                if let models = model.snapshot.modelCount {
                    LabeledContent("Models", value: "\(models)")
                }
                if let usage = model.snapshot.usageLine {
                    LabeledContent("Usage", value: usage)
                }
            } else {
                Text("Start it with `ulg start`, the desktop app, or your service manager.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Divider()
            Toggle(
                "Launch at login",
                isOn: Binding(
                    get: { model.launchAtLogin },
                    set: { model.setLaunchAtLogin($0) }
                )
            )
            Toggle(
                "Notify when gateway starts/stops",
                isOn: Binding(
                    get: { model.notifyOnChange },
                    set: {
                        model.notifyOnChange = $0
                        if $0 { model.requestNotificationPermission() }
                    }
                )
            )

            HStack {
                Button("Open Dashboard") {
                    NSWorkspace.shared.open(URL(string: "http://127.0.0.1:20200")!)
                }
                .keyboardShortcut("o")
                Button("Refresh") { model.refresh() }
                    .keyboardShortcut("r")
                Spacer()
                Button("Quit") { NSApp.terminate(nil) }
                    .keyboardShortcut("q")
            }
            Text("Updated \(model.snapshot.updatedAt.formatted(date: .omitted, time: .standard)) · urmate.tech")
                .font(.caption2)
                .foregroundStyle(.tertiary)
        }
        .padding(14)
        .frame(width: 320)
    }
}
