<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Power Toys: A toolbox of everyday Windows desktop shortcuts"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Power Toys</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/PowerToys/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/PowerToys/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/PowerToys/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/PowerToys/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#find-a-tool">Find a tool</a> &middot; <a href="#workspaces">Workspaces</a> &middot; <a href="#privacy-and-storage">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/PowerToys/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

One Windows executable with **34 utilities**. Tile a desktop, read text from a screenshot, preview a batch of file changes or build a set of tools for your next presentation. The 17 independent workspace windows are built in; there is no need to install other Rusty apps.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/PowerToys-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Power Toys** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `PowerToys.exe`. Keep `rusty-powertoys-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`PowerToys.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\PowerToys-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/PowerToys/releases/latest/download/SHA256SUMS.txt) from the same release.

Use Windows 10 or 11 with an OpenGL-capable graphics driver.

## Find a tool

- Press **Ctrl+K** in the dashboard, type a task such as `ocr table` or `rename undo` and press **Enter**. Use the categories to browse. **Pin** adds a tool to Pinned. Preferences lets you clear or disable the last 12 tools.
- **Shortcuts** assigns **Ctrl+Alt+Shift** plus a letter or digit for use while the dashboard is running. A Window board shortcut toggles the foreground window's pin. Other shortcuts open the tool. If another app reserved the combination, choose a different one or close it and retry.
- Drop files on the dashboard or pass them after `PowerToys.exe`. **File tray** holds up to 128 files. Select a compatible action: preview, rename, convert pictures, inspect locks or calculate checksums. One picture can also go to Screenshot studio, Text extractor or Design inspector. Send a single text file to the document tools, or choose **Developer bench** to open one file with a tool of your choice. Close an existing workspace before sending a new selection. Clearing the tray doesn't change the files.
- **Tool sets** builds named groups of up to six workspace windows. Start with a preset or choose your own. Review the tools and select **Open selected windows**. Nothing starts at sign-in. Closing the dashboard leaves those windows running.
- **Ctrl+B** toggles the sidebar. The sun or moon changes the theme. **Ctrl+1** through **Ctrl+4** keep their original dashboard shortcuts:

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

## Workspaces

Tools with an arrow open in their own windows. The dashboard can bring them back to the front. They have their own keyboard shortcuts, undo limits and save prompts.

| Task | Built-in windows |
| --- | --- |
| Arrange a desktop | **Quick launch** searches open windows and saved favorites. **Desk profiles** restores positions and audio settings. **Live crops** combines cropped windows and widgets. **Appearance** previews, applies and schedules wallpaper and theme changes. |
| Work on files | **File finder** searches folders by fragments of a path. **Quick preview** shows documents, media and hex. **Bulk rename** previews rules and writes an undo history. **File locks** reports processes using the selection. |
| Prepare images | **Image resizer** converts a batch to new files. **Screenshot studio** annotates, covers and exports pixels. **Text extractor** reads text, columns and QR codes using local Windows OCR. **Design inspector** measures color, spacing and edges. |
| Present and navigate | **Keep awake** requests a temporary idle-sleep exception. **Pointer effects** previews trails before activating them. **Mouse gestures** trains and assigns strokes; start in preview before enabling actions. |
| Work with data | **Smart paste** manages snippets, optional clipboard history and combined copies. **Developer bench** includes 100 tools for text, data, files, web design, math and time. |

### More dashboard utilities

- **Zone editor:** Select a display, split the selected area horizontally or vertically, and adjust the first part's percentage. Repeat for up to 12 zones. Assign distinct, restored windows and choose **Place assigned windows**. Undo restores the previous group. Save the geometry for another monitor; window titles and assignments aren't saved. Refresh with **F5**.
- **Display map** copies work-area dimensions and origins. **Mouse jump** moves the pointer to a chosen point or center and can return it to its old position.
- **Quick accents** copies letters and symbols and builds phrases. **Shortcut guide** searches Windows shortcuts and copies a filtered list. **Focus blocks** alternates timed work and breaks with pause, resume and skip. Leave the dashboard open to see the timer and reminders.
- **New from template** uses `{{title}}`, `{{author}}`, `{{date}}` and `{{time}}`. Save the source to reuse it or create a new document from the preview.
- **Hosts workbench** checks addresses, aliases, duplicates and conflicts. **Registry preview** shows keys, deletions, DWORDs and multiline values, not a simulation of the live registry. Both accept UTF-8 or BOM-marked UTF-16 LE up to 512 KiB. Filter and copy a review or save a new UTF-8 source copy. Neither applies edits to Windows.
- **Command lookup** inspects up to 256 PATH entries for duplicates, missing folders and command matches. It skips relative and UNC paths; it does not run the command or simulate every shell's lookup rules.
- **Environment profiles:** Open or type `NAME=value` lines, choose a trusted EXE, review the overrides, then approve a single launch. Only that process and its children inherit the changes. Profiles are plain text; do not put secrets in them.
- **Verify downloads** streams SHA-256 or SHA-512 for up to 256 files. Paste the expected digest from a trusted source to find matching files. Cancel a batch or save the successful results to a new text file. A match checks file contents, not publisher identity.

## Privacy and storage

Dashboard settings, named layouts and tool sets are in `%LOCALAPPDATA%\Rusty\PowerToys.WinUI`. Each workspace has an independent folder under `workspaces`, separate from the standalone app. The tray, text buffers and measurements are session-only. Bulk rename journals, saved profiles, clipboard history and other workspace data can persist. Close all windows before backing up or removing these folders.

No account, separate service or download is needed for these tools. Screen tools can see captured content. Smart paste capture is opt-in and remembers its last setting; use its Privacy page to pause or clear history. Windows clipboard sync and apps you launch are independent. Some windows, hotkeys, OCR languages and display features may be unavailable because of Windows permissions, language packages or another app. Workspace actions such as wallpaper changes and renaming files can outlast the session.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\PowerToys.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyPowerToys.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `PowerToys.exe` in the build output. Keep `rusty-powertoys-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use current stable Rust (MSVC, edition 2024), Visual Studio C++ Build Tools and the Windows SDK with `rc.exe` available. Install the corresponding Rust target and MSVC tools for the chosen architecture. From PowerShell in this directory:

```powershell
cargo test --locked
.\release.ps1 -Architecture x64
# or
.\release.ps1 -Architecture arm64
```

The release script checks formatting, tests and Clippy, builds the Rust engine with the static CRT and writes the portable archive under `dist`. Cross-compiled tests require the target machine to execute. The Rust workspace embeds each tool from source with its original project and revision in `workspaces\<tool>\Cargo.toml`. No adjacent checkout is required.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
