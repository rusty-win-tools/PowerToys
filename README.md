<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Power Toys: A toolbox of everyday Windows desktop shortcuts"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Power Toys</h1>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#use-the-four-tools">Use the four tools</a> &middot; <a href="#privacy-and-storage">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/PowerToys/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

An independent, offline workbench for arranging windows, mixing colors, cleaning up text and measuring the space between two points. No background service or global shortcuts.

## Windows downloads

Sign in to GitHub with access to this repository. Check **Settings > System > About > System type** if you're unsure which file to use.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Power Toys** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the ZIP to a folder and run `PowerToys.exe`. No setup is required.

The [latest release](https://github.com/rusty-win-tools/PowerToys/releases/latest) includes standalone executables and checksums.
To check a download, compare its `Get-FileHash` result in PowerShell with the entry for that filename in `SHA256SUMS.txt`.

Use Windows 10 or 11 with an OpenGL-capable graphics driver.

## Use the four tools

Use **Ctrl+1** through **Ctrl+4** to switch tools. **Ctrl+B** toggles the sidebar; the sun or moon switches the app theme.

### 1 · Window board

1. Select an open desktop window by title. **Ctrl+F** searches; **F5** refreshes the available windows and displays.
2. **Keep on top** pins the selected window temporarily. Use **Release pin**, **Release all** or close the toolbox normally to undo its pins. Windows already on top are left alone.
3. Choose a display on the map or in the menu. Choose a layout, adjust the inset in pixels and check the preview. **Place window** applies the position and size. **Undo move** restores the last moved window's previous rectangle, even if you select a different window.

The map uses monitor work areas, excluding reserved space such as the taskbar. Only titled, visible, unowned non-tool windows are listed. Restore minimized or maximized windows before placing them. Windows may deny requests for elevated, protected or unresponsive apps. Minimum sizes, invisible borders and mixed display scaling can change the result. Requests are asynchronous. Refresh after display changes. Placements persist on exit; undo history does not. If the toolbox is forcibly terminated, a pin may remain until the target window closes.

### 2 · Pixel mixer

Choose **Pick in 3 s** and move the pointer over the desired pixel, or press **F8** to sample immediately while the toolbox has focus. Keep the toolbox visible. **Esc** or switching tools cancels a pending pick. Only one pixel is read, never a screenshot. Protected video, HDR and color management can affect the returned 8-bit color.

Enter `#ABC`, `#AABBCC`, `rgb(170, 187, 204)` or `hsl(210, 25%, 73.33%)` and choose **Apply**, or adjust the RGB sliders. Copy any output format. Set **Paper** independently to check WCAG contrast for opaque sRGB colors; **Swap** compares the reverse pairing.

### 3 · Text bench

Paste plain text into **Source**. Combine whitespace cleanup and case conversion, remove blanks and duplicates, and sort or reverse lines. The preview does not overwrite the source. **Ctrl+Enter** copies the result (LF, or CRLF when selected). **Use result as source** starts another pass. **Undo replacement** restores the last replaced or cleared source and its steps.

Input is limited to 32 KiB of UTF-8. Line endings are normalized for editing. Unique lines keep the first matching entry. Sorting uses Unicode string order, not locale or numeric rules; **Ignore case** compares lowercased lines.

### 4 · Point ruler

Use the A and B timers, or press **F8** and **F9** with the app focused while pointing anywhere on the desktop. **Esc** cancels a timer. Read or copy the distance, signed offsets and clockwise angle. These are differences in desktop pixel coordinates, not physical lengths or inclusive pixel counts.

## Privacy and storage

The app runs offline. It does not change Windows settings or collect input in the background. Window titles, measurements, sampled colors, text and undo data are session-only. Only explicit copy actions place results on the Windows clipboard, which may have its own history or sync settings. The app keeps appearance preferences and a single-instance lock in `%LOCALAPPDATA%\Rusty\PowerToys`. Close the app before removing that folder or the extracted files.

## Build

Use current stable Rust (MSVC, edition 2024), Visual Studio C++ Build Tools and the Windows SDK with `rc.exe` available. Install the corresponding Rust target and MSVC tools for the chosen architecture. From PowerShell in this directory:

```powershell
cargo test --locked
.\release.ps1 -Architecture x64
# or
.\release.ps1 -Architecture arm64
```

The release script checks formatting, tests and Clippy, builds with the static CRT and writes the portable archive under `dist`. Cross-compiled tests require the target machine to execute. Tests use synthetic inputs and a fake window backend; they do not manipulate your desktop.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 8 SDK or newer:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks the packaged executable against the ZIP before writing
the MSI to `dist`.
