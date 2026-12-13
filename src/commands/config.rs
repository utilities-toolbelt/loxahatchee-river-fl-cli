//! `config` — the account a profile reads when a command names none (not a secret).

use crate::acct::AccountId;
use crate::cli::ConfigAction;
use crate::commands::Ctx;
use crate::config::{self, Config, Settings};
use crate::error::AppError;

/// Set or clear the account of `--profile`, in one locked write.
fn set_account(ctx: &Ctx, account: Option<String>) -> Result<bool, AppError> {
    let (_, profile) = ctx.profile()?;
    let mut had = false;
    config::store().update(|cfg: &mut Config| {
        let mut settings: Settings = cfg.profiles.settings(profile.name())?;
        had = settings.account.is_some();
        settings.account = account.clone();
        cfg.profiles.set_settings(profile.name(), &settings)
    })?;
    Ok(had)
}

pub fn run(ctx: &Ctx, action: &ConfigAction) -> Result<(), AppError> {
    match action {
        ConfigAction::SetAccount { account } => {
            // Validate before saving so we never persist garbage.
            let id = AccountId::parse(account)?;
            set_account(ctx, Some(id.dashed()))?;
            if ctx.json {
                println!(
                    "{}",
                    serde_json::json!({ "default_account": id.dashed(), "saved": true })
                );
            } else if !ctx.quiet {
                println!("✓ default account set to {}", id.dashed());
            }
        }
        ConfigAction::Clear => {
            let removed = set_account(ctx, None)?;
            // The adopted profile took the account of the release before profiles once;
            // its plain file is not read after that.
            let (_, profile) = ctx.profile()?;
            let earlier = profile
                .legacy_credential()
                .and_then(|_| config::legacy::account());
            if ctx.json {
                println!("{}", serde_json::json!({ "cleared": removed }));
            } else if !ctx.quiet {
                println!(
                    "{}",
                    if removed {
                        "✓ cleared the default account"
                    } else {
                        "no default account was set"
                    }
                );
            }
            if let (Some(earlier), false) = (earlier, ctx.quiet) {
                eprintln!(
                    "note: the file of the release before profiles still names {earlier}; this \
                     release does not read it"
                );
            }
        }
        ConfigAction::Show => {
            let path = Config::path()?.display().to_string();
            let named = ctx
                .cli
                .profile
                .profile
                .as_deref()
                .filter(|p| !p.trim().is_empty());
            // One shape: `default_account` and `path` always; with `--profile` its name
            // and login, without it the profiles' names alone.
            let v = match named {
                Some(_) => {
                    let (cfg, profile) = ctx.profile()?;
                    serde_json::json!({
                        "default_account": cfg.account(&profile)?,
                        "path": path,
                        "profile": profile.name().as_str(),
                        "email": cfg.email(&profile)?,
                    })
                }
                None => {
                    let cfg = Config::load()?;
                    let names: Vec<&str> = cfg.profiles.names().map(|n| n.as_str()).collect();
                    serde_json::json!({
                        "default_account": null,
                        "path": path,
                        "profiles": names,
                    })
                }
            };
            if ctx.json {
                println!("{v}");
            } else {
                if let Some(p) = v["profile"].as_str() {
                    println!("profile: {p}");
                    println!("login: {}", v["email"].as_str().unwrap_or("none"));
                    match v["default_account"].as_str() {
                        Some(a) => println!("default account: {a}"),
                        None => println!("no default account set"),
                    }
                } else {
                    let names: Vec<&str> = v["profiles"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|n| n.as_str())
                        .collect();
                    match names.as_slice() {
                        [] => println!("no profiles (`lrfl profiles add <NAME>`)"),
                        names => println!(
                            "profiles: {} (each one's account: `lrfl --profile <NAME> config show`)",
                            names.join(", ")
                        ),
                    }
                }
                println!("stored at: {path}");
            }
        }
    }
    Ok(())
}
