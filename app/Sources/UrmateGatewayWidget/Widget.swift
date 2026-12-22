// Urmate Local Gateway WidgetKit widget — MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Usage/quota timeline widget: gateway reachability, providers, models
// and usage, refreshed from the loopback gateway every 15 minutes (and
// whenever the companion reloads timelines). The `@main` bundle is only
// compiled into the app-extension target (ULG_WIDGET_EXTENSION), so the
// SwiftPM library target builds cleanly for `swift build`/`swift test`.

import SwiftUI
#if canImport(UrmateGatewayCore)
import UrmateGatewayCore
#endif
import WidgetKit

public struct GatewayEntry: TimelineEntry {
    public let date: Date
    public let snapshot: GatewaySnapshot
    public init(date: Date, snapshot: GatewaySnapshot) {
        self.date = date
        self.snapshot = snapshot
    }
}

public struct GatewayTimelineProvider: TimelineProvider {
    public init() {}

    public func placeholder(in context: Context) -> GatewayEntry {
        GatewayEntry(date: Date(), snapshot: .placeholder)
    }

    public func getSnapshot(
        in context: Context,
        completion: @escaping (GatewayEntry) -> Void
    ) {
        if context.isPreview {
            completion(GatewayEntry(date: Date(), snapshot: .placeholder))
            return
        }
        Task {
            let snapshot = await GatewayClient.shared.snapshot()
            completion(GatewayEntry(date: Date(), snapshot: snapshot))
        }
    }

    public func getTimeline(
        in context: Context,
        completion: @escaping (Timeline<GatewayEntry>) -> Void
    ) {
        Task {
            let snapshot = await GatewayClient.shared.snapshot()
            SnapshotStore().save(snapshot)
            let now = Date()
            // A few entries so the "updated" age stays honest between
            // refreshes; WidgetKit reloads after the last one.
            let entries = [0, 5, 10].map { offset in
                GatewayEntry(
                    date: now.addingTimeInterval(TimeInterval(offset * 60)),
                    snapshot: snapshot
                )
            }
            let nextRefresh = now.addingTimeInterval(15 * 60)
            completion(Timeline(entries: entries, policy: .after(nextRefresh)))
        }
    }
}

public struct GatewayWidgetView: View {
    @Environment(\.widgetFamily) private var family
    public let entry: GatewayEntry

    public init(entry: GatewayEntry) {
        self.entry = entry
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(
                    systemName: entry.snapshot.healthy
                        ? "bolt.circle.fill" : "bolt.circle"
                )
                .foregroundStyle(entry.snapshot.healthy ? .pink : .secondary)
                Text("Urmate Gateway")
                    .font(.headline)
                    .lineLimit(1)
            }
            Text(entry.snapshot.statusLine)
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(2)

            if entry.snapshot.healthy {
                if family == .systemSmall {
                    if let models = entry.snapshot.modelCount {
                        Text("\(models) models")
                            .font(.title3.bold())
                    }
                } else {
                    if let enabled = entry.snapshot.providersEnabled,
                       let total = entry.snapshot.providersTotal {
                        LabeledContent("Providers", value: "\(enabled)/\(total) enabled")
                            .font(.caption)
                    }
                    if let models = entry.snapshot.modelCount {
                        LabeledContent("Models", value: "\(models)")
                            .font(.caption)
                    }
                    if let usage = entry.snapshot.usageLine {
                        LabeledContent("Usage", value: usage)
                            .font(.caption)
                    }
                }
            }
            Spacer(minLength: 0)
            Text("Updated \(entry.snapshot.updatedAt.formatted(date: .omitted, time: .shortened))")
                .font(.caption2)
                .foregroundStyle(.tertiary)
        }
        .padding(12)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .widgetURL(URL(string: "http://127.0.0.1:20200"))
    }
}

public struct UrmateGatewayWidget: Widget {
    public let kind = "UrmateGatewayWidget"
    public init() {}

    public var body: some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: GatewayTimelineProvider()) { entry in
            GatewayWidgetView(entry: entry)
        }
        .configurationDisplayName("Urmate Local Gateway")
        .description("Gateway status, providers, models and usage from 127.0.0.1:20200.")
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

#if ULG_WIDGET_EXTENSION
@main
struct UrmateGatewayWidgetBundle: WidgetBundle {
    var body: some Widget {
        UrmateGatewayWidget()
    }
}
#endif
