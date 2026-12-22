# Icons

Derived with Pillow from the branded ring artwork
(`imagine_media/media-generation-square-app-icon-artwork-center-0-*.webp`,
glowing pink/red ring on black, matching the README banner style):
tight centre crop, 1024px master with rounded-corner alpha, then
16/32/64/128/128@2x/256/512px PNGs, `icon.png` (1024), multi-size
`icon.ico` (16-256) and `icon.icns` (16-1024), plus `tray-icon.png`
(64) / `tray-icon@2x.png` (128). The tray currently uses
`default_window_icon()`, so the tray files are spare assets.
Referenced by `tauri.conf.json` `bundle.icon`.

Installer artwork lives in `desktop/installer/` (24-bit BMPs):
`nsis-header.bmp` 150x57, `nsis-sidebar.bmp` 164x314,
`wix-banner.bmp` 493x58, `wix-dialog.bmp` 493x312, wired via
`bundle.windows.nsis` / `bundle.windows.wix`.

Note: `assets/icons/` and the macOS `AppIcon.appiconset` still carry
the previous artwork and need the same regeneration.
