//! Thin binary: parse arguments and dispatch into the library's `commands`.
//! All logic lives in the `loxahatchee_river_fl` crate (see `src/lib.rs`).

use clap::Parser;

use loxahatchee_river_fl::cli::{AuthCmd, Cli, Command, BIN};
use loxahatchee_river_fl::commands::{self, Ctx};
use loxahatchee_river_fl::config::Config;
use loxahatchee_river_fl::error::AppError;
use loxahatchee_river_fl::{credentials, mcp, profiles};

/// The family's flags, for the shared commands.
fn common(cli: &Cli) -> pk_cli_core::CommonArgs {
    pk_cli_core::CommonArgs {
        json: cli.json,
        quiet: cli.quiet,
        verbose: cli.verbose,
        no_color: cli.no_color,
    }
}

/// The variables the releases before 0.9.0 read: set, each says once what to do instead.
fn removed_variables() {
    for (var, instead) in [
        ("LRFL_EMAIL", "a profile's login: `lrfl --profile <NAME> auth login --email <EMAIL>`"),
        ("LRFL_PASSWORD", "a profile's stored password: `lrfl --profile <NAME> auth login`"),
        (
            "LRFL_ACCOUNT",
            "the account as an argument, or a profile's: `lrfl --profile <NAME> config set-account`",
        ),
    ] {
        if std::env::var_os(var).is_some() {
            eprintln!("warning: ${var} is no longer read; use {instead}");
        }
    }
}

fn run(cli: Cli) -> Result<(), AppError> {
    removed_variables();
    if cli.email.is_some() && !matches!(cli.command, Command::Login | Command::Auth(AuthCmd::Login))
    {
        return Err(AppError::Usage(
            "--email is a flag of `auth login` alone: a command takes the login of `--profile`"
                .into(),
        )
        .with_remedy("`lrfl --profile <NAME> auth login --email <EMAIL>`"));
    }
    // `completions` only needs the clap command definition, not a client/session.
    if let Command::Completions { shell } = &cli.command {
        return commands::completions::run(*shell);
    }

    // The server builds its own client, and reads nothing to list its tools.
    if let Command::Mcp(args) = &cli.command {
        return pk_cli_mcp::run(args, mcp::tools(&cli)?);
    }
    // A static document: it never reads the config.
    if let Command::Info = &cli.command {
        return commands::auth::info(&Ctx::new(&cli)?);
    }

    let ctx = Ctx::new(&cli)?;
    match &cli.command {
        Command::Summary(a) => commands::summary::run(&ctx, a),
        Command::Account(a) => commands::account::show(&ctx, a),
        Command::Balance(a) => commands::account::balance(&ctx, a),
        Command::Charges(a) => commands::account::charges(&ctx, a),
        Command::Status(a) => commands::status::run(&ctx, a),
        Command::History {
            account,
            since,
            years,
            limit,
        } => commands::history::run(&ctx, account, since.as_deref(), *years, *limit),
        Command::Pay { account, open } => commands::pay::pay(&ctx, account, *open),
        Command::Open(a) => commands::pay::open(&ctx, a),
        Command::Bill {
            account,
            open,
            save,
        } => commands::bill::run(&ctx, account, *open, save.as_deref()),
        Command::Bills { action } => commands::bills::run(&ctx, action),
        Command::Documents { action } => commands::documents::run(&ctx, action),
        Command::Search {
            query,
            limit,
            balances,
            full,
        } => commands::search::run(&ctx, query, *limit, *balances, *full),
        Command::District => commands::district::run(&ctx),
        Command::Config { action } => commands::config::run(&ctx, action),
        Command::Auth(AuthCmd::Reset(args)) => {
            let store = credentials::Store::open()?;
            let profiles = || Ok(Config::load()?.profiles);
            let items = || store.delete_items(&Config::load()?.profiles);
            pk_cli_auth::reset::Reset::new(BIN, "the district portal", &store.vault, &store.lock)
                .profiles(&profiles)
                .also(
                    "the keychain items of the passwords from before profiles: store each again \
                     with `lrfl auth login --profile <NAME>`",
                    &items,
                )
                .run(args, &common(&cli))
        }
        Command::Auth(cmd) => commands::auth::run(&ctx, cmd),
        Command::Profiles(cmd) => pk_cli_config::profile::command::run(
            cmd,
            &profiles::Host {
                store: &credentials::Store::open()?,
            },
            &common(&cli),
        ),
        Command::Login => commands::auth::login(&ctx),
        Command::Logout => commands::auth::logout(&ctx, false),
        Command::Whoami => commands::auth::whoami(&ctx),
        Command::Info => unreachable!("served before the context"),
        Command::Accounts { balances } => commands::accounts::run(&ctx, *balances),
        Command::SelfUpdate(args) => commands::self_update::run(&ctx, args),
        Command::Completions { .. } | Command::Mcp(_) => unreachable!("handled above"),
    }
}

fn main() {
    let cli = Cli::parse();
    let json_mode = cli.json;
    if let Err(e) = run(cli) {
        std::process::exit(pk_cli_core::output::fail(&e, json_mode));
    }
}
