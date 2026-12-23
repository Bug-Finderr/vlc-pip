//! `%APPDATA%\vlc\pip\config.txt`: one line such as `w=640 c=br m=16`.
use std::path::PathBuf;

use crate::geometry::Corner;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub width: i32,
    pub corner: Corner,
    pub margin: i32,
}

impl Config {
    pub const DEFAULT: Self = Self { width: 480, corner: Corner::BottomRight, margin: 16 };

    pub fn parse(text: &str) -> Self {
        let mut config = Self::DEFAULT;
        for (key, value) in text.split_whitespace().filter_map(|t| t.split_once('=')) {
            match (key, value.parse()) {
                ("w", Ok(n)) if n > 0 => config.width = n,
                ("m", Ok(n)) => config.margin = n,
                ("c", _) => config.corner = Corner::parse(value),
                _ => {}
            }
        }
        config
    }

    pub fn load() -> Self {
        let text = path().and_then(|p| std::fs::read_to_string(p).ok());
        Self::parse(&text.unwrap_or_default())
    }

    pub fn save(self) {
        if let Some(path) = path() {
            let _ = std::fs::write(path, self.to_string());
        }
    }
}

impl std::fmt::Display for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "w={} c={} m={}", self.width, self.corner.code(), self.margin)
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"vlc\pip\config.txt"))
}
