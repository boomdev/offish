use std::{collections::BTreeMap, fs, path::Path};

#[derive(serde::Serialize)]
pub struct Appearance {
    palette: Option<Palette>,
}

#[derive(serde::Serialize)]
struct Palette {
    colors: BTreeMap<String, String>,
    legacy_light: bool,
}

pub fn active() -> Option<Appearance> {
    let home = std::env::home_dir()?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    // Recent Omarchy versions moved the active theme from config to state.
    let current = [
        home.join(".local/state/omarchy/current"),
        config.join("omarchy/current"),
    ]
    .into_iter()
    .find(|path| path.join("theme").is_dir() || path.join("theme.name").is_file())?;
    Some(Appearance {
        palette: palette(&current.join("theme")),
    })
}

fn palette(path: &Path) -> Option<Palette> {
    let source = fs::read_to_string(path.join("colors.toml")).ok()?;
    let table = source.parse::<toml::Table>().ok()?;
    let colors = table
        .into_iter()
        .filter_map(|(key, value)| match value {
            toml::Value::String(value) => Some((key, value)),
            _ => None,
        })
        .collect();
    Some(Palette {
        colors,
        legacy_light: path.join("light.mode").is_file(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_current_palette_and_legacy_light_marker() {
        let theme =
            std::env::temp_dir().join(format!("offish-omarchy-theme-{}", std::process::id()));
        fs::create_dir(&theme).unwrap();
        fs::write(
            theme.join("colors.toml"),
            "background = '#cfbead' # comment\n",
        )
        .unwrap();
        fs::write(theme.join("light.mode"), "").unwrap();
        let result = palette(&theme).unwrap();
        fs::remove_dir_all(theme).unwrap();
        assert_eq!(result.colors["background"], "#cfbead");
        assert!(result.legacy_light);
    }
}
