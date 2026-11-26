#!/usr/bin/env python3
"""Generate Clarora Android and desktop icons from the unpacked brand asset pack."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from shutil import copyfile

from PIL import Image, ImageDraw

APP = Path(__file__).resolve().parents[1] / "clarora-app"
RES = APP / "android/app/src/main/res"
GPUI_ASSETS = APP.parent / "clarora-gpui/assets"

# The legacy icon is 48dp. Adaptive layers are 108dp at the same density.
SIZES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}


def write_android_icons(assets: Path) -> None:
    source = assets / "02-android"
    launcher = Image.open(source / "launcher-1024.png").convert("RGBA")
    foreground = Image.open(source / "adaptive-foreground.png").convert("RGBA")

    # Legacy launchers do not apply the masks used by adaptive icons.
    shapes = {}
    for filename, round_shape in (("ic_launcher.png", False), ("ic_launcher_round.png", True)):
        image = launcher.copy()
        mask = Image.new("L", image.size)
        draw = ImageDraw.Draw(mask)
        bounds = (0, 0, image.width - 1, image.height - 1)
        if round_shape:
            draw.ellipse(bounds, fill=255)
        else:
            draw.rounded_rectangle(bounds, radius=round(image.width * 0.18), fill=255)
        image.putalpha(mask)
        shapes[filename] = image

    for density, size in SIZES.items():
        directory = RES / f"mipmap-{density}"
        directory.mkdir(parents=True, exist_ok=True)
        for filename, image in shapes.items():
            image.resize((size, size), Image.Resampling.LANCZOS).save(directory / filename)
        adaptive_size = size * 108 // 48
        foreground.resize((adaptive_size, adaptive_size), Image.Resampling.LANCZOS).save(
            directory / "ic_launcher_foreground.png"
        )

    drawable = RES / "drawable-nodpi"
    drawable.mkdir(parents=True, exist_ok=True)
    with Image.open(source / "adaptive-background.png") as background:
        background.resize((432, 432), Image.Resampling.LANCZOS).save(drawable / "ic_launcher_background.png")
    copyfile(source / "adaptive-monochrome.png", drawable / "ic_launcher_monochrome.png")
    (RES / "drawable/ic_launcher_background.xml").unlink(missing_ok=True)

    for api in (26, 33):
        directory = RES / f"mipmap-anydpi-v{api}"
        directory.mkdir(parents=True, exist_ok=True)
        monochrome = '    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />\n' if api == 33 else ""
        adaptive = f"""<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_background" />
    <foreground android:drawable="@mipmap/ic_launcher_foreground" />
{monochrome}</adaptive-icon>
"""
        for name in ("ic_launcher", "ic_launcher_round"):
            (directory / f"{name}.xml").write_text(adaptive, encoding="utf-8")


def write_macos_icons(source: Path, master: Image.Image) -> None:
    macos = APP / "macos/Clarora-macOS"
    copyfile(source / "clarora-desktop-dark.svg", macos / "app-icon.svg")
    icons = macos / "Assets.xcassets/AppIcon.appiconset"
    catalog = json.loads((icons / "Contents.json").read_text())
    for item in catalog["images"]:
        size = int(item["size"].split("x")[0]) * int(item["scale"].removesuffix("x"))
        master.resize((size, size), Image.Resampling.LANCZOS).save(icons / item["filename"])


def write_desktop_brand(master: Image.Image) -> None:
    # The pack's ICO is light. Derive the Windows icon and the desktop
    # sidebar mark from the same dark tile used on macOS.
    tile = master.crop(master.getchannel("A").getbbox()).resize((234, 234), Image.Resampling.LANCZOS)
    canvas = Image.new("RGBA", (256, 256))
    canvas.paste(tile, (11, 11))
    sizes = [(size, size) for size in (16, 24, 32, 48, 64, 128, 256)]
    canvas.save(GPUI_ASSETS / "clarora.ico", sizes=sizes)

    mark = canvas.resize((192, 192), Image.Resampling.LANCZOS)
    mark.save(GPUI_ASSETS / "clarora-mark.png")
    mark.save(APP / "assets/clarora-mark.png")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assets", type=Path, help="Unpacked clarora-green-logo-assets directory")
    parser.add_argument("--platform", choices=("all", "android", "desktop", "macos"), default="all")
    args = parser.parse_args()
    if args.platform in ("all", "android"):
        write_android_icons(args.assets)
    if args.platform in ("all", "desktop", "macos"):
        source = args.assets / "04-desktop"
        with Image.open(source / "clarora-desktop-dark-1024.png") as master:
            write_macos_icons(source, master)
            if args.platform in ("all", "desktop"):
                write_desktop_brand(master)


if __name__ == "__main__":
    main()
