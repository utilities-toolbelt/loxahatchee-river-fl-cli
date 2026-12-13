//! `auth login|logout|status|whoami|retry|key` for the profile of `--profile`, and `info`.
//! `auth reset` needs no profile and is run in `main.rs`.

use std::io::IsTerminal;

use pk_cli_auth::password_guard::{RetryArgs, RetryDone, Sender};
use pk_cli_auth::{AuthMethod, AuthStatus};
use pk_cli_core::confirm;
use serde_json::json;

use crate::cli::{AuthCmd, BIN};
use crate::commands::Ctx;
use crate::config::{self, Config, Settings};
use crate::credentials::Credentials;
use crate::error::AppError;
use crate::formatter;
use crate::signin::Signin;
use crate::util;

pub fn run(ctx: &Ctx, cmd: &AuthCmd) -> Result<(), AppError> {
    match cmd {
        AuthCmd::Login => login(ctx),
        AuthCmd::Logout(args) => logout(ctx, args.forget),
        AuthCmd::Status => status(ctx),
        AuthCmd::Whoami => whoami(ctx),
        AuthCmd::Retry(args) => retry(ctx, args),
        AuthCmd::Key(args) => {
            let code = ctx.signin(|s| s.store.check_keys(&s.profile, args, ctx.json))?;
            match code {
                0 => Ok(()),
                // The document is out; an error returned would print another.
                code => std::process::exit(code),
            }
        }
        AuthCmd::Reset(_) => unreachable!("needs no profile, run in main"),
    }
}

/// `auth status`: auth-status/v1 of the profile, with no request. Reads are anonymous
/// guest-view lookups, so no credential is *required*; one enables `accounts`/`whoami`.
pub fn status(ctx: &Ctx) -> Result<(), AppError> {
    ctx.signin(|s| {
        let stored = s.stored()?;
        let mismatch = s.check_owner(&stored).err();
        let usable = stored.password.is_some()
            && mismatch.is_none()
            && stored.beside.guard.blocked(crate::signin::now()).is_none();
        let mut st = AuthStatus::new(false, usable, AuthMethod::Password);
        st.username = s.configured_username();
        st.account = s.active.clone();
        st.credential_in_keychain = Some(stored.password.is_some());
        let record = stored.beside.guard.record();
        if ctx.json {
            let mut v = st.to_json();
            v["profile"] = json!(s.name().as_str());
            if let Some(block) = record {
                v["password_block"] = serde_json::to_value(block.status())
                    .map_err(|e| AppError::Other(format!("encoding the status: {e}")))?;
            }
            if let Some(e) = &mismatch {
                v["mismatch"] = e.to_json()["error"].clone();
            }
            pk_cli_core::output::json(&v);
        } else {
            st.render();
        }
        if !ctx.quiet {
            if let Some(block) = record {
                eprintln!("{}", s.blocked(block));
            }
            if let Some(e) = &mismatch {
                eprintln!("{e}");
            }
        }
        Ok(())
    })
}

/// `info` — cli-info/v1 capability discovery.
pub fn info(ctx: &Ctx) -> Result<(), AppError> {
    use pk_cli_core::info::{AuthInfo, CliInfo};
    let _ = ctx;
    let info = CliInfo::new(
        "lrfl",
        env!("CARGO_PKG_VERSION"),
        "https://github.com/utilities-toolbelt/loxahatchee-river-fl-cli",
        AuthInfo {
            required: false,
            method: "password".into(),
            login_hint: Some("lrfl auth login --profile <NAME>".into()),
        },
        &[
            "profiles",
            "summary",
            "account",
            "balance",
            "charges",
            "status",
            "history",
            "pay",
            "district",
            "accounts",
            "documents",
            "mcp",
        ],
    )
    .with_profiles(&[pk_cli_utility::PROFILE, pk_cli_documents::PROFILE]);
    pk_cli_core::output::json(&serde_json::to_value(&info).unwrap_or_default());
    Ok(())
}

/// The profile's login: the one it has, or for a profile that has none `--email` or one
/// typed at the screen, which is kept as its own. The adopted profile's is the name its
/// password is kept under.
fn email(s: &Signin<'_>, given: Option<&str>) -> Result<String, AppError> {
    let given = given.map(str::trim).filter(|e| !e.is_empty());
    match (s.configured_username(), given) {
        (Some(now), Some(given)) if !now.eq_ignore_ascii_case(given) => {
            Err(AppError::Usage(format!(
                "profile `{}` is for another login; another login is another profile (`{BIN} \
                 profiles add <NAME>`)",
                s.name()
            )))
        }
        (Some(now), _) => Ok(now),
        (None, Some(given)) => keep_email(s, given),
        (None, None) => {
            let typed = util::prompt_line("Portal email")?;
            keep_email(s, &typed)
        }
    }
}

fn keep_email(s: &Signin<'_>, email: &str) -> Result<String, AppError> {
    let profile = s.name();
    s.set_username(email);
    config::store().update(|cfg: &mut Config| {
        let mut settings: Settings = cfg.profiles.settings(profile)?;
        settings.email = Some(email.to_string());
        cfg.profiles.set_settings(profile, &settings)
    })?;
    Ok(email.to_string())
}

/// `auth login`: the password given is stored with the try it gets, so one the portal
/// refuses is on record and nothing sends it again.
pub fn login(ctx: &Ctx) -> Result<(), AppError> {
    ctx.signin(|s| {
        s.store.before_signin(&s.profile)?;
        let login = email(s, ctx.cli.email.as_deref())?;
        let password = util::read_password(&format!("Password for {login}: "))?;
        if password.is_empty() {
            return Err(AppError::Usage(
                "empty password — nothing to log in with".into(),
            ));
        }
        ctx.log(&format!("authenticating {login}…"));
        s.store.lock.hold(|| {
            s.latest()?;
            let mut latest = Credentials::new_password(&login, &password)?;
            s.send(&ctx.api, &mut latest, Sender::Run).map(drop)
        })?;
        if ctx.json {
            println!(
                "{}",
                json!({
                    "login": login,
                    "profile": s.name().as_str(),
                    "logged_in": true,
                    // Where the password is: the item from before profiles, or the vault.
                    "store": if s.profile.legacy_credential().is_some() { "keychain" } else { "vault" },
                })
            );
        } else if !ctx.quiet {
            println!(
                "✓ logged in as {login} — password stored for profile `{}`",
                s.name()
            );
        }
        Ok(())
    })
}

/// `auth logout` removes the profile's password and what came of its last try, by name,
/// with no request: the portal keeps no session to end. `--forget` also removes the
/// connector token of `lrfl mcp --http`. The profile stays.
pub fn logout(ctx: &Ctx, forget: bool) -> Result<(), AppError> {
    ctx.signin(|s| {
        let login = s.configured_username();
        let removed = s.store.lock.forget(|| s.store.delete(&s.profile))?;
        s.store.vault.clear_if_empty()?;
        let token = match forget {
            true => Some(
                pk_cli_secrets::CredentialStore::for_binary(BIN)
                    .delete(pk_cli_mcp::HTTP_TOKEN_ACCOUNT),
            ),
            false => None,
        };
        if ctx.json {
            let mut out = json!({ "removed": removed, "profile": s.name().as_str() });
            if let Some(login) = &login {
                out["login"] = login.as_str().into();
            }
            if let Some(Ok(token_removed)) = &token {
                out["connector_token_removed"] = (*token_removed).into();
            }
            println!("{out}");
        } else if !ctx.quiet {
            match removed {
                true => println!("✓ removed the password stored for profile `{}`", s.name()),
                false => println!("no password was stored for profile `{}`", s.name()),
            }
        }
        if let (Some(Ok(token_removed)), false) = (&token, ctx.quiet) {
            eprintln!("{}", pk_cli_mcp::forget_note(BIN, *token_removed));
        }
        match token {
            Some(Err(e)) => Err(AppError::Keychain(format!(
                "the connector token of `lrfl mcp --http` could not be removed ({}) and would \
                 still open the connector; run `lrfl auth logout --forget --profile {}` again",
                e.message(),
                s.name()
            ))),
            _ => Ok(()),
        }
    })
}

/// `auth retry`: a person has the stored password sent once more, after a try that stops
/// every command from doing so.
fn retry(ctx: &Ctx, args: &RetryArgs) -> Result<(), AppError> {
    ctx.signin(|s| {
        confirm::require_confirmable(
            args.force,
            std::io::stdin().is_terminal(),
            "send the stored password once more",
        )?;
        let stored = s.stored()?;
        let Some(block) = stored.beside.guard.record().cloned() else {
            let done = RetryDone::nothing(stored.password.is_some(), None);
            if ctx.json {
                pk_cli_core::output::json(&serde_json::to_value(&done).unwrap_or_default());
            } else if !ctx.quiet {
                eprintln!(
                    "nothing to retry: no failed try holds back the password of profile `{}`",
                    s.name()
                );
            }
            return Ok(());
        };
        confirm::confirm(
            args.force,
            &format!(
                "The password was sent on {} and the portal {}. Send it once more? Failed \
                 sign-ins can lock the login",
                block.at,
                block.why.said()
            ),
        )?;
        s.store.lock.hold(|| {
            let mut latest = s.latest()?;
            s.check_owner(&latest)?;
            s.send(&ctx.api, &mut latest, Sender::Person(&block))
                .map(drop)
        })?;
        if ctx.json {
            pk_cli_core::output::json(
                &serde_json::to_value(RetryDone::new(None)).unwrap_or_default(),
            );
        } else if !ctx.quiet {
            eprintln!("signed in; commands send the password again");
        }
        Ok(())
    })
}

/// `auth whoami`: signs in once and shows the identity the portal's token names.
pub fn whoami(ctx: &Ctx) -> Result<(), AppError> {
    ctx.signin(|s| {
        let login = s.configured_username();
        if s.stored()?.password.is_none() {
            formatter::print_whoami(login.as_deref(), None, ctx.json);
            return Ok(());
        }
        ctx.log("verifying the stored password with the portal…");
        let token = s.connect(&ctx.api)?;
        let claims = util::decode_jwt_claims(&token);
        formatter::print_whoami(login.as_deref(), claims.as_ref(), ctx.json);
        Ok(())
    })
}
