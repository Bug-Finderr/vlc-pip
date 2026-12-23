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
            // VLC creates its folder only when it first exits.
            let _ = path.parent().map(std::fs::create_dir_all);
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
    let home = std::env::home_dir()?;
    Some(if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?).join(r"vlc\pip.txt")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/org.videolan.vlc/pip.txt")
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        config.unwrap_or_else(|| home.join(".config")).join("vlc/pip.txt")
    })
}
