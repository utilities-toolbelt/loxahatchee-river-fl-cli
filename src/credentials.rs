//! Where each profile's password is kept, and what came of its last try.
//!
//! - The profile that adopted the password from before profiles keeps it in the keychain
//!   item it was in: `com.piekstra.loxahatchee-river-fl`, named by the login it is for.
//!   The release before profiles finds it there. What came of its last try is in the
//!   vault beside it (`piekstra.lrfl` / `vault-key`).
//! - Every other profile has one vault entry for both.

use std::fmt;
use std::sync::Arc;

use pk_cli_auth::key::{self, KeyArgs};
use pk_cli_auth::password_guard::PasswordGuard;
use pk_cli_auth::refresh_lock::RefreshLock;
use pk_cli_auth::vault::{Held, KeyStore, Vault, KEY_UNUSABLE};
use pk_cli_config::profile::{ProfileName, StoredProfile};
use pk_cli_core::{output, CliError, Reason};
use pk_cli_secrets::{CredentialStore, QuietRead, Secret};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::cli::BIN;

/// The keychain service of the releases before profiles, where the adopted profile's
/// password stays.
pub const LEGACY_SERVICE: &str = "com.piekstra.loxahatchee-river-fl";

/// A secret string field of the bundle: a [`Secret`] (redacted `Debug`,
/// zeroized on drop) that serialises as the plain JSON string the item
/// carries. Read it only at the point of use, with [`Sensitive::expose`].
pub struct Sensitive(Secret);

impl Sensitive {
    pub fn new(value: impl Into<String>) -> Self {
        Sensitive(Secret::new(value))
    }

    /// Borrow the underlying secret. Use at the call site only — never log it.
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl From<&str> for Sensitive {
    fn from(value: &str) -> Self {
        Sensitive::new(value)
    }
}

impl From<String> for Sensitive {
    fn from(value: String) -> Self {
        Sensitive::new(value)
    }
}

impl Clone for Sensitive {
    fn clone(&self) -> Self {
        Sensitive::new(self.expose())
    }
}

impl PartialEq for Sensitive {
    fn eq(&self, other: &Self) -> bool {
        self.expose() == other.expose()
    }
}

impl Eq for Sensitive {}

impl fmt::Debug for Sensitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl Serialize for Sensitive {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.expose())
    }
}

impl<'de> Deserialize<'de> for Sensitive {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Sensitive::new)
    }
}

/// One profile's sign-in.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<Sensitive>,
    #[serde(flatten)]
    pub beside: Beside,
}

/// What is kept beside the password.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Beside {
    /// Whose password it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// What came of the last try of the password, which can stop the next one
    /// (`pk_cli_auth::password_guard`).
    #[serde(flatten)]
    pub guard: PasswordGuard,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let presence = if self.password.is_some() {
            "set"
        } else {
            "absent"
        };
        f.debug_struct("Credentials")
            .field("password", &presence)
            .finish()
    }
}

impl Credentials {
    /// A password the owner gave for `username`: what came of an earlier one says nothing
    /// about it.
    pub fn new_password(username: &str, password: &Secret) -> Result<Self, CliError> {
        Ok(Credentials {
            password: Some(Sensitive::new(password.expose())),
            beside: Beside {
                username: Some(username.to_string()),
                guard: PasswordGuard::for_new_password()?,
            },
        })
    }
}

/// The last part of a profile's vault entry, `<storage name>/credentials`.
const ENTRY: &str = "credentials";

/// Where the passwords are kept.
pub struct Store {
    /// The items of the releases before profiles.
    items: Arc<dyn KeyStore>,
    pub vault: Vault,
    /// Held around every write of a password, and around every send of one.
    pub lock: RefreshLock,
}

impl Store {
    /// The store every command uses. It opens nothing yet.
    pub fn open() -> Result<Store, CliError> {
        #[cfg(feature = "test-keys")]
        if let Some(dir) = test_keys::dir()? {
            return Ok(Self::at(Arc::new(test_keys::Files::at(&dir)), &dir));
        }
        Ok(Store {
            items: Arc::new(CredentialStore::new(LEGACY_SERVICE)),
            vault: Vault::for_binary(BIN)?,
            lock: RefreshLock::for_binary(BIN)?,
        })
    }

    /// A store over `keys` with its vault and its lock in `dir`: a test's.
    #[cfg(any(test, feature = "test-keys"))]
    pub fn at(keys: Arc<dyn KeyStore>, dir: &std::path::Path) -> Store {
        Store {
            vault: Vault::new(Arc::clone(&keys), dir.join("vault")),
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
            items: keys,
        }
    }

    fn entry(profile: &StoredProfile) -> String {
        profile.storage().entry(ENTRY)
    }

    /// What is stored for `profile`. An error that is not of a lost entry means the
    /// keychain did not give it, and nothing is lost.
    pub fn get(&self, profile: &StoredProfile) -> Result<Credentials, CliError> {
        let failed = |e| in_commands(e, profile.name());
        let entry = Self::entry(profile);
        let Some(username) = profile.legacy_credential() else {
            let held: Held<Credentials> = self.vault.held_json(&entry).map_err(failed)?;
            return Ok(held.map_lost(failed).into_result()?.unwrap_or_default());
        };
        let beside: Held<Beside> = self.vault.held_json(&entry).map_err(failed)?;
        let mut beside = beside.map_lost(failed).into_result()?.unwrap_or_default();
        beside.username = Some(username.to_string());
        Ok(Credentials {
            password: self.item(username)?.map(|s| Sensitive::new(s.expose())),
            beside,
        })
    }

    /// The item of `username`.
    fn item(&self, username: &str) -> Result<Option<Secret>, CliError> {
        self.items.get(username)
    }

    /// Write `new` where `before`, as it was read under the lock, differs. The record of a
    /// try comes first, so a run that is killed here has it.
    pub fn put(
        &self,
        profile: &StoredProfile,
        before: &Credentials,
        new: &Credentials,
    ) -> Result<(), CliError> {
        let failed = |e| in_commands(e, profile.name());
        let entry = Self::entry(profile);
        let Some(username) = profile.legacy_credential() else {
            return match new.password {
                None => self.vault.delete(&entry).map(drop),
                Some(_) => self.vault.put_json(&entry, new),
            }
            .map_err(failed);
        };
        let record = || -> Result<(), CliError> {
            if new.beside.guard != before.beside.guard {
                let mut beside = new.beside.clone();
                beside.username = None;
                self.vault.put_json(&entry, &beside).map_err(failed)?;
            }
            Ok(())
        };
        // Another password: the item first, so a write that fails leaves the old record over
        // the old password. The same one: a try is on record before anything else of it, and a
        // cleared record goes last.
        let record_first = new.password == before.password && new.beside.guard.record().is_some();
        if record_first {
            record()?;
        }
        match (&before.password, &new.password) {
            (old, Some(now)) if old.as_ref() != Some(now) => {
                self.items.set(username, &Secret::new(now.expose()))?;
            }
            (Some(_), None) => drop(self.items.delete(username)?),
            _ => {}
        }
        if !record_first {
            record()?;
        }
        Ok(())
    }

    /// The keychain items of the passwords from before profiles, removed with `auth reset`:
    /// their record is in the vault that goes, and a refused password must not outlive it.
    pub fn delete_items(
        &self,
        profiles: &pk_cli_config::profile::Profiles,
    ) -> Result<usize, CliError> {
        let mut removed = 0;
        for name in profiles.names() {
            if let Some(username) = profiles.legacy_credential(name) {
                removed += usize::from(self.items.delete(username)?);
            }
        }
        Ok(removed)
    }

    /// Whether a password could be stored, asked before one is asked for.
    pub fn before_signin(&self, profile: &StoredProfile) -> Result<(), CliError> {
        self.vault
            .before_signin()
            .map_err(|e| in_commands(e, profile.name()))?;
        self.lock.before_signin()
    }

    /// Delete everything kept for `profile`, by name, so no key is needed. Whether there
    /// was a password.
    pub fn delete(&self, profile: &StoredProfile) -> Result<bool, CliError> {
        let entry = Self::entry(profile);
        let Some(username) = profile.legacy_credential() else {
            return self.vault.delete(&entry);
        };
        let found = self.items.delete(username)?;
        self.vault.delete(&entry)?;
        Ok(found)
    }

    /// The username of the password from before profiles, when there is one.
    pub fn password_before_profiles(
        &self,
        username: Option<&str>,
    ) -> Result<Option<String>, CliError> {
        let Some(username) = username else {
            return Ok(None);
        };
        if let Some(e) = self.items.reach().failure() {
            return Err(e);
        }
        let found = match self.items.get_quiet(username)? {
            QuietRead::Found(_) => true,
            QuietRead::Absent => false,
            _ => self.items.get(username)?.is_some(),
        };
        Ok(found.then(|| username.to_string()))
    }

    /// `auth key`: read every keychain item `profile`'s commands can need, so that each
    /// dialog of a new build is answered now. It stops at the first one not given.
    pub fn check_keys(
        &self,
        profile: &StoredProfile,
        args: &KeyArgs,
        json: bool,
    ) -> Result<i32, CliError> {
        let name = profile.name();
        let mut checks = vec![self.vault.check_key(args)?];
        if let Some(username) = profile.legacy_credential() {
            if checks[0].failure().is_none() {
                checks.push(key::check_item(&self.items, username, args, |_| Ok(()))?);
            }
        }
        let checks: Vec<_> = checks
            .into_iter()
            .map(|c| {
                c.in_command(&format!("{BIN} auth key --profile {name}"))
                    .map_failure(|e| in_commands(e, name))
            })
            .collect();
        Ok(emit_keys(&checks, json))
    }
}

/// `auth-key/v1` of the first item that was not given, or else of the vault's key, with
/// `items` for each that was asked for. The exit code.
fn emit_keys(checks: &[key::KeyCheck], json: bool) -> i32 {
    let failed = checks.iter().find(|c| c.failure().is_some());
    let shown = failed.unwrap_or(&checks[0]);
    if json {
        let mut v = shown.to_json();
        let items = checks.iter().map(|c| {
            let mut item = c.to_json();
            if let Some(item) = item.as_object_mut() {
                item.retain(|k, _| {
                    ["read", "outcome", "dialog_needed", "grant"].contains(&k.as_str())
                });
            }
            item
        });
        v["items"] = Value::Array(items.collect());
        output::json(&v);
    } else {
        for c in checks {
            c.render();
        }
    }
    match failed.and_then(|c| c.failure()) {
        Some(e) => {
            if !json {
                eprintln!("error: {e}");
            }
            e.exit_code()
        }
        None => 0,
    }
}

/// The error of a lost entry or a lost key, with lrfl's own command as the way out.
fn in_commands(e: CliError, profile: &ProfileName) -> CliError {
    match e.reason() {
        Some(KEY_UNUSABLE) => e.with_remedy(format!(
            "`{BIN} auth reset` removes every entry of the vault and its key, for every \
             profile, and the passwords from before profiles with them; then store them again \
             with `{BIN} auth login --profile <NAME>`"
        )),
        Some(Reason::CredentialUnreadable) => e.with_remedy(format!(
            "`{BIN} auth logout --profile {profile}` removes it; then store the password again"
        )),
        _ => e,
    }
}

/// The keychain of the black-box tests: files under their own home. Each `lrfl` a test
/// runs is a new build, which a keychain item would make macOS ask about. In a build with
/// the feature `test-keys` alone, which no release has, so no variable moves a secret of
/// an installed `lrfl` into a file.
#[cfg(feature = "test-keys")]
mod test_keys {
    use std::path::{Path, PathBuf};

    use pk_cli_auth::vault::KeyStore;
    use pk_cli_core::private_file::{self, Replace};
    use pk_cli_core::CliError;
    use pk_cli_secrets::{Reach, Secret};

    /// The test's `lrfl` directory, when `$LRFL_TEST_KEYS` is set.
    pub fn dir() -> Result<Option<PathBuf>, CliError> {
        let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        if set("LRFL_TEST_KEYS").is_none() {
            return Ok(None);
        }
        match set("XDG_CONFIG_HOME") {
            Some(base) => Ok(Some(PathBuf::from(base).join(crate::cli::BIN))),
            None => Err(CliError::Usage(
                "LRFL_TEST_KEYS goes with XDG_CONFIG_HOME, so a test's sign-ins are never the \
                 owner's"
                    .into(),
            )),
        }
    }

    /// Owner-only files in an owner-only directory, one for each item.
    pub struct Files(PathBuf);

    impl Files {
        pub fn at(dir: &Path) -> Self {
            Self(dir.join("test-keys"))
        }
    }

    fn failed(e: std::io::Error) -> CliError {
        CliError::Keychain(format!("the test's key file: {e}"))
    }

    impl KeyStore for Files {
        fn get(&self, account: &str) -> Result<Option<Secret>, CliError> {
            match std::fs::read_to_string(self.0.join(account)) {
                Ok(v) => Ok(Some(Secret::new(v))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(failed(e)),
            }
        }
        fn set(&self, account: &str, value: &Secret) -> Result<(), CliError> {
            private_file::create_dir_all(&self.0).map_err(failed)?;
            let bytes = value.expose().as_bytes();
            private_file::write(&self.0.join(account), bytes, Replace::Always).map_err(failed)
        }
        fn delete(&self, account: &str) -> Result<bool, CliError> {
            match std::fs::remove_file(self.0.join(account)) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(failed(e)),
            }
        }
        fn reach(&self) -> Reach {
            Reach::Reachable
        }
    }

    #[cfg(all(test, unix))]
    #[test]
    fn the_files_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let keys = Files::at(dir.path());
        keys.set("user@example.com", &Secret::new("dummy")).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&keys.0), 0o700);
        assert_eq!(mode(&keys.0.join("user@example.com")), 0o600);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pk_cli_auth::vault::MemoryKeys;
    use pk_cli_config::profile::Profiles;

    fn profiles() -> (StoredProfile, StoredProfile) {
        let mut profiles = Profiles::default();
        let name = |n: &str| ProfileName::parse(n).unwrap();
        profiles
            .adopt_legacy(name("old"), "me@example.com")
            .unwrap();
        profiles.add(name("new"));
        let stored = |n: &str| profiles.stored(&name(n)).unwrap();
        (stored("old"), stored("new"))
    }

    fn store() -> (Arc<MemoryKeys>, Store, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let keys = Arc::new(MemoryKeys::new());
        (keys.clone(), Store::at(keys, dir.path()), dir)
    }

    #[test]
    fn the_adopted_password_stays_in_its_item() {
        let (keys, store, _dir) = store();
        let (old, new) = profiles();
        keys.set("me@example.com", &Secret::new("dummy-one"))
            .unwrap();
        let before = store.get(&old).unwrap();
        assert_eq!(before.beside.username.as_deref(), Some("me@example.com"));
        let mut after = before.clone();
        after.beside.guard = PasswordGuard::for_new_password().unwrap();
        store.put(&old, &before, &after).unwrap();
        assert_eq!(store.vault.entry_count().unwrap(), 1);
        let now = Credentials::new_password("me@example.com", &Secret::new("dummy-two")).unwrap();
        store.put(&old, &after, &now).unwrap();
        let item = keys.get("me@example.com").unwrap().unwrap();
        assert_eq!(item.expose(), "dummy-two");
        assert!(store.get(&new).unwrap() == Credentials::default());
        assert!(store.delete(&old).unwrap());
        assert!(keys.get("me@example.com").unwrap().is_none());
        assert_eq!(store.vault.entry_count().unwrap(), 0);
    }

    #[test]
    fn another_profile_has_one_entry() {
        let (keys, store, _dir) = store();
        let (_, new) = profiles();
        let creds = Credentials::new_password("you@example.com", &Secret::new("p")).unwrap();
        store.put(&new, &Credentials::default(), &creds).unwrap();
        assert!(store.get(&new).unwrap() == creds);
        assert!(keys.get("you@example.com").unwrap().is_none());
        assert!(store.delete(&new).unwrap());
    }

    #[test]
    fn the_debug_form_shows_no_password() {
        let creds = Credentials::new_password("u", &Secret::new("dummy-secret")).unwrap();
        assert!(!format!("{creds:?}").contains("dummy-secret"));
    }
}
