use std::path::Path;

use mavericks_design::DesignTokens;
use mavericks_ipc::common::IpcError;
use mavericks_ipc::handoff::HandoffState;
use mavericks_session_broker::{BrokerError, HandoffStore};
use thiserror::Error;
use tracing::warn;

/// Errors returned when validating an explicit Option A handoff backdrop payload.
#[derive(Debug, Error)]
pub enum BackdropError {
    #[error("failed to read handoff state: {0}")]
    Broker(#[from] BrokerError),
    #[error("invalid handoff state: {0}")]
    Ipc(#[from] IpcError),
    #[error("failed to decode handoff JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("failed to read handoff file {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid hex color '{0}'")]
    InvalidColor(String),
}

/// Resolved Option A frame-1 backdrop state consumed by the compositor renderer.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionABackdrop {
    pub background_rgba: [f32; 4],
    pub accent_rgba: [f32; 4],
    pub theme: String,
    pub wallpaper_id: String,
    pub wallpaper_hash: String,
    pub transition_style: String,
    pub transition_duration_ms: u32,
    pub loaded_from_handoff: bool,
}

impl Default for OptionABackdrop {
    fn default() -> Self {
        Self::default_dark()
    }
}

impl OptionABackdrop {
    /// Returns the default dark Mavericks frame-1 backdrop from [`DesignTokens`].
    pub fn default_dark() -> Self {
        let tokens = DesignTokens::dark();
        let background_rgba = parse_hex_rgba(&tokens.colors.desktop_bg_start)
            .expect("DesignTokens::dark desktop_bg_start must be valid hex");
        let accent_rgba = parse_hex_rgba(&tokens.colors.accent)
            .expect("DesignTokens::dark accent must be valid hex");

        Self {
            background_rgba,
            accent_rgba,
            theme: "dark".to_string(),
            wallpaper_id: "mavericks-default".to_string(),
            wallpaper_hash: String::new(),
            transition_style: "spring".to_string(),
            transition_duration_ms: 280,
            loaded_from_handoff: false,
        }
    }

    /// Converts and validates an Option A [`HandoffState`] into renderer backdrop colors.
    pub fn from_handoff_state(state: &HandoffState) -> Result<Self, BackdropError> {
        state.validate_version()?;
        let tokens = DesignTokens::dark();
        let bg_hex = match state.theme.as_str() {
            // Preserve the dark palette baseline while allowing future theme variants.
            "midnight" => tokens.colors.desktop_bg_mid.as_str(),
            "indigo" => tokens.colors.desktop_bg_end.as_str(),
            _ => tokens.colors.desktop_bg_start.as_str(),
        };
        let background_rgba = parse_hex_rgba(bg_hex)
            .ok_or_else(|| BackdropError::InvalidColor(bg_hex.to_string()))?;
        let accent_rgba = parse_hex_rgba(&state.accent_color).unwrap_or_else(|| {
            parse_hex_rgba(&tokens.colors.accent).unwrap_or([0.2, 0.5, 0.9, 1.0])
        });

        Ok(Self {
            background_rgba,
            accent_rgba,
            theme: state.theme.clone(),
            wallpaper_id: state.wallpaper_id.clone(),
            wallpaper_hash: state.wallpaper_hash.clone(),
            transition_style: state.transition_style.clone(),
            transition_duration_ms: state.transition_duration_ms,
            loaded_from_handoff: true,
        })
    }

    /// Loads [`OptionABackdrop`] from a specific `HandoffState` JSON file path,
    /// falling back to [`OptionABackdrop::default_dark`] on missing or invalid input.
    pub fn load_from_path_or_default(path: &Path) -> Self {
        match Self::try_load_from_path(path) {
            Ok(backdrop) => backdrop,
            Err(err) => {
                warn!(
                    path = %path.display(),
                    error = %err,
                    "falling back to default dark backdrop"
                );
                Self::default_dark()
            }
        }
    }

    /// Loads [`OptionABackdrop`] from an explicit JSON file path without fallback.
    pub fn try_load_from_path(path: &Path) -> Result<Self, BackdropError> {
        let raw = std::fs::read_to_string(path).map_err(|source| BackdropError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let state: HandoffState = serde_json::from_str(&raw)?;
        Self::from_handoff_state(&state)
    }

    /// Loads [`OptionABackdrop`] from a [`HandoffStore`], falling back to the dark
    /// design token backdrop if absent or malformed.
    pub fn load_from_store_or_default(store: &HandoffStore) -> Self {
        match store.read_handoff() {
            Ok(state) => Self::from_handoff_state(&state).unwrap_or_else(|err| {
                warn!(error = %err, "invalid handoff version; using default dark backdrop");
                Self::default_dark()
            }),
            Err(err) => {
                warn!(error = %err, "handoff state unavailable; using default dark backdrop");
                Self::default_dark()
            }
        }
    }
}

/// Parses `#RRGGBB` or `#RRGGBBAA` hex color strings into normalized linear `[r, g, b, a]`.
pub fn parse_hex_rgba(hex: &str) -> Option<[f32; 4]> {
    let stripped = hex.strip_prefix('#')?;
    match stripped.len() {
        6 => {
            let r = u8::from_str_radix(&stripped[0..2], 16).ok()?;
            let g = u8::from_str_radix(&stripped[2..4], 16).ok()?;
            let b = u8::from_str_radix(&stripped[4..6], 16).ok()?;
            Some([
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                1.0,
            ])
        }
        8 => {
            let r = u8::from_str_radix(&stripped[0..2], 16).ok()?;
            let g = u8::from_str_radix(&stripped[2..4], 16).ok()?;
            let b = u8::from_str_radix(&stripped[4..6], 16).ok()?;
            let a = u8::from_str_radix(&stripped[6..8], 16).ok()?;
            Some([
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{OptionABackdrop, parse_hex_rgba};
    use mavericks_ipc::handoff::HandoffState;
    use mavericks_session_broker::HandoffStore;

    #[test]
    fn parses_hex_colors_and_rejects_invalid_strings() {
        let rgba = parse_hex_rgba("#0f172a").expect("#0f172a should parse");
        assert!((rgba[0] - (15.0 / 255.0)).abs() < 1e-6);
        assert!((rgba[1] - (23.0 / 255.0)).abs() < 1e-6);
        assert!((rgba[2] - (42.0 / 255.0)).abs() < 1e-6);
        assert_eq!(rgba[3], 1.0);

        let with_alpha = parse_hex_rgba("#3584e480").expect("#RRGGBBAA should parse");
        assert!((with_alpha[3] - (128.0 / 255.0)).abs() < 1e-6);

        assert_eq!(parse_hex_rgba("0f172a"), None);
        assert_eq!(parse_hex_rgba("#xyz123"), None);
        assert_eq!(parse_hex_rgba("#123"), None);
    }

    #[test]
    fn loads_handoff_backdrop_from_store_and_falls_back_cleanly() {
        let tmp =
            std::env::temp_dir().join(format!("mavericks-wm-handoff-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let store = HandoffStore::in_dir(&tmp);

        let fallback = OptionABackdrop::load_from_store_or_default(&store);
        assert!(!fallback.loaded_from_handoff);
        assert_eq!(fallback.background_rgba, parse_hex_rgba("#0f172a").unwrap());

        let mut handoff = HandoffState::new("mavericks-aurora", "sha256:abc");
        handoff.theme = "indigo".to_string();
        handoff.accent_color = "#ff7800".to_string();
        store.write_handoff(&handoff).unwrap();

        let loaded = OptionABackdrop::load_from_store_or_default(&store);
        assert!(loaded.loaded_from_handoff);
        assert_eq!(loaded.wallpaper_id, "mavericks-aurora");
        assert_eq!(loaded.accent_rgba, parse_hex_rgba("#ff7800").unwrap());
        assert_eq!(loaded.background_rgba, parse_hex_rgba("#1e1b4b").unwrap());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
