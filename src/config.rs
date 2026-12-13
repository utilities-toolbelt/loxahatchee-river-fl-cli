//! What lrfl keeps on disk that is not a secret: the profiles, and for each the portal
//! login (email) and the default account number. The password is never here (see
//! [`crate::credentials`]).
//!
//! The profiles are in `${XDG_CONFIG_HOME:-~/.config}/loxahatchee-cli/config.json`
//! (`pk-cli-config`). Beside it are the two plain files of the releases before
//! profiles, `account` and `session-email`. They are read for the profile that adopted
//! that sign-in, and never written, so that a release before profiles still finds them.

use std::path::PathBuf;

use pk_cli_config::profile::{Profiles, StoredProfile};
use pk_cli_config::ConfigStore;
use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// The config folder, the same one the releases before profiles used.
pub const APP_DIR: &str = "loxahatchee-cli";

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    /// The profiles, one for each portal login.
    #[serde(default, skip_serializing_if = "Profiles::is_empty")]
    pub profiles: Profiles,
}

/// What the config keeps for one profile.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// The portal login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The account a command reads when it names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// For the adopted profile: the account of the release before profiles was taken
    /// over, once. The plain file is not read after that, so `config clear` clears.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seeded: bool,
}

pub fn store() -> ConfigStore {
    ConfigStore::new(APP_DIR)
}

impl Config {
    pub fn load() -> Result<Config, AppError> {
        store().load()
    }

    /// The resolved config file path.
    pub fn path() -> Result<PathBuf, AppError> {
        store().path()
    }

    pub fn settings(&self, profile: &StoredProfile) -> Result<Settings, AppError> {
        self.profiles.settings(profile.name())
    }

    /// The login `profile` signs in with: for the adopted profile the one its password
    /// is kept under, else its own.
    pub fn email(&self, profile: &StoredProfile) -> Result<Option<String>, AppError> {
        if let Some(email) = profile.legacy_credential() {
            return Ok(Some(email.to_string()));
        }
        Ok(self.settings(profile)?.email)
    }

    /// `profile`'s default account. The adopted profile's was taken from the release
    /// before profiles once, at `profiles adopt` ([`seed`]).
    pub fn account(&self, profile: &StoredProfile) -> Result<Option<String>, AppError> {
        Ok(self
            .settings(profile)?
            .account
            .filter(|a| !a.trim().is_empty()))
    }
}

/// Give the adopted profile the account of the release before profiles, once: run after
/// every change of the profiles, it does nothing after the first time.
pub fn seed() -> Result<(), AppError> {
    store().update(|cfg: &mut Config| {
        let names: Vec<_> = cfg.profiles.names().cloned().collect();
        for name in names {
            if cfg.profiles.legacy_credential(&name).is_none() {
                continue;
            }
            let mut settings: Settings = cfg.profiles.settings(&name)?;
            if settings.seeded {
                continue;
            }
            settings.seeded = true;
            if settings.account.is_none() {
                settings.account = legacy::account();
            }
            cfg.profiles.set_settings(&name, &settings)?;
        }
        Ok(())
    })
}

/// The plain files of the releases before profiles. Read only.
pub mod legacy {
    use std::path::PathBuf;

    /// `${XDG_CONFIG_HOME:-~/.config}/loxahatchee-cli`.
    fn dir() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join(super::APP_DIR))
    }

    fn read(name: &str) -> Option<String> {
        let s = std::fs::read_to_string(dir()?.join(name)).ok()?;
        let s = s.trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// The default account `lrfl config set-account` saved before profiles.
    pub fn account() -> Option<String> {
        read("account")
    }

    /// The login `lrfl login` saved before profiles; its password is in the keychain
    /// item of that name.
    pub fn email() -> Option<String> {
        read("session-email")
    }
}
