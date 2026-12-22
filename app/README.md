# macOS companion + widget (Swift)

Menu-bar companion and WidgetKit widget for Urmate Local Gateway.
MIT © Gaurav Kumar Yadav · https://urmate.tech

- Polls `http://127.0.0.1:20200/healthz` + `/api/overview` (loopback
  only, no stored provider keys; foreign processes on the port read as
  offline via the health identity check).
- Companion: status, providers, models, usage; open dashboard;
  launch-at-login (`SMAppService`); optional start/stop notifications.
- Widget (small/medium): status, models, providers, usage timeline
  refreshed every 15 minutes; snapshot shared via the
  `group.tech.urmate.gateway` App Group.
- The gateway does not depend on this app; it is a convenience surface,
  like the Tauri tray in `desktop/`.

## Layout

```
app/
  Package.swift                  SwiftPM: core + companion + widget + tests
  project.yml                    XcodeGen: .app + widget extension targets
  Sources/UrmateGatewayCore/     shared client, snapshot model, store
  Sources/UrmateGatewayCompanion/ menu-bar app
  Sources/UrmateGatewayWidget/   WidgetKit widget (@main in extension only)
  Tests/UrmateGatewayCoreTests/  decoding/formatting tests
  Companion/                     Info.plist, entitlements, Assets.xcassets
  Widget/                        Info.plist, entitlements
```

## Build

```bash
cd app
swift build && swift test        # no signing needed (macOS 13+)
brew install xcodegen            # once
xcodegen generate
xcodebuild -project UrmateGatewayCompanion.xcodeproj \
  -scheme UrmateGatewayCompanion -configuration Release \
  CODE_SIGNING_ALLOWED=NO build  # unsigned .app + .appex
```

CI (`.github/workflows/desktop-release.yml`, macos-companion job) runs
exactly this and uploads `UrmateGatewayCompanion-macos.zip`. Shipping to
users needs Developer ID signing + notarization with the owner's Apple
Developer account; the entitlements (sandbox, network client, App
Group) are already declared in `project.yml`.
