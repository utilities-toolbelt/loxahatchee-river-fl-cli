//! Command implementations — one thin module per domain. Each function takes a
//! shared [`Ctx`] plus its parsed arguments, calls the client, and hands the
//! result to the [`formatter`](crate::formatter). `main.rs` only wires args to
//! these.

pub mod account;
pub mod accounts;
pub mod auth;
pub mod bill;
pub mod bills;
pub mod completions;
pub mod config;
pub mod district;
pub mod documents;
pub mod history;
pub mod pay;
pub mod search;
pub mod self_update;
pub mod status;
pub mod summary;

use pk_cli_config::profile::StoredProfile;

use crate::acct::AccountId;
use crate::cli::{AccountArg, Cli, BIN};
use crate::client::Wipp;
use crate::config::Config;
use crate::credentials::Store;
use crate::error::AppError;
use crate::model::LinkedAccount;
use crate::signin::Signin;

/// Per-invocation context: the API client, the flags every command reads, and the
/// config. Built once in `main` and passed to each command. Nothing here reads a
/// keychain item: a guest read of a named account never does.
pub struct Ctx<'a> {
    pub api: Wipp,
    pub cli: &'a Cli,
    pub json: bool,
    pub verbose: bool,
    pub quiet: bool,
}

impl<'a> Ctx<'a> {
    pub fn new(cli: &'a Cli) -> Result<Self, AppError> {
        Ok(Ctx {
            api: Wipp::new(cli.wipp_id.clone())?,
            cli,
            json: cli.json,
            verbose: cli.verbose,
            quiet: cli.quiet,
        })
    }

    /// Emit a diagnostic line (stderr) when `--verbose` and not `--quiet`.
    pub fn log(&self, msg: &str) {
        if self.verbose && !self.quiet {
            eprintln!("{msg}");
        }
    }

    /// The profile of `--profile`, which a command that uses a login or a saved account
    /// needs. Without one it is exit 2, listing the profiles.
    pub fn profile(&self) -> Result<(Config, StoredProfile), AppError> {
        let cfg = Config::load()?;
        let name = self.cli.profile.require(&cfg.profiles, BIN)?;
        let stored = cfg.profiles.stored(&name)?;
        Ok((cfg, stored))
    }

    /// Run `f` with the profile's login.
    pub fn signin<T>(
        &self,
        f: impl FnOnce(&Signin<'_>) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let (cfg, profile) = self.profile()?;
        let store = Store::open()?;
        let signin = Signin::new(&store, &cfg, profile)?;
        f(&signin)
    }

    /// Sign in with the profile's stored password, once, for an authenticated command.
    /// The login and a fresh `id_token`.
    pub fn authed(&self) -> Result<(String, String), AppError> {
        self.signin(|s| {
            let token = s.connect(&self.api)?;
            Ok((s.username()?, token))
        })
    }

    /// Resolve an account id: the one named, which needs no profile and reads nothing
    /// stored; else that of `--profile`; else the single utility account linked to its
    /// login.
    pub fn resolve_account(&self, arg: &AccountArg) -> Result<AccountId, AppError> {
        if let Some(raw) = arg.account.as_deref().filter(|s| !s.trim().is_empty()) {
            return AccountId::parse(raw);
        }
        let (cfg, profile) = self.profile().map_err(|e| {
            e.with_note("name the account as NNNNNNN-N, or a profile whose account to read")
        })?;
        if let Some(raw) = cfg.account(&profile)? {
            return AccountId::parse(&raw);
        }
        if cfg.email(&profile)?.is_none() {
            let name = profile.name();
            return Err(
                AppError::Usage(format!("profile `{name}` has no account and no login"))
                    .with_remedy(format!(
                "pass the account as NNNNNNN-N, or set one with `{BIN} --profile {name} config \
                 set-account <NNNNNNN-N>`"
            )),
            );
        }
        let id = self.account_from_login()?;
        self.log(&format!("using your linked account {}", id.dashed()));
        Ok(id)
    }

    /// The single utility account linked to the login, if there's exactly one.
    fn account_from_login(&self) -> Result<AccountId, AppError> {
        let (_, token) = self.authed()?;
        let utils: Vec<LinkedAccount> =
            LinkedAccount::list_from(&self.api.billing_accounts(&token)?)
                .into_iter()
                .filter(LinkedAccount::is_utility)
                .collect();
        match utils.as_slice() {
            [one] => AccountId::parse(&one.account_id),
            [] => Err(AppError::NotFound(
                "no utility accounts linked to your login".into(),
            )),
            many => Err(AppError::Usage(format!(
                "{} utility accounts linked to your login — specify which (see `lrfl accounts`)",
                many.len()
            ))),
        }
    }
}
