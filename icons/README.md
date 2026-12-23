# Icons

Generated in the owner's Blender repository; change them there and copy the result.

| File | Used for | Source (`Projects/NixFlake/`) |
|---|---|---|
| `hey-computer.png` | Linux notifications and launchers (icon theme name `hey-computer`) | `renders-512/professor.png` |
| `menubar.svg` | macOS menu bar, and the idle glyph of the font | `icon/menubar/hey-computer.svg` |
| `glyphs/working-*.svg` | the busy animation of the font | `icon/menubar/` |
| `macos/AppIcon.icon` | the Mac app | `icon/poses/hey-computer.icon` |
| `macos/tile.png` | launcher entries on a Mac, without the margin of an app icon | made by `compile-macos.sh` |
| `macos/Assets.car`, `macos/AppIcon.icns` | compiled from `AppIcon.icon` by `compile-macos.sh` | |

The Android icons are in `android/app/src/main/res`.

`font.py` builds "Hey Computer Icons", a font with only these glyphs. Fontconfig falls back to it
for their codepoints, so status bars can use them as text next to any other font:

| Codepoint | Glyph |
|---|---|
| `U+F5000` | glasses (idle) |
| `U+F5001` | looking left |
| `U+F5002` | looking down |
| `U+F5003` | looking right |

The range is free in Nerd Fonts (they end at `U+F1AF0`). SF Pro has its symbols in plane 16.
