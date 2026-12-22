#!/usr/bin/env python3
"""Generate desktop/app icons for Urmate Local Gateway from the logo design.

Reproduces assets/logo.svg (black rounded square, pink gradient gateway
arch + routing node) with Pillow at 1024px, then exports every size the
Tauri bundler and the macOS companion need:

  desktop/src-tauri/icons/{32x32,64x64,128x128,128x128@2x,icon}.png
  desktop/src-tauri/icons/icon.ico   (multi-size)
  desktop/src-tauri/icons/icon.icns  (macOS)
  assets/icons/*                     (same set, for reuse/docs)
  app/Companion/Assets.xcassets/AppIcon.appiconset/*.png + Contents.json

MIT (c) Gaurav Kumar Yadav, urmate.tech
Usage: python3 desktop/scripts/generate-icons.py
"""
import json
import math
import os
import sys

try:
    from PIL import Image, ImageDraw
except ImportError:
    sys.exit("Pillow is required: pip install pillow")

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SIZE = 1024
SS = 4  # supersampling factor for antialiasing


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


PINK_LIGHT = (255, 77, 141)   # #ff4d8d
PINK_DEEP = (194, 24, 91)     # #c2185b
BG = (10, 10, 12)             # #0a0a0c


def gradient(size):
    """Diagonal pink gradient matching the SVG linearGradient.

    Rendered small and upscaled (smooth ramp, no banding at icon sizes)
    so regeneration stays fast.
    """
    small = 256
    img = Image.new("RGB", (small, small))
    px = img.load()
    for y in range(small):
        for x in range(small):
            t = (x + y) / (2 * (small - 1))
            px[x, y] = lerp(PINK_LIGHT, PINK_DEEP, t)
    return img.resize((size, size), Image.BILINEAR)


def render(size=SIZE):
    """Render the logo at `size` px (supersampled, then downscaled)."""
    s = size * SS
    scale = s / 128.0  # SVG viewBox is 128x128

    def pt(v):
        return v * scale

    canvas = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    draw = ImageDraw.Draw(canvas)
    # Rounded-square background.
    draw.rounded_rectangle(
        [pt(6), pt(6), pt(122), pt(122)], radius=pt(28), fill=BG + (255,)
    )

    grad = gradient(s).convert("RGBA")

    # Gradient stroke layer: border ring + gateway arch + node, drawn as
    # a mask, then composited with the gradient.
    mask = Image.new("L", (s, s), 0)
    md = ImageDraw.Draw(mask)
    md.rounded_rectangle(
        [pt(6), pt(6), pt(122), pt(122)], radius=pt(28), outline=255, width=int(pt(3))
    )
    # Arch: vertical legs + semicircular top (centre 64,58 r30, stroke 9).
    width = int(pt(9))
    md.line([pt(34), pt(94), pt(34), pt(58)], fill=255, width=width)
    md.line([pt(94), pt(58), pt(94), pt(94)], fill=255, width=width)
    md.arc(
        [pt(34), pt(28), pt(94), pt(88)], start=180, end=360, fill=255, width=width
    )
    for cx, cy in ((34, 94), (94, 94)):  # round line caps
        r = width / 2
        md.ellipse([pt(cx) - r, pt(cy) - r, pt(cx) + r, pt(cy) + r], fill=255)
    # Routing node.
    md.ellipse([pt(54), pt(48), pt(74), pt(68)], fill=255)

    canvas.paste(grad, (0, 0), mask)
    draw = ImageDraw.Draw(canvas)
    draw.ellipse([pt(60), pt(54), pt(68), pt(62)], fill=(255, 255, 255, 255))

    return canvas.resize((size, size), Image.LANCZOS)


def save_png_set(img, directory, names):
    os.makedirs(directory, exist_ok=True)
    for name, px in names.items():
        img.resize((px, px), Image.LANCZOS).save(os.path.join(directory, name))
        print(f"  {os.path.relpath(os.path.join(directory, name), ROOT)} ({px}px)")


def main():
    img = render()
    tauri_icons = os.path.join(ROOT, "desktop", "src-tauri", "icons")
    asset_icons = os.path.join(ROOT, "assets", "icons")
    pngs = {
        "32x32.png": 32,
        "64x64.png": 64,
        "128x128.png": 128,
        "128x128@2x.png": 256,
        "256x256.png": 256,
        "512x512.png": 512,
        "icon.png": 1024,
    }
    for directory in (tauri_icons, asset_icons):
        save_png_set(img, directory, pngs)
        img.save(
            os.path.join(directory, "icon.ico"),
            sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
        )
        print(f"  {os.path.relpath(os.path.join(directory, 'icon.ico'), ROOT)}")
        try:
            img.save(
                os.path.join(directory, "icon.icns"),
                sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256), (512, 512), (1024, 1024)],
            )
            print(f"  {os.path.relpath(os.path.join(directory, 'icon.icns'), ROOT)}")
        except Exception as e:  # pragma: no cover - Pillow build dependent
            print(f"  WARNING: icns export failed ({e}); generate on macOS with iconutil")

    # macOS companion asset catalog.
    appicon = os.path.join(
        ROOT, "app", "Companion", "Assets.xcassets", "AppIcon.appiconset"
    )
    os.makedirs(appicon, exist_ok=True)
    images = []
    for points in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            px = points * scale
            name = f"icon_{points}x{points}@{scale}x.png"
            img.resize((px, px), Image.LANCZOS).save(os.path.join(appicon, name))
            images.append(
                {
                    "filename": name,
                    "idiom": "mac",
                    "scale": f"{scale}x",
                    "size": f"{points}x{points}",
                }
            )
    with open(os.path.join(appicon, "Contents.json"), "w") as f:
        json.dump({"images": images, "info": {"author": "xcode", "version": 1}}, f, indent=2)
    print(f"  {os.path.relpath(appicon, ROOT)} (AppIcon.appiconset)")
    print("Icons generated.")


if __name__ == "__main__":
    main()
