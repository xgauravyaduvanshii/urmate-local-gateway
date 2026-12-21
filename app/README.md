# macOS companion (Swift)

Menu-bar companion + widget scaffold for Urmate Local Gateway.
MIT © Gaurav Kumar Yadav · https://urmate.tech

- Polls `http://127.0.0.1:20200/healthz` and `/v1/models` (loopback only,
  no stored provider keys), shows status/model count, opens the dashboard.
- Build on macOS 13+ with Xcode: open `Package.swift`, or `swift build`.
  Shipping needs an app bundle + signing/notarization (Apple Developer ID)
  and a WidgetKit app-extension target — scaffold code only in this repo.
- The gateway itself does not depend on this app; it is a convenience
  surface, like the Tauri tray in `desktop/`.
