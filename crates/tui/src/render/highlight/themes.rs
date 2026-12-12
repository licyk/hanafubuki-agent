// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The themes: the ones two-face bundles, by their kebab-case names, and
//! custom `<name>.tmTheme` files in the themes directory (the data
//! directory's `themes/`), which the interface names at launch.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use syntect::highlighting::{Theme, ThemeSet};
use two_face::theme::EmbeddedThemeName;

pub(crate) fn default_theme_name() -> &'static str {
    let (level, light) = crate::terminal_palette::ui_color_context();
    if level == crate::terminal_palette::StdoutColorLevel::Ansi16 {
        "ansi"
    } else if light {
        "catppuccin-latte"
    } else {
        "catppuccin-mocha"
    }
}
pub(crate) type ThemeCatalog = BTreeMap<String, Option<Theme>>;
// Each terminal installs its own catalog on the UI thread. A missing
// catalog means the picker still needs to ask this backend for its files.
thread_local! {
    static CUSTOM: RefCell<Option<Arc<ThemeCatalog>>> = const { RefCell::new(None) };
}

pub(crate) fn custom_themes() -> Option<Arc<ThemeCatalog>> {
    CUSTOM.with_borrow(Clone::clone)
}

pub(crate) fn cache_themes(catalog: Option<ThemeCatalog>) {
    CUSTOM.set(catalog.map(Arc::new));
}

pub(crate) fn needs_custom_theme(name: Option<&str>) -> bool {
    name.is_some_and(|name| embedded_theme(name).is_none())
}

pub(crate) fn configure_theme(
    name: Option<&str>,
    files: Result<Option<ThemeCatalog>, String>,
) -> Option<String> {
    super::set_syntax_theme(default_theme());
    match files {
        Ok(catalog) => {
            cache_themes(catalog);
            apply_theme_setting(name, custom_themes().as_deref())
        }
        Err(error) => {
            cache_themes(None);
            Some(error)
        }
    }
}

pub(crate) fn parse(files: BTreeMap<String, Vec<u8>>) -> ThemeCatalog {
    files
        .into_iter()
        .map(|(name, bytes)| {
            (
                name,
                ThemeSet::load_from_reader(&mut std::io::Cursor::new(bytes)).ok(),
            )
        })
        .collect()
}

pub(super) fn apply_theme_setting(
    name: Option<&str>,
    custom: Option<&ThemeCatalog>,
) -> Option<String> {
    let name = name?;
    match resolve_theme_by_name(name,custom){
        Some(theme)=>{super::set_syntax_theme(theme);None}
        None if custom.is_some_and(|catalog|catalog.contains_key(name))=>Some(format!("The server's theme \"{name}\" could not be read as a .tmTheme file.")),
        None=>Some(format!("The theme \"{name}\" was not found. Custom themes are read from themes/{name}.tmTheme on the server.")),
    }
}

pub(crate) fn resolve_theme_by_name(name: &str, custom: Option<&ThemeCatalog>) -> Option<Theme> {
    if let Some(embedded) = embedded_theme(name) {
        return Some(two_face::theme::extra().get(embedded).clone());
    }
    custom?.get(name)?.clone()
}

pub(super) fn default_theme() -> Theme {
    resolve_theme_by_name(default_theme_name(), None).unwrap_or_default()
}

/// Resolve rich foregrounds once per palette change, before highlighting any spans.
pub(super) fn for_terminal(
    mut theme: Theme,
    level: crate::terminal_palette::StdoutColorLevel,
) -> Theme {
    if level == crate::terminal_palette::StdoutColorLevel::Ansi256 {
        let mut palette = BTreeMap::new();
        for fg in theme.settings.foreground.iter_mut().chain(
            theme
                .scopes
                .iter_mut()
                .filter_map(|scope| scope.style.foreground.as_mut()),
        ) {
            if fg.a == 255 {
                let rgb = (fg.r, fg.g, fg.b);
                let index = palette
                    .entry(rgb)
                    .or_insert_with(|| crate::terminal_palette::nearest_xterm_index(rgb));
                *fg = syntect::highlighting::Color {
                    r: *index,
                    g: 0,
                    b: 0,
                    a: super::ANSI_ALPHA_INDEX,
                };
            }
        }
    }
    theme
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeEntry {
    pub(crate) name: String,
    pub(crate) is_custom: bool,
}

pub(crate) fn list_available_themes(custom: &ThemeCatalog) -> Vec<ThemeEntry> {
    let mut entries: Vec<_> = BUNDLED_THEMES
        .iter()
        .map(|(name, _)| ThemeEntry {
            name: (*name).to_string(),
            is_custom: false,
        })
        .collect();
    for (name, theme) in custom {
        if theme.is_some() && embedded_theme(name).is_none() {
            entries.push(ThemeEntry {
                name: name.clone(),
                is_custom: true,
            });
        }
    }
    entries.sort_by_cached_key(|entry| (entry.name.to_ascii_lowercase(), entry.name.clone()));
    entries
}

fn embedded_theme(name: &str) -> Option<EmbeddedThemeName> {
    BUNDLED_THEMES
        .iter()
        .find(|(bundled, _)| *bundled == name)
        .map(|(_, theme)| *theme)
}

/// Every theme two-face bundles, by the name `tui.theme` gives it.
const BUNDLED_THEMES: [(&str, EmbeddedThemeName); 32] = [
    ("1337", EmbeddedThemeName::Leet),
    ("ansi", EmbeddedThemeName::Ansi),
    ("base16", EmbeddedThemeName::Base16),
    ("base16-256", EmbeddedThemeName::Base16_256),
    (
        "base16-eighties-dark",
        EmbeddedThemeName::Base16EightiesDark,
    ),
    ("base16-mocha-dark", EmbeddedThemeName::Base16MochaDark),
    ("base16-ocean-dark", EmbeddedThemeName::Base16OceanDark),
    ("base16-ocean-light", EmbeddedThemeName::Base16OceanLight),
    ("catppuccin-frappe", EmbeddedThemeName::CatppuccinFrappe),
    ("catppuccin-latte", EmbeddedThemeName::CatppuccinLatte),
    (
        "catppuccin-macchiato",
        EmbeddedThemeName::CatppuccinMacchiato,
    ),
    ("catppuccin-mocha", EmbeddedThemeName::CatppuccinMocha),
    ("coldark-cold", EmbeddedThemeName::ColdarkCold),
    ("coldark-dark", EmbeddedThemeName::ColdarkDark),
    ("dark-neon", EmbeddedThemeName::DarkNeon),
    ("dracula", EmbeddedThemeName::Dracula),
    ("github", EmbeddedThemeName::Github),
    ("gruvbox-dark", EmbeddedThemeName::GruvboxDark),
    ("gruvbox-light", EmbeddedThemeName::GruvboxLight),
    ("inspired-github", EmbeddedThemeName::InspiredGithub),
    ("monokai-extended", EmbeddedThemeName::MonokaiExtended),
    (
        "monokai-extended-bright",
        EmbeddedThemeName::MonokaiExtendedBright,
    ),
    (
        "monokai-extended-light",
        EmbeddedThemeName::MonokaiExtendedLight,
    ),
    (
        "monokai-extended-origin",
        EmbeddedThemeName::MonokaiExtendedOrigin,
    ),
    ("nord", EmbeddedThemeName::Nord),
    ("one-half-dark", EmbeddedThemeName::OneHalfDark),
    ("one-half-light", EmbeddedThemeName::OneHalfLight),
    ("solarized-dark", EmbeddedThemeName::SolarizedDark),
    ("solarized-light", EmbeddedThemeName::SolarizedLight),
    ("sublime-snazzy", EmbeddedThemeName::SublimeSnazzy),
    ("two-dark", EmbeddedThemeName::TwoDark),
    ("zenburn", EmbeddedThemeName::Zenburn),
];
