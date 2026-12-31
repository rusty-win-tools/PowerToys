use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Ribbon,
    Stars,
    Bubbles,
    Flowers,
    Echo,
    Confetti,
}

impl Effect {
    pub const ALL: [Self; 6] = [
        Self::Ribbon,
        Self::Stars,
        Self::Bubbles,
        Self::Flowers,
        Self::Echo,
        Self::Confetti,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ribbon => "Silk ribbon",
            Self::Stars => "Star dust",
            Self::Bubbles => "Bubble bath",
            Self::Flowers => "Wildflowers",
            Self::Echo => "Echo rings",
            Self::Confetti => "Confetti",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    Midnight,
    Plum,
    Lagoon,
    Paper,
}

impl Theme {
    pub const ALL: [Self; 4] = [Self::Midnight, Self::Plum, Self::Lagoon, Self::Paper];

    pub fn name(self) -> &'static str {
        match self {
            Self::Midnight => "Midnight",
            Self::Plum => "Plum",
            Self::Lagoon => "Lagoon",
            Self::Paper => "Paper",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub effect: Effect,
    pub color: [u8; 3],
    pub intensity: u8,
    pub size: u8,
    pub tail_ms: u16,
    pub theme: Theme,
}

impl Look {
    const fn new(
        effect: Effect,
        theme: Theme,
        color: [u8; 3],
        intensity: u8,
        size: u8,
        tail_ms: u16,
    ) -> Self {
        Self {
            effect,
            theme,
            color,
            intensity,
            size,
            tail_ms,
        }
    }

    fn valid(self) -> bool {
        (15..=100).contains(&self.intensity)
            && (50..=160).contains(&self.size)
            && (200..=1400).contains(&self.tail_ms)
    }
}

pub const GALLERY: [(&str, Look); 6] = [
    (
        "Candy floss",
        Look::new(
            Effect::Ribbon,
            Theme::Midnight,
            [255, 115, 193],
            88,
            105,
            710,
        ),
    ),
    (
        "Afterglow",
        Look::new(Effect::Stars, Theme::Plum, [255, 198, 92], 95, 115, 890),
    ),
    (
        "Sea glass",
        Look::new(
            Effect::Bubbles,
            Theme::Lagoon,
            [94, 230, 255],
            86,
            108,
            1160,
        ),
    ),
    (
        "Meadow walk",
        Look::new(Effect::Flowers, Theme::Paper, [201, 58, 117], 99, 120, 1050),
    ),
    (
        "Moon pool",
        Look::new(Effect::Echo, Theme::Midnight, [105, 225, 203], 78, 96, 900),
    ),
    (
        "Party favor",
        Look::new(Effect::Confetti, Theme::Plum, [164, 149, 255], 94, 110, 930),
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brush {
    pub look: Look,
    pub reduced: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            look: GALLERY[0].1,
            reduced: false,
        }
    }
}

impl Brush {
    pub fn lifetime(self) -> f64 {
        if self.reduced {
            0.18
        } else {
            f64::from(self.look.tail_ms) / 1000.
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub name: String,
    pub look: Look,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Library(pub Vec<Saved>);

const FILE: &str = "looks.json";
const MAX_BYTES: u64 = 16 * 1024;
pub const MAX_LOOKS: usize = 12;

impl Library {
    pub fn add(&mut self, name: &str, look: Look) -> Result<(), String> {
        let name = name.trim();
        if self.0.len() >= MAX_LOOKS {
            return Err(format!("Remove a saved look first. Limit: {MAX_LOOKS}."));
        }
        if name.is_empty() || name.chars().count() > 24 || name.chars().any(char::is_control) {
            return Err("Choose a name with 1–24 characters.".into());
        }
        if self
            .0
            .iter()
            .any(|entry| entry.name.to_lowercase() == name.to_lowercase())
        {
            return Err("That name is already saved. Pick another name.".into());
        }
        if !look.valid() {
            return Err("A look contains out-of-range controls.".into());
        }
        self.0.push(Saved {
            name: name.into(),
            look,
        });
        Ok(())
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_BYTES {
            return Err("Looks file is too large.".into());
        }
        let entries: Vec<Saved> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut library = Self::default();
        for entry in entries {
            library.add(&entry.name, entry.look)?;
        }
        Ok(library)
    }

    pub fn read(dir: &Path) -> Result<Self, String> {
        let file = match File::open(dir.join(FILE)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Self::decode(&bytes)
    }

    pub fn write(&self, dir: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        pulse_ui::save(&dir.join(FILE), json).map_err(|e| format!("Could not save looks: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_looks_roundtrip_without_overwriting_duplicates() {
        let mut library = Library::default();
        library.add("  Day one  ", GALLERY[2].1).unwrap();
        assert!(library.add("DAY ONE", GALLERY[0].1).is_err());
        assert_eq!(library.0[0].look, GALLERY[2].1);
        let bytes = serde_json::to_vec(&library).unwrap();
        assert_eq!(Library::decode(&bytes).unwrap(), library);
    }

    #[test]
    fn reject_invalid_saved_settings_as_a_whole() {
        let mut library = Library::default();
        library.add("Night", GALLERY[0].1).unwrap();
        library.add("Day", GALLERY[1].1).unwrap();
        library.0[1].look.tail_ms = 65_000;
        assert!(Library::decode(&serde_json::to_vec(&library).unwrap()).is_err());
        assert!(Library::decode(&vec![b' '; MAX_BYTES as usize + 1]).is_err());
        assert!(Library::decode(b"[{}]").is_err());
    }
}
