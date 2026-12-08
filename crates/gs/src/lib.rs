//! GitStore CLI: resource commands use GraphQL; repository sync and seeding use public Git.
pub mod auth;
pub mod auth_storage;
pub mod authoring;
pub mod cli;
pub mod config;
pub mod credentials;
pub mod daemon_client;
pub mod daemon_protocol;
pub mod daemon_start;
pub mod deployment;
pub mod error;
pub mod export;
pub mod git;
pub mod graphql;
pub mod input;
pub mod output;
pub mod projections;
pub mod reference;
pub mod resource_catalog;
pub mod resources;
#[cfg(unix)]
pub mod runtime_credentials;
pub mod scoped_authoring;
pub mod seed;
pub mod seed_bundle;
pub mod seed_source;
pub mod watch;
pub mod watch_checkpoint;
use cli::*;
use credentials::Store;
use error::{Error, Result};
use serde_json::json;
pub(crate) fn initialize_http_tls() {
    static INITIALIZED: std::sync::Once = std::sync::Once::new();
    INITIALIZED.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}
fn namespace_origin(e: &config::Effective) -> String {
    match e.sources.get("namespace").map(String::as_str) {
        Some("flag") => "--namespace".into(),
        Some("environment") => "GITSTORE_NAMESPACE".into(),
        _ => format!("context \"{}\"", e.name),
    }
}
fn explain_selection_not_found(
    error: Error,
    s: &cli::Selection,
    e: &config::Effective,
    listing: bool,
) -> Error {
    match resources::Kind::parse(&s.kind) {
        Ok(kind) => resources::explain_not_found(
            error,
            kind,
            s.name.as_deref(),
            s.id.as_deref(),
            e.context.namespace.as_deref(),
            &namespace_origin(e),
            listing,
        ),
        Err(_) => error,
    }
}
fn missing_name(verb: &str, kind: &str) -> Error {
    Error::usage(&format!(
        "Missing {kind} name. Use: gs {verb} {kind} <name>, gs {verb} {kind}/<name> or gs {verb} {kind} --id <id>. Run gs {verb} --help for usage"
    ))
}
pub fn run() -> i32 {
    let parsed = cli::command()
        .try_get_matches()
        .and_then(|matches| <Cli as clap::FromArgMatches>::from_arg_matches(&matches));
    let mut cli = match parsed {
        Ok(c) => c,
        Err(e) => {
            let exit = if e.use_stderr() { 2 } else { 0 };
            if exit == 0 {
                let _ = e.print();
            } else {
                let args: Vec<_> = std::env::args().collect();
                let machine = args.windows(2).any(|a| {
                    matches!(a[0].as_str(), "-o" | "--output")
                        && matches!(a[1].as_str(), "json" | "yaml")
                }) || args
                    .iter()
                    .any(|a| matches!(a.as_str(), "--output=json" | "--output=yaml"));
                // An incomplete command prints its help or usage (argument names only,
                // never values) and fails. Other parse errors can echo user input, so
                // they stay generic.
                let incomplete = matches!(
                    e.kind(),
                    clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                        | clap::error::ErrorKind::MissingRequiredArgument
                        | clap::error::ErrorKind::MissingSubcommand
                );
                if incomplete && !machine {
                    let _ = e.print();
                } else {
                    output::diagnostic(
                        &Error::usage("Invalid command-line arguments; run gs --help"),
                        machine,
                    );
                }
            }
            return exit;
        }
    };
    // The Keychain dialog is a GUI prompt, so gate on stderr (diagnostics), not stdin,
    // which is commonly a pipe carrying `--password-stdin` input.
    credentials::allow_keychain_interaction(
        !cli.non_interactive && std::io::IsTerminal::is_terminal(&std::io::stderr()),
    );
    let result = cli
        .normalize()
        .and_then(|_| cli.preflight())
        .and_then(|_| dispatch(&cli));
    match result {
        Ok(()) => 0,
        Err(e) => {
            output::diagnostic(&e, matches!(cli.format(), Format::Json | Format::Yaml));
            e.exit
        }
    }
}
fn dispatch(cli: &Cli) -> Result<()> {
    if matches!(
        cli.command,
        Command::ApiResources { .. } | Command::Explain { .. }
    ) {
        return resource_catalog::dispatch(cli);
    }
    if matches!(cli.command, Command::Completion { .. } | Command::Reference) {
        return reference::dispatch(cli);
    }
    if deployment::is_local(&cli.command) {
        return deployment::dispatch(cli);
    }
    let prepared = if let Command::Api {
        command: ApiCommand::Graphql(a),
    } = &cli.command
    {
        Some(graphql::prepare(a)?)
    } else {
        None
    };
    match &cli.command {
        Command::Read(args) => {
            let _ = resources::Kind::parse(&args.selection.kind)?;
            if args.selection.name.is_none() && args.selection.id.is_none() {
                return Err(missing_name("read", &args.selection.kind));
            }
        }
        Command::Delete(s) => {
            let k = resources::Kind::parse(&s.kind)?;
            if matches!(cli.command, Command::Delete(_)) {
                k.can_delete()?;
            }
            if s.name.is_none() && s.id.is_none() {
                return Err(missing_name("delete", &s.kind));
            }
        }
        Command::List(a) => {
            // Shape check only: the profile lives in the config, which is not read yet.
            resources::list_request_for_profile(
                resources::Kind::parse(&a.kind)?,
                Some("preflight"),
                a.first,
                a.after.as_deref(),
                None,
            )?;
        }
        _ => {}
    }
    let p = config::path(cli)?;
    match &cli.command {
        Command::Context {
            command: ContextCommand::Use { name },
        } => {
            config::mutate(&p, |c| {
                if !c.contexts.contains_key(name) {
                    return Err(Error::usage("Context does not exist"));
                }
                c.current_context = Some(name.clone());
                Ok(())
            })?;
            return output::emit_kind(&json!({"context":name}), cli.format(), "ContextResult");
        }
        Command::Context {
            command: ContextCommand::List,
        } => {
            let c = config::load(&p)?;
            return output::emit_kind(&json!(c.contexts.iter().map(|(n,cx)|json!({"name":n,"endpoint":cx.endpoint,"account":cx.account,"selected":Some(n)==c.current_context.as_ref()})).collect::<Vec<_>>()),cli.format(), "ContextResult");
        }
        _ => {}
    }
    let cfg = config::load(&p)?;
    let e = cfg.effective(cli)?;
    let value = match &cli.command {
        Command::Seed(args) => {
            let value = seed::dispatch(cli, &e, args)?;
            return output::emit_kind(&value, cli.format(), "SeedResult");
        }
        Command::Context {
            command: ContextCommand::Show,
        } => e.summary(),
        Command::Config {
            command: ConfigCommand::Validate,
        } => json!({"valid":true,"effective":e.summary(),"credentialVerification":"not-checked"}),
        Command::Auth {
            command: AuthCommand::Switch { account },
        } => {
            config::mutate(&p, |c| {
                let cx = c
                    .contexts
                    .get_mut(&e.name)
                    .ok_or_else(|| Error::usage("Context missing"))?;
                if !cx.accounts.contains_key(account) {
                    return Err(Error::usage(
                        "Account does not belong to selected installation",
                    ));
                }
                cx.account = account.clone();
                Ok(())
            })?;
            json!({"account":account,"context":e.name})
        }
        Command::Auth {
            command: AuthCommand::Status,
        } => {
            let present = if cli.credential_file.is_some() || cli.credential_stdin {
                credentials::token(cli, &e)?;
                true
            } else {
                credentials::Native
                    .read(&credentials::key(&e, "graphql"))?
                    .is_some()
            };
            json!({"present":present,"verified":false,"account":e.context.account,"endpoint":e.context.endpoint})
        }
        Command::Auth {
            command: AuthCommand::Logout { remote: false },
        } => {
            let key = credentials::key(&e, "graphql");
            let removed = if e.context.accounts[&e.context.account].auth.is_some() {
                auth_storage::Storage::prepare(None, key)?.remove()?
            } else {
                credentials::Native.remove(&key)?
            };
            json!({"localRemoved":removed,"remoteInvalidation":"unsupported"})
        }
        Command::Auth {
            command:
                AuthCommand::Login(_) | AuthCommand::Refresh | AuthCommand::Logout { remote: true },
        } => auth::dispatch(cli, &e)?,
        Command::Auth {
            command: AuthCommand::Token,
        } => {
            use std::io::Write;
            let token = credentials::token(cli, &e)?;
            writeln!(std::io::stdout().lock(), "{}", token.expose())
                .map_err(|_| Error::new(1, "OUTPUT", "Cannot write token"))?;
            return Ok(());
        }
        Command::Api {
            command: ApiCommand::Graphql(_),
        } => {
            let request = prepared.as_ref().expect("prepared GraphQL request");
            let client = graphql::Client::new(
                &e.context.endpoint,
                credentials::token(cli, &e)?,
                cli.timeout(),
            )?;
            let reply = client.execute(request)?;
            output::emit_raw(&reply.body, cli.format())?;
            return reply.error.map_or(Ok(()), Err);
        }
        Command::Read(args) => {
            let s = &args.selection;
            e.profile()?;
            if args.authoring && !config::alpha9_or_later(e.context.contract_profile.as_deref()) {
                return Err(Error::unsupported(
                    "Authoring export requires the alpha.9 profile",
                ));
            }
            if cli.format() == Format::Yaml
                && !config::alpha9_or_later(e.context.contract_profile.as_deref())
            {
                return Err(Error::unsupported(
                    "DEP-005: hydrated YAML requires the alpha.9 profile",
                ));
            }
            let r = resources::selection_for_profile(
                s,
                e.context.namespace.as_deref(),
                e.context.contract_profile.as_deref(),
            )?;
            let _ = r;
            let client = graphql::Client::new(
                &e.context.endpoint,
                credentials::token(cli, &e)?,
                cli.timeout(),
            )?;
            let value = resources::read(
                &client,
                s,
                e.context.namespace.as_deref(),
                if args.authoring {
                    Format::Json
                } else {
                    cli.format()
                },
                e.context.contract_profile.as_deref(),
            )
            .map_err(|error| explain_selection_not_found(error, s, &e, false))?;
            if args.authoring {
                return export::emit(&value, e.context.contract_profile.as_deref());
            }
            value
        }
        Command::List(a) => {
            e.profile()?;
            if cli.format() == Format::Yaml
                && !config::alpha9_or_later(e.context.contract_profile.as_deref())
            {
                return Err(Error::unsupported(
                    "DEP-005: hydrated YAML requires the alpha.9 profile",
                ));
            }
            let kind = resources::Kind::parse(&a.kind)?;
            let _ = resources::list_request_for_profile(
                kind,
                e.context.namespace.as_deref(),
                a.first,
                a.after.as_deref(),
                e.context.contract_profile.as_deref(),
            )?;
            let client = graphql::Client::new(
                &e.context.endpoint,
                credentials::token(cli, &e)?,
                cli.timeout(),
            )?;
            resources::list(
                &client,
                kind,
                e.context.namespace.as_deref(),
                a.first,
                a.after.as_deref(),
                cli.format(),
                e.context.contract_profile.as_deref(),
            )
            .map_err(|error| {
                resources::explain_not_found(
                    error,
                    kind,
                    None,
                    None,
                    e.context.namespace.as_deref(),
                    &namespace_origin(&e),
                    true,
                )
            })?
        }
        Command::Delete(s) => {
            e.profile()?;
            let _ = resources::selection(s, e.context.namespace.as_deref())?;
            let client = graphql::Client::new(
                &e.context.endpoint,
                credentials::token(cli, &e)?,
                cli.timeout(),
            )?;
            resources::delete(
                &client,
                s,
                e.context.namespace.as_deref(),
                cli.format(),
                e.context.contract_profile.as_deref(),
            )
            .map_err(|error| explain_selection_not_found(error, s, &e, false))?
        }
        Command::Create(a) => {
            e.profile()?;
            let docs = authoring::load_for_profile(
                &a.files,
                e.context.namespace.as_deref(),
                cli.namespace.is_some(),
                e.context.contract_profile.as_deref(),
            )?;
            let client = graphql::Client::new(
                &e.context.endpoint,
                credentials::token(cli, &e)?,
                cli.timeout(),
            )?;
            let (v, error) =
                authoring::submit(&client, &docs, e.context.contract_profile.as_deref())?;
            output::emit_kind(&v, cli.format(), "MutationResult")?;
            return error.map_or(Ok(()), Err);
        }
        Command::Repository { command } => git::dispatch(cli, &e, command)?,
        Command::Watch(args) => return watch::dispatch(cli, &e, args),
        _ => return Err(Error::unsupported("M1 remote implementation pending")),
    };
    let kind = match &cli.command {
        Command::Read(_) => "ResourceRead",
        Command::List(_) => "ResourceList",
        Command::Delete(_) => "MutationResult",
        Command::Context { .. } => "ContextResult",
        Command::Config { .. } => "ConfigResult",
        Command::Auth { .. } => "AuthResult",
        Command::Repository { .. } => "OperationResult",
        _ => "Result",
    };
    output::emit_kind(&value, cli.format(), kind)
}
