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
        }
        ConfigAction::Show => {
            let path = Config::path()?.display().to_string();
            let named = ctx
                .cli
                .profile
                .profile
                .as_deref()
                .filter(|p| !p.trim().is_empty());
            let v = match named {
                Some(_) => {
                    let (cfg, profile) = ctx.profile()?;
                    serde_json::json!({
                        "profile": profile.name().as_str(),
                        "email": cfg.email(&profile)?,
                        "default_account": cfg.account(&profile)?,
                        "path": path,
                    })
                }
                None => {
                    let mut v = serde_json::to_value(Config::load()?).unwrap_or_default();
                    v["path"] = path.into();
                    v
                }
            };
            if ctx.json {
                println!("{v}");
            } else {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            }
        }
    }
    Ok(())
}
