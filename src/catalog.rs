use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Tool {
    Board,
    Zones,
    Sets,
    Mixer,
    Text,
    Ruler,
    Awake,
    Batch,
    Canvas,
    DevTools,
    Dock,
    Finder,
    Gesture,
    Images,
    Lens,
    Locks,
    Mosaic,
    Pointer,
    Orbit,
    Peek,
    Recall,
    Scenes,
    Spec,
    Accents,
    Templates,
    Registry,
    Hosts,
    Path,
    Profiles,
    Integrity,
    Guide,
    Focus,
    Jump,
    Displays,
}

pub struct Entry {
    pub tool: Tool,
    pub group: usize,
    pub icon: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub keywords: &'static str,
    pub workspace: Option<fn()>,
}

pub const GROUPS: &[&str] = &[
    "All", "Desktop", "Files", "Images", "Typing", "System", "Workflow",
];

macro_rules! entry {
    ($tool:ident, $group:literal, $icon:literal, $name:literal, $detail:literal, $search:literal $(, $run:path)?) => {
        Entry {
            tool: Tool::$tool, group: $group, icon: $icon, name: $name, detail: $detail, keywords: $search,
            workspace: entry!(@workspace $($run)?),
        }
    };
    (@workspace) => {None};
    (@workspace $run:path) => {Some($run)};
}

pub const TOOLS: &[Entry] = &[
    entry!(
        Board,
        1,
        "\u{e8a9}",
        "Window board",
        "Snap to 15 zones and keep windows on top",
        "always on top pin layouts snap move"
    ),
    entry!(
        Zones,
        1,
        "\u{e8a9}",
        "Zone editor",
        "Split a display and tile several windows at once",
        "grid layouts arrange snap multi windows custom zones"
    ),
    entry!(
        Mixer,
        3,
        "\u{e790}",
        "Pixel mixer",
        "Pick a color and check text contrast",
        "picker css rgb hex hsl accessible"
    ),
    entry!(
        Text,
        4,
        "\u{e8d2}",
        "Text bench",
        "Clean up, reorder and deduplicate lines",
        "paste format case spaces sort"
    ),
    entry!(
        Ruler,
        3,
        "\u{e7ad}",
        "Point ruler",
        "Measure screen distances and angles",
        "pixels coordinates"
    ),
    entry!(
        Sets,
        6,
        "\u{e8fd}",
        "Tool sets",
        "Save groups of utilities to open together",
        "bundle workflow project launch multiple group"
    ),
    entry!(
        Orbit,
        6,
        "\u{e721}",
        "Quick launch",
        "Find apps, windows and saved workspaces",
        "run command launcher switch orbit",
        power_orbit::open
    ),
    entry!(
        Peek,
        2,
        "\u{e890}",
        "Quick preview",
        "Read, zoom and inspect files without editing",
        "peek explorer preview hex pdf image video",
        power_peek::open
    ),
    entry!(
        Batch,
        2,
        "\u{e8ac}",
        "Bulk rename",
        "Preview rules, fix photo dates and undo",
        "rename batch exif sequence",
        power_batch::open
    ),
    entry!(
        Images,
        3,
        "\u{e91b}",
        "Image resizer",
        "Convert or scale a queue into new copies",
        "convert image photo resize jpeg png webp",
        power_imageconverter::open
    ),
    entry!(
        Recall,
        4,
        "\u{e77f}",
        "Smart paste",
        "Organize snippets and paste for Office or chat",
        "clipboard advanced markdown compose recall",
        power_recall::open
    ),
    entry!(
        Lens,
        3,
        "\u{e8a1}",
        "Text extractor",
        "Read text, tables and QR codes from a region",
        "capture ocr lens image screen",
        power_lens::open
    ),
    entry!(
        Awake,
        5,
        "\u{e7e8}",
        "Keep awake",
        "Prevent idle sleep for a timer or an app",
        "display presentation power",
        power_awake::open
    ),
    entry!(
        Locks,
        2,
        "\u{e72e}",
        "File locks",
        "Find the apps using a file or folder",
        "locksmith unlock in use processes",
        power_lock::open
    ),
    entry!(
        Mosaic,
        1,
        "\u{e7b9}",
        "Live crops",
        "Pin live regions from other windows",
        "picture in picture crop lock mosaic widget",
        power_mosaic::open
    ),
    entry!(
        Dock,
        1,
        "\u{e7f4}",
        "Desk profiles",
        "Save window positions and volume levels",
        "dock workspaces monitor audio displays",
        power_dock::open
    ),
    entry!(
        Gesture,
        1,
        "\u{e962}",
        "Mouse gestures",
        "Train pointer strokes and assign actions",
        "bindings shape triggers gesture",
        power_gesture::open
    ),
    entry!(
        Pointer,
        1,
        "\u{e7c9}",
        "Pointer effects",
        "Create cursor trails and highlight movement",
        "mouse highlighter overlay",
        power_mousefunny::open
    ),
    entry!(
        Scenes,
        1,
        "\u{e771}",
        "Appearance",
        "Schedule wallpaper and theme changes",
        "light switch dark scenes background",
        power_scenes::open
    ),
    entry!(
        Finder,
        2,
        "\u{e8b7}",
        "File finder",
        "Search folders by fragments of a path",
        "fuzzy explorer recursive filter",
        power_fuzzyfinder::open
    ),
    entry!(
        Canvas,
        3,
        "\u{e70f}",
        "Screenshot studio",
        "Annotate, cover and export screenshots",
        "zoom markup privacy canvas draw",
        power_canvas::open
    ),
    entry!(
        Spec,
        3,
        "\u{e71e}",
        "Design inspector",
        "Zoom into pixels, spacing and contrast",
        "spec sample pin screenshot",
        power_spec::open
    ),
    entry!(
        DevTools,
        5,
        "\u{e943}",
        "Developer bench",
        "100 data, text, math and web utilities",
        "dev tools json xml csv base64 qr code calculator regex uuid yaml",
        power_devtools::open
    ),
    entry!(
        Accents,
        4,
        "\u{e8d2}",
        "Quick accents",
        "Collect special letters, symbols and arrows",
        "unicode insert characters diacritics"
    ),
    entry!(
        Templates,
        2,
        "\u{e8a5}",
        "New from template",
        "Make files from reusable text blueprints",
        "new plus template notes document date"
    ),
    entry!(
        Registry,
        5,
        "\u{e74c}",
        "Registry preview",
        "Inspect keys and edits in a .reg file",
        "registry file changes tree"
    ),
    entry!(
        Hosts,
        5,
        "\u{e774}",
        "Hosts workbench",
        "Review, edit and validate a hosts file copy",
        "hostname address conflicts aliases"
    ),
    entry!(
        Path,
        5,
        "\u{e756}",
        "Command lookup",
        "Find commands and diagnose your PATH",
        "environment executable missing duplicate directory"
    ),
    entry!(
        Profiles,
        5,
        "\u{e713}",
        "Environment profiles",
        "Run an app with temporary variable overrides",
        "env sandbox variables launch profiles"
    ),
    entry!(
        Integrity,
        2,
        "\u{e73e}",
        "Verify downloads",
        "Hash files and compare expected checksums",
        "sha256 sha512 integrity digest"
    ),
    entry!(
        Guide,
        4,
        "\u{e765}",
        "Shortcut guide",
        "Search Windows key combinations by task",
        "keys keyboard hotkeys reference"
    ),
    entry!(
        Focus,
        6,
        "\u{e823}",
        "Focus blocks",
        "Plan a timed sequence of work and breaks",
        "pomodoro interval timer rest"
    ),
    entry!(
        Jump,
        1,
        "\u{e8b0}",
        "Mouse jump",
        "Move your pointer precisely across displays",
        "mouse monitor cursor locate crosshair"
    ),
    entry!(
        Displays,
        5,
        "\u{e7f4}",
        "Display map",
        "Compare monitor geometry and work areas",
        "resolution coordinates screen desktop"
    ),
];

impl Tool {
    pub fn entry(self) -> &'static Entry {
        TOOLS.iter().find(|e| e.tool == self).unwrap()
    }

    pub fn file_hint(self) -> Option<&'static str> {
        match self {
            Self::Batch | Self::Peek | Self::Locks | Self::Integrity => Some("One or more files"),
            Self::Images => Some("One or more supported images"),
            Self::Lens | Self::Canvas | Self::Spec => Some("One PNG, JPEG, BMP or WebP image"),
            Self::DevTools => Some("One file, then choose a developer tool"),
            Self::Registry => Some("One .reg file"),
            Self::Hosts | Self::Templates | Self::Profiles => Some("One text file up to 512 KiB"),
            _ => None,
        }
    }

    pub fn accepts(self, files: &[std::path::PathBuf]) -> bool {
        if files.is_empty() {
            return false;
        }
        let all = |types: &[&str]| {
            files.iter().all(|p| {
                p.extension()
                    .is_some_and(|ext| types.iter().any(|s| ext.eq_ignore_ascii_case(s)))
            })
        };
        match self {
            Self::Batch | Self::Peek | Self::Locks | Self::Integrity => true,
            Self::Images => all(power_imageconverter::EXTENSIONS),
            Self::Lens | Self::Canvas | Self::Spec => {
                files.len() == 1 && all(&["jpg", "jpeg", "png", "bmp", "webp"])
            }
            Self::Registry => files.len() == 1 && all(&["reg"]),
            Self::Hosts | Self::Templates | Self::Profiles => {
                // Keep extensionless hosts files and custom templates eligible without reading them.
                files.len() == 1
                    && !all(power_imageconverter::EXTENSIONS)
                    && !all(&[
                        "ico", "heif", "heic", "pdf", "zip", "7z", "rar", "exe", "dll", "msi",
                        "docx", "xlsx", "pptx", "wav", "mp3", "mp4", "avi", "mkv", "webm",
                    ])
            }
            Self::DevTools => files.len() == 1,
            _ => false,
        }
    }
}

impl Entry {
    pub fn matches(&self, needle: &str) -> bool {
        let text = format!(
            "{} {} {} {}",
            self.name, self.detail, self.keywords, GROUPS[self.group]
        )
        .to_lowercase();
        needle
            .to_lowercase()
            .split_whitespace()
            .all(|term| text.contains(term))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_search_matches_across_fields_and_excludes_unrelated_tools() {
        assert!(Tool::Lens.entry().matches(" tABle  ocr "));
        assert!(!Tool::Mixer.entry().matches("image ocr"));
        assert!(Tool::Batch.entry().matches("rename undo"));
    }

    #[test]
    fn mixed_batches_cannot_drop_files_in_single_image_tools() {
        let images = ["first.JpG".into(), "another.png".into()];
        assert!(Tool::Images.accepts(&images));
        assert!(Tool::Lens.accepts(&images[..1]));
        assert!(!Tool::Canvas.accepts(&images));
        assert!(!Tool::Images.accepts(&["data.csv".into(), "photo.jpg".into()]));
        assert!(!Tool::Registry.accepts(&images[..1]));
        assert!(Tool::DevTools.accepts(&["data.csv".into()]));
        assert!(!Tool::DevTools.accepts(&images));
        assert!(!Tool::Integrity.accepts(&[]));
        assert!(Tool::Integrity.accepts(&images));
    }

    #[test]
    fn tray_keeps_binary_inputs_out_of_text_workbenches() {
        let image = ["library.PNG".into()];
        for tool in [Tool::Hosts, Tool::Templates, Tool::Profiles] {
            assert!(!tool.accepts(&image));
            assert!(!tool.accepts(&["archive.zip".into()]));
        }
        assert!(Tool::Hosts.accepts(&["hosts".into()]));
        assert!(Tool::Profiles.accepts(&[".env".into()]));
        assert!(Tool::Templates.accepts(&["report.md".into()]));
        assert!(Tool::Images.accepts(&image));
        assert!(Tool::DevTools.accepts(&image));
    }
}
