//! One profile's portal login, as one command uses it, and the one place that sends its
//! password. The district's sign-in (SunGard/FIS) gives no lasting session, so each
//! command that needs it signs in once and gets a fresh `id_token`.

use std::cell::RefCell;

use pk_cli_auth::password_guard::{send_password, PasswordBlock, Sender, Why};
use pk_cli_auth::profile::store_renewal;
use pk_cli_config::profile::{ProfileName, StoredProfile};
use pk_cli_core::{CliError, Reason};
use pk_cli_secrets::Secret;

use crate::cli::BIN;
use crate::client::Wipp;
use crate::config::Config;
use crate::credentials::{Credentials, Sensitive, Store};

/// Seconds since 1970.
pub fn now() -> u64 {
    // The tests' clock, to reach the pause after an unknown outcome; in a build with the
    // feature `test-keys` alone, which no release has.
    #[cfg(feature = "test-keys")]
    if let Some(t) = std::env::var("LRFL_TEST_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return t;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub struct Signin<'a> {
    pub store: &'a Store,
    pub profile: StoredProfile,
    username: RefCell<Option<String>>,
    /// The account a command reads when it names none.
    pub active: Option<String>,
    /// The sign-in as this command read or wrote it last, under the lock.
    written: RefCell<Credentials>,
}

impl<'a> Signin<'a> {
    pub fn new(store: &'a Store, cfg: &Config, profile: StoredProfile) -> Result<Self, CliError> {
        Ok(Self {
            username: RefCell::new(cfg.email(&profile)?),
            active: cfg.account(&profile)?,
            store,
            profile,
            written: RefCell::default(),
        })
    }

    pub fn name(&self) -> &ProfileName {
        self.profile.name()
    }

    pub fn configured_username(&self) -> Option<String> {
        self.username.borrow().clone()
    }

    /// A username the profile was given while this command runs.
    pub fn set_username(&self, username: &str) {
        *self.username.borrow_mut() = Some(username.to_string());
    }

    pub fn username(&self) -> Result<String, CliError> {
        self.configured_username().ok_or_else(|| {
            let name = self.name();
            CliError::Usage(format!("no portal login is set for profile `{name}`")).with_remedy(
                format!("run `{BIN} auth login --profile {name} --email <EMAIL>`"),
            )
        })
    }

    fn profiles(&self) -> Result<pk_cli_config::profile::Profiles, CliError> {
        Ok(Config::load()?.profiles)
    }

    /// All that is stored, without the lock: to look at.
    pub fn stored(&self) -> Result<Credentials, CliError> {
        self.store.get(&self.profile)
    }

    /// All that is stored, to change. The lock is held.
    pub fn latest(&self) -> Result<Credentials, CliError> {
        let latest = self.stored()?;
        *self.written.borrow_mut() = latest.clone();
        Ok(latest)
    }

    /// Write what differs from the last read or write, while the profile is still there.
    /// The lock is held.
    pub fn put(&self, creds: &Credentials) -> Result<(), CliError> {
        store_renewal(
            || self.profiles(),
            &self.profile,
            |_| self.store.put(&self.profile, &self.written.borrow(), creds),
        )?;
        *self.written.borrow_mut() = creds.clone();
        Ok(())
    }

    /// Refuse a password stored for another username than the one configured now: it
    /// would go out under the wrong name.
    pub fn check_owner(&self, stored: &Credentials) -> Result<(), CliError> {
        let now = self.configured_username();
        let (Some(theirs), Some(now)) = (&stored.beside.username, &now) else {
            return Ok(());
        };
        if stored.password.is_none() || theirs.eq_ignore_ascii_case(now) {
            return Ok(());
        }
        let name = self.name();
        Err(CliError::Auth(format!(
            "the password stored for profile `{name}` is of another username than the one \
             set for it now; nothing was sent"
        ))
        .because(Reason::AccountMismatch)
        .with_remedy(format!(
            "store the password of this login with `{BIN} auth login --profile {name}`"
        )))
    }

    /// Sign in with the stored password, for a command that needs the login: the
    /// `id_token`.
    pub fn connect(&self, api: &Wipp) -> Result<String, CliError> {
        self.username()?;
        self.store.lock.hold(|| {
            let mut latest = self.latest()?;
            self.check_owner(&latest)?;
            self.send(api, &mut latest, Sender::Run)
        })
    }

    /// Send the stored password, once, and store what came of it. The lock is held and
    /// `latest` was read under it. Every password goes through here.
    pub fn send(
        &self,
        api: &Wipp,
        latest: &mut Credentials,
        sender: Sender<'_>,
    ) -> Result<String, CliError> {
        let username = self.username()?;
        if latest.password.is_none() {
            let name = self.name();
            return Err(
                CliError::Auth(format!("no password is stored for profile `{name}`"))
                    .because(Reason::NoCredential)
                    .with_remedy(format!("run `{BIN} auth login --profile {name}`")),
            );
        }
        let token = send_password(
            latest,
            |l| &mut l.beside.guard,
            now(),
            sender,
            |l| self.put(l),
            |block| self.blocked(block),
            |l| {
                let password = l.password.as_ref().map_or("", Sensitive::expose);
                api.fis_login(&username, &Secret::new(password))
            },
        )?;
        self.put(latest)?;
        Ok(token)
    }

    /// The error of a command that sends nothing, since of what came of an earlier try.
    pub fn blocked(&self, block: &PasswordBlock) -> CliError {
        let name = self.name();
        CliError::Auth(format!(
            "the password stored for profile `{name}` was sent on {}, and the portal {}; it was \
             not sent again, since failed sign-ins can lock the account",
            block.at,
            block.why.said()
        ))
        .because(block.why.reason())
        .with_remedy(self.way_on(block))
    }

    fn way_on(&self, block: &PasswordBlock) -> String {
        let name = self.name();
        let new = format!("`{BIN} auth login --profile {name}`");
        let retry = format!("`{BIN} auth retry --profile {name}`");
        match (block.why, &block.again_at) {
            (Why::OutcomeUnknown, Some(_)) => {
                format!("a command after that sends it once more by itself, and {retry} now")
            }
            (Why::OutcomeUnknown, None) => {
                format!("{retry} sends it once more; with another password, {new}")
            }
            (Why::Refused, _) => format!("with the password you use at the portal, {new}"),
            (Why::Locked, _) => format!(
                "unlock the login at the portal first; then {retry}, or with another password \
                 {new}"
            ),
            (Why::NeedsPerson, _) => {
                format!("sign in at the portal and do what it asks; then {retry}")
            }
        }
    }
}
