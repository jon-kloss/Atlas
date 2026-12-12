//! The start-up colour theme: `--theme night|blueprint` or `ATLAS_THEME`
//! (#126). Settings screens arrive in M6; until then this is the only way to
//! choose Blueprint. Resolved like the layout setting: the flag wins, and a
//! bad environment value is ignored with a warning.

use atlas_api::Theme;

/// The environment variable that sets the start-up theme.
pub const THEME_ENV: &str = "ATLAS_THEME";

/// Parses `night` or `blueprint`, ignoring case and spaces.
///
/// # Errors
/// A message naming the accepted values.
pub fn parse_theme(value: &str) -> Result<Theme, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "night" => Ok(Theme::Night),
        "blueprint" => Ok(Theme::Blueprint),
        other => Err(format!(
            "unknown theme \"{other}\": expected night or blueprint"
        )),
    }
}

/// The theme to start with and a warning to print, if any. An empty
/// environment value counts as unset.
#[must_use]
pub fn resolve_theme(flag: Option<Theme>, env: Option<&str>) -> (Theme, Option<String>) {
    if let Some(theme) = flag {
        return (theme, None);
    }
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        None => (Theme::default(), None),
        Some(value) => match parse_theme(value) {
            Ok(theme) => (theme, None),
            Err(e) => (Theme::default(), Some(format!("{THEME_ENV} ignored: {e}"))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_and_rejects_others() {
        assert_eq!(parse_theme("night"), Ok(Theme::Night));
        assert_eq!(parse_theme(" Blueprint "), Ok(Theme::Blueprint));
        assert!(parse_theme("dark").is_err());
        assert!(parse_theme("").is_err());
    }

    #[test]
    fn flag_beats_environment() {
        assert_eq!(
            resolve_theme(Some(Theme::Night), Some("blueprint")),
            (Theme::Night, None)
        );
        assert_eq!(
            resolve_theme(None, Some("blueprint")),
            (Theme::Blueprint, None)
        );
    }

    #[test]
    fn bad_or_empty_environment_means_night() {
        let (theme, warning) = resolve_theme(None, Some("sepia"));
        assert_eq!(theme, Theme::Night);
        assert!(warning.unwrap().contains(THEME_ENV));
        assert_eq!(resolve_theme(None, Some("  ")), (Theme::Night, None));
        assert_eq!(resolve_theme(None, None), (Theme::Night, None));
    }
}
