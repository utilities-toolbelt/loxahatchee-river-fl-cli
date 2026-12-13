//! `lrfl profiles`: what the shared command needs to know of this CLI.

use pk_cli_auth::profile::{remove_vault_leftover, vault_leftovers};
use pk_cli_config::profile::command::{update_in, Change, DropEntry, ProfileHost};
use pk_cli_config::profile::leftovers::{Leftover, Leftovers, LeftoversArgs};
use pk_cli_config::profile::{DefaultHelp, Profiles, StoredProfile};
use pk_cli_core::CliError;

use crate::cli::BIN;
use crate::config::{self, Config};
use crate::credentials::Store;

pub struct Host<'a> {
    pub store: &'a Store,
}

impl ProfileHost for Host<'_> {
    type Help = DefaultHelp;

    fn bin(&self) -> &str {
        BIN
    }

    fn load(&self) -> Result<Profiles, CliError> {
        Ok(Config::load()?.profiles)
    }

    fn save(&self, profiles: &Profiles) -> Result<(), CliError> {
        self.update(&mut |now| {
            *now = profiles.clone();
            Ok(())
        })
    }

    /// The adopted profile takes the account of the release before profiles, once, in
    /// the same locked write as the change.
    fn update(&self, change: Change<'_>) -> Result<(), CliError> {
        let mut with_seed = |profiles: &mut Profiles| {
            change(profiles)?;
            config::seed_in(profiles)
        };
        update_in(
            &config::store(),
            |cfg: &mut Config| &mut cfg.profiles,
            &mut with_seed,
        )
    }

    /// By name, so it needs no key. The files from before profiles stay: they hold no
    /// secret, and the release before profiles reads them.
    fn remove_data(&self, gone: &StoredProfile, drop_entry: DropEntry<'_>) -> Result<(), CliError> {
        self.store.vault.reachable()?;
        self.store
            .lock
            .forget_then(|| self.store.delete(gone), drop_entry)?;
        Ok(())
    }

    fn leftovers(&self, args: &LeftoversArgs, found: &mut Leftovers) -> Result<(), CliError> {
        vault_leftovers(&self.store.vault, args, &[], found)
    }

    fn remove_leftover(&self, left: &Leftover) -> Result<(), CliError> {
        self.store
            .lock
            .forget(|| remove_vault_leftover(&self.store.vault, left))?;
        Ok(())
    }

    /// The login the password from before profiles is kept under.
    fn legacy_credential(&self) -> Result<Option<String>, CliError> {
        self.store
            .password_before_profiles(config::legacy::email().as_deref())
    }
}
