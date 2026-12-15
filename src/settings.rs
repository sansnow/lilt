use crate::library::{clean, expand, music_dir};
use anyhow::{Context, Result, ensure};
use directories::BaseDirs;
use ratatui::style::Color;
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Color,
    pub layer: Color,
    pub line: Color,
    pub fg: Color,
    pub sub: Color,
    pub muted: Color,
    pub accent: Color,
    pub secondary: Color,
    pub love: Color,
    pub border: Color,
    pub selection: Option<Color>,
    // KURO distinguishes the title color from the yellow swatch in Paradise.
    extra_swatches: Option<[Color; 4]>,
}

impl Theme {
    pub fn swatches(self) -> [Color; 8] {
        let [yellow, aqua, blue, purple] =
            self.extra_swatches
                .unwrap_or([self.accent, self.sub, self.muted, self.line]);
        [
            self.bg,
            self.fg,
            self.love,
            yellow,
            self.secondary,
            aqua,
            blue,
            purple,
        ]
    }
}

const LEGACY_BUILTINS: usize = 10;

// KURO editor roles (bg, fg, surface, line, border, muted, gold, selection)
// and picker accents (red, yellow, green, aqua, blue, purple).
#[rustfmt::skip]
const KURO: &[(&str, [u32; 14])] = &[
    ("Kuro",     [0x0e0f0e, 0xd4cbbb, 0x171916, 0x2b2d28, 0x45483e, 0x77796f, 0xb8ab83, 0x30332a,
                  0xbc8076, 0xb8ab83, 0xa3a486, 0x9da898, 0x929e9b, 0xa493a1]),
    ("Sumi",     [0x101319, 0xc7cdd4, 0x181d25, 0x29313c, 0x424e5e, 0x77818e, 0x9caec0, 0x2b3543,
                  0xbc8076, 0x9caec0, 0xa3a486, 0x9da898, 0x929e9b, 0xa493a1]),
    ("Moss",     [0x111610, 0xcad0bb, 0x192017, 0x2d3829, 0x47533e, 0x79836f, 0xa9b590, 0x303e2b,
                  0xbc8076, 0xa9b590, 0xa3a486, 0x9da898, 0x929e9b, 0xa493a1]),
    ("Paradise", [0x151515, 0xe8e3e3, 0x1d1d1d, 0x2e2e2e, 0x424242, 0x858585, 0x8da3b9, 0x2e2e2e,
                  0xb66467, 0xd9bc8c, 0x8c977d, 0x8aa6a2, 0x8da3b9, 0xa988b0]),
    ("Paper",    [0xf2ecdf, 0x3c3831, 0xe9e1d1, 0xd3c9b6, 0xaca08a, 0x7c7567, 0x79623a, 0xdcd1bb,
                  0x9d0006, 0x79623a, 0x79740e, 0x427b58, 0x076678, 0x8f3f71]),
    ("Mist",     [0xedf1f3, 0x303c46, 0xe1e8ec, 0xcbd5db, 0x9baeb9, 0x697c88, 0x42677d, 0xccdce5,
                  0x9d0006, 0x79623a, 0x79740e, 0x427b58, 0x076678, 0x8f3f71]),
];

fn kuro_palettes() -> impl Iterator<Item = (String, Theme)> {
    KURO.iter().map(|(name, values)| {
        let [
            bg,
            fg,
            layer,
            line,
            border,
            muted,
            accent,
            selection,
            love,
            yellow,
            secondary,
            aqua,
            blue,
            purple,
        ] = values.map(color);
        (
            name.to_string(),
            Theme {
                bg,
                fg,
                layer,
                line,
                border,
                muted,
                accent,
                selection: Some(selection),
                sub: fg,
                secondary,
                love,
                extra_swatches: Some([yellow, aqua, blue, purple]),
            },
        )
    })
}

fn color(n: u32) -> Color {
    Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

// Canvas, sidebar, separator, text, secondary text, hints, focus, playing, heart.
#[rustfmt::skip]
const PALETTES: &[(&str, [u32; 9])] = &[
    ("Catppuccin Mocha",       [0x1e1e2e, 0x181825, 0x45475a, 0xcdd6f4, 0xbac2de, 0x9399b2, 0xcba6f7, 0xa6e3a1, 0xf38ba8]),
    ("Tokyo Night",            [0x1a1b26, 0x16161e, 0x3b4261, 0xc0caf5, 0xa9b1d6, 0x8794bf, 0x7aa2f7, 0x9ece6a, 0xf7768e]),
    ("Gruvbox Dark",           [0x282828, 0x1d2021, 0x504945, 0xebdbb2, 0xd5c4a1, 0xa89984, 0xfabd2f, 0xb8bb26, 0xfb4934]),
    ("Nord",                   [0x2e3440, 0x252a34, 0x4c566a, 0xeceff4, 0xd8dee9, 0xa4aec3, 0x88c0d0, 0xa3be8c, 0xd08790]),
    ("Kanagawa",               [0x1f1f28, 0x16161d, 0x54546d, 0xdcd7ba, 0xc8c093, 0x9a9ab0, 0xe6c384, 0x98bb6c, 0xe46876]),
    ("Everforest",             [0x2d353b, 0x232a2e, 0x4f585e, 0xd3c6aa, 0xc5bca6, 0x9da9a0, 0xa7c080, 0x83c092, 0xe67e80]),
    ("Rosé Pine",              [0x191724, 0x1f1d2e, 0x403d52, 0xe0def4, 0xc7c4da, 0x9692b1, 0xebbcba, 0x9ccfd8, 0xeb6f92]),
    ("Dracula",                [0x282a36, 0x21222c, 0x44475a, 0xf8f8f2, 0xdad9ed, 0xa5acd2, 0xbd93f9, 0x50fa7b, 0xff79c6]),
    ("Catppuccin Latte",       [0xeff1f5, 0xe6e9ef, 0xbcc0cc, 0x4c4f69, 0x5c5f77, 0x6c6f85, 0x8839ef, 0x206740, 0xd20f39]),
    ("Solarized Light",        [0xfdf6e3, 0xeee8d5, 0xcac5b6, 0x073642, 0x435d64, 0x526b72, 0x0068a8, 0x527200, 0xb42451]),
    ("One Dark",               [0x282c34, 0x21252b, 0x3e4451, 0xabb2bf, 0xc0c6d0, 0x89909e, 0x61afef, 0x98c379, 0xe06c75]),
    ("Solarized Dark",         [0x002b36, 0x073642, 0x28505a, 0x93a1a1, 0x839496, 0x71878d, 0x2aa198, 0x859900, 0xdc322f]),
    ("Gruvbox Light",          [0xfbf1c7, 0xebdbb2, 0xd5c4a1, 0x3c3836, 0x504945, 0x7c6f64, 0x8f3f71, 0x79740e, 0x9d0006]),
    ("Catppuccin Frappé",      [0x303446, 0x292c3c, 0x51576d, 0xc6d0f5, 0xb5bfe2, 0x949cbb, 0xca9ee6, 0xa6d189, 0xe78284]),
    ("Catppuccin Macchiato",   [0x24273a, 0x1e2030, 0x494d64, 0xcad3f5, 0xb8c0e0, 0x939ab7, 0xc6a0f6, 0xa6da95, 0xed8796]),
    ("Ayu Dark",               [0x0b0e14, 0x0f131a, 0x2d343e, 0xbfbdb6, 0xacb6bf, 0x8995a1, 0xe6b450, 0xaad94c, 0xf07178]),
    ("Monokai",                [0x272822, 0x1e1f1c, 0x49483e, 0xf8f8f2, 0xcfcfc2, 0xa5a392, 0x66d9ef, 0xa6e22e, 0xf92672]),
    ("Tokyo Night Storm",      [0x24283b, 0x1f2335, 0x414868, 0xc0caf5, 0xa9b1d6, 0x8794bf, 0x7dcfff, 0x9ece6a, 0xf7768e]),
    ("Rosé Pine Dawn",         [0xfaf4ed, 0xfffaf3, 0xdfdad9, 0x575279, 0x625e75, 0x797593, 0x907aa9, 0x286983, 0xb4637a]),
    ("Kanagawa Dragon",        [0x181616, 0x0d0c0c, 0x393836, 0xc5c9c5, 0xc4b28a, 0x8992a7, 0xc4746e, 0x8a9a7b, 0xe46876]),
];

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    download_dir: Option<String>,
    parallel_downloads: Option<usize>,
    discord_client_id: Option<String>,
    themes: Vec<Custom>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Custom {
    name: String,
    base: String,
    background: Option<String>,
    sidebar: Option<String>,
    separator: Option<String>,
    border: Option<String>,
    selection: Option<String>,
    text: Option<String>,
    subtext: Option<String>,
    muted: Option<String>,
    accent: Option<String>,
    playing: Option<String>,
    heart: Option<String>,
}

pub struct Settings {
    pub themes: Vec<(String, Theme)>,
    pub folder: PathBuf,
    pub parallel: usize,
    pub discord_client_id: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        let themes = PALETTES
            .iter()
            .map(|(name, values)| {
                let [bg, layer, line, fg, sub, muted, accent, secondary, love] = values.map(color);
                (
                    name.to_string(),
                    Theme {
                        bg,
                        layer,
                        line,
                        fg,
                        sub,
                        muted,
                        accent,
                        secondary,
                        love,
                        border: line,
                        selection: None,
                        extra_swatches: None,
                    },
                )
            })
            .chain(kuro_palettes())
            .collect();
        let folder = music_dir()
            .unwrap_or_else(|| expand("~/Music"))
            .join("Lilt");
        let id = option_env!("LILT_DISCORD_CLIENT_ID")
            .unwrap_or(include_str!("../discord-app-id.txt"))
            .trim();
        Self {
            themes,
            folder,
            parallel: 2,
            discord_client_id: crate::discord::valid_id(id).then(|| id.to_owned()),
        }
    }
}

impl Settings {
    // Older saves only had a numeric index, with user themes immediately
    // after the ten original palettes. New saves also store the name.
    pub fn restore_theme(&self, index: usize, name: Option<&str>) -> usize {
        if let Some(name) = name {
            return self.themes.iter().position(|(n, _)| n == name).unwrap_or(0);
        }
        let index = if index >= LEGACY_BUILTINS {
            index.saturating_add(PALETTES.len() + KURO.len() - LEGACY_BUILTINS)
        } else {
            index
        };
        if index < self.themes.len() { index } else { 0 }
    }

    pub fn load() -> Result<Self> {
        let path = BaseDirs::new()
            .context("Cannot find config directory")?
            .config_dir()
            .join("lilt/config.toml");
        match fs::read_to_string(path) {
            Ok(data) => Self::parse(&data),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn parse(data: &str) -> Result<Self> {
        let config: Config = toml::from_str(data)?;
        let mut settings = Self::default();
        if let Some(dir) = config.download_dir {
            let folder = expand(&dir);
            ensure!(
                folder.is_absolute(),
                "download_dir must be absolute or start with ~/"
            );
            settings.folder = folder;
        }
        if let Some(n) = config.parallel_downloads {
            ensure!((1..=4).contains(&n), "Choose 1 to 4 parallel downloads");
            settings.parallel = n;
        }
        if let Some(id) = config.discord_client_id {
            ensure!(
                crate::discord::valid_id(&id),
                "Expected a numeric Discord Application ID"
            );
            settings.discord_client_id = Some(id);
        }
        for item in config.themes {
            let mut t = settings
                .themes
                .iter()
                .find(|(name, _)| *name == item.base)
                .with_context(|| format!("Unknown base theme {}", item.base))?
                .1;
            for (dest, source) in [
                (&mut t.bg, item.background),
                (&mut t.layer, item.sidebar),
                (
                    &mut t.border,
                    item.border.or_else(|| item.separator.clone()),
                ),
                (&mut t.line, item.separator),
                (&mut t.fg, item.text),
                (&mut t.sub, item.subtext),
                (&mut t.muted, item.muted),
                (&mut t.accent, item.accent),
                (&mut t.secondary, item.playing),
                (&mut t.love, item.heart),
            ] {
                if let Some(s) = source {
                    *dest = parse_color(&s)?;
                }
            }
            if let Some(s) = item.selection {
                t.selection = Some(parse_color(&s)?);
            }
            let name = clean(&item.name);
            ensure!(!name.is_empty(), "Give each theme a name");
            settings.themes.push((name, t));
        }
        Ok(settings)
    }
}

fn parse_color(s: &str) -> Result<Color> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    ensure!(hex.len() == 6, "Expected #RRGGBB");
    Ok(color(u32::from_str_radix(hex, 16)?))
}
