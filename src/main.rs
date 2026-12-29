//! `qshelf` command line.
//!
//! The binary's only jobs are to parse arguments, open the vault, dispatch, and
//! turn an error into the right exit code. Every decision that matters lives in
//! the library, where it can be tested without a process.

use clap::builder::styling::{AnsiColor, Effects, Styles};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

use qshelf::cmd::{self, Ctx};
use qshelf::config::Config;
use qshelf::error::Error;
use qshelf::help;
use qshelf::style::Style;
use qshelf::vault::{State, Vault};
use qshelf::warn::Warner;

/// clap's own palette, matched to the fleet house style so `--help` and the
/// front door are visibly the same product: cyan headers, green literals,
/// yellow placeholders, red errors.
///
/// clap disarms all of this by itself when stdout is not a terminal or
/// `NO_COLOR` is set. `--no-color` needs separate handling because it is *our*
/// flag and clap has already rendered `--help` by the time we could read it —
/// see the `ColorChoice` the builder is given in `main`.
const HELP_STYLES: Styles = Styles::styled()
    .header(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .usage(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .literal(AnsiColor::Green.on_default())
    .placeholder(AnsiColor::Yellow.on_default())
    .valid(AnsiColor::Green.on_default())
    .invalid(AnsiColor::Yellow.on_default().effects(Effects::BOLD))
    .error(AnsiColor::Red.on_default().effects(Effects::BOLD));

#[derive(Parser, Debug)]
#[command(
    name = "qshelf",
    version,
    styles = HELP_STYLES,
    max_term_width = 80,
    about = "Quarantine files instead of deleting them — mechanics in QUARANTINE.md",
    long_about = "AGENTS (LLMs): run `qshelf --llm-guide` first. It prints the embedded\n\
        agent guide — verbs, exit codes, laws, gotchas. Add `--json` for one\n\
        JSON object. It needs no vault.\n\n\
        qshelf sets files aside in ~/.quarantine instead of deleting them.\n\
        Validation always runs first and alone. The move is the sole mutating\n\
        step of its phase. Only `close --outcome deleted` destroys anything,\n\
        and it refuses without a written attestation naming Michel.\n\n\
        That attestation is friction plus an audit record, not authentication.\n\
        Anyone can write one. What it buys is that the words are preserved in\n\
        the manifest for Michel to read afterwards: a signature line, not a\n\
        lock.\n\n\
        Judgment stays with you — WHETHER, and --reason. The mechanics are\n\
        here. Per verb: `qshelf help <verb>`.\n\n\
        Vault root: $QSHELF_ROOT, else ~/.quarantine.\n\nExamples:\n  qshelf put /abs/path --reason \"why\" --task t1\n  qshelf restore <ITEM>                     never overwrites\n  qshelf report --since 2026-12-01          the close-out section\n  qshelf doctor                               prove the platform guarantees\n  qshelf laws                                 every refusal, and why\n  qshelf skill <DIR>                          agent skill adapters",
    after_help = "Exit codes:\n  0  done\n  1  I/O or environment failure\n  2  refused — the tool working; read the law it cites\n  3  integrity failure — stop and report\n\nFull agent guide: qshelf --llm-guide"
)]
struct Cli {
    /// Print without colour (also: NO_COLOR, non-TTY stdout).
    #[arg(long, global = true)]
    no_color: bool,

    /// Optional so a bare `qshelf` opens the front door instead of clap's flag
    /// dump. A first run should be told what to type, not handed a reference.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Set one path aside: validate, move, record.
    Put(PutArgs),
    /// List what is set aside.
    List(ListArgs),
    /// Put an item back where it came from (never overwrites).
    Restore(RestoreArgs),
    /// Keep an item quarantined deliberately, still recoverable.
    Hold(ItemArgs),
    /// Finish an item; the only verb that destroys.
    ///
    /// With --outcome deleted it destroys the payload. It refuses without a
    /// written attestation naming Michel: friction plus an audit record,
    /// not authentication.
    Close(CloseArgs),
    /// One-screen summary of the vault.
    Status(StatusArgs),
    /// Walk shelved items one at a time: restore, hold, or leave.
    Review(ReviewArgs),
    /// Filter items in the derived index.
    ///
    /// Ask the index by system, task, state, outcome, or date.
    Query(QueryArgs),
    /// Emit the close-out "Quarantined" section for a date window.
    Report(ReportArgs),
    /// Print shell completions to stdout.
    Completions(CompletionsArgs),
    /// Write man pages into a directory.
    ///
    /// qshelf.1 plus one page per verb. Refuses to overwrite without --force.
    Man(ManArgs),
    /// Write agent skill adapters into a directory.
    ///
    /// Generic SKILL.md, Claude/Codex/Muse variants, and an AGENTS.md
    /// snippet, generated from the binary. Refuses to overwrite without
    /// --force.
    Skill(SkillArgs),
    /// Check this platform can keep the vault's guarantees.
    ///
    /// Filesystem and the FAT law, owner-only access, INDEX.md drift,
    /// ledger agreement, temp writability, and symlink probes. Read-only
    /// about the vault; exits nonzero on any failing check.
    Doctor(DoctorArgs),
    /// Copy a database into db/; source untouched.
    ///
    /// A SQLite file copy, or --pg with pg_dump. The source is never moved
    /// or written.
    Db(DbArgs),
    /// Rebuild the derived ledger from the manifests.
    Reindex(ReindexArgs),
    /// Print every law this tool enforces.
    Laws,
}

#[derive(Args, Debug)]
struct PutArgs {
    /// Exactly one path. No globs — the shell must not be able to hand this
    /// verb more than one target.
    path: PathBuf,

    /// Why this is being set aside — one honest sentence, recorded verbatim.
    #[arg(long)]
    reason: String,

    /// Task slug for the item directory name (default: adhoc).
    #[arg(long)]
    task: Option<String>,

    /// System or repository name for the item directory (default: the target's
    /// repository, else its containing directory).
    #[arg(long)]
    system: Option<String>,

    /// Who is acting (default: $QSHELF_IDENTITY, else user@host).
    #[arg(long)]
    by: Option<String>,

    /// Required to quarantine a directory, which moves the whole tree.
    #[arg(long)]
    dir: bool,
}

#[derive(Args, Debug)]
struct ListArgs {
    /// List held/ instead of inbox/.
    #[arg(long, group = "which")]
    held: bool,
    /// List closed/ instead of inbox/.
    #[arg(long, group = "which")]
    closed: bool,
    /// List db/ instead of inbox/.
    #[arg(long, group = "which")]
    db: bool,

    /// Machine-readable output: one JSON object instead of the human page.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct RestoreArgs {
    /// Item directory name, as shown by `qshelf list`.
    item: String,
    /// Restore somewhere else, when the original path is occupied or gone.
    #[arg(long)]
    to: Option<PathBuf>,

    /// Verify the payload and report where it would land, without moving
    /// anything. Every refusal that applies to a real restore applies here.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args, Debug)]
struct StatusArgs {
    /// Machine-readable output: one JSON object instead of the human page.
    #[arg(long)]
    json: bool,

    /// Per-item size breakdown: the largest items first (top 20).
    #[arg(long)]
    disk: bool,
}

#[derive(Args, Debug)]
struct ReindexArgs {
    /// Delete the database file before rebuilding, rather than emptying its
    /// tables. Use this when the file itself is damaged or from a newer qshelf.
    #[arg(long)]
    drop: bool,
}

#[derive(Args, Debug)]
struct DbArgs {
    /// SQLite database file to copy into db/.
    #[arg(conflicts_with = "pg")]
    source: Option<String>,

    /// PostgreSQL database to dump with pg_dump (custom format).
    #[arg(long)]
    pg: Option<String>,

    /// PostgreSQL host (passed to pg_dump; PGHOST also works).
    #[arg(long)]
    host: Option<String>,

    /// PostgreSQL port.
    #[arg(long)]
    port: Option<String>,

    /// PostgreSQL user (passed to pg_dump; PGUSER also works).
    #[arg(long)]
    user: Option<String>,

    /// Why this copy is being taken — recorded beside it in INDEX.md.
    #[arg(long)]
    reason: String,
}

#[derive(Args, Debug)]
struct DoctorArgs {
    #[arg(long, help = "emit the report as JSON")]
    json: bool,
}

#[derive(Args, Debug)]
struct CompletionsArgs {
    /// Which shell to generate for.
    shell: clap_complete::Shell,
}

#[derive(Args, Debug)]
struct ManArgs {
    /// Directory to write the pages into (created if missing).
    dir: PathBuf,

    /// Replace pages that already exist there (regenerate after an
    /// upgrade). The new set is staged first, so a failure leaves the
    /// existing pages as they were.
    #[arg(long)]
    force: bool,
}

#[derive(Args, Debug)]
struct SkillArgs {
    /// Directory to write the skill adapters into (created if missing).
    dir: PathBuf,

    /// Replace adapter files that already exist there (regenerate after
    /// an upgrade). Without it, any occupied destination refuses the
    /// whole set before anything is written.
    #[arg(long)]
    force: bool,
}

#[derive(Args, Debug)]
struct ReviewArgs {
    /// Which shelved state to walk. Default: inbox. Held items offer
    /// restore/leave only (they are already held).
    #[arg(long, value_parser = ["inbox", "held"])]
    state: Option<String>,
}

#[derive(Args, Debug)]
struct QueryArgs {
    /// Only items from this system (the item name's system slot).
    #[arg(long)]
    system: Option<String>,

    /// Only items quarantined under this task slug.
    #[arg(long)]
    task: Option<String>,

    /// Only items in this state.
    #[arg(long, value_parser = ["inbox", "held", "closed", "db"])]
    state: Option<String>,

    /// Only items whose outcome text contains this (e.g. `restored`).
    #[arg(long)]
    outcome: Option<String>,

    /// Quarantined on or after this date (YYYY-MM-DD).
    #[arg(long)]
    since: Option<String>,

    /// Quarantined on or before this date (YYYY-MM-DD, inclusive).
    #[arg(long)]
    until: Option<String>,

    /// Machine-readable output: one JSON object instead of the human page.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct ReportArgs {
    /// Window start, inclusive (YYYY-MM-DD). Required: a report without a
    /// window dumps the vault's whole history into every close-out.
    #[arg(long)]
    since: String,

    /// Window end, inclusive (YYYY-MM-DD). Default: today.
    #[arg(long)]
    until: Option<String>,

    /// Machine-readable output: one JSON object instead of the markdown.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct ItemArgs {
    /// Item directory name, as shown by `qshelf list`.
    item: String,
}

#[derive(Args, Debug)]
struct CloseArgs {
    /// Item directory name. Omit for an inbox retention preview.
    #[arg(required_unless_present = "keep_days", conflicts_with = "keep_days")]
    item: Option<String>,

    /// Preview verified inbox items strictly older than N rolling 24h days.
    /// Apply only with --plan, --outcome deleted and --approved together.
    #[arg(long, value_parser=clap::value_parser!(u32).range(1..=36500))]
    keep_days: Option<u32>,

    /// Repeat to protect additional exact item names in both invocations.
    #[arg(long, requires = "keep_days")]
    exclude: Vec<String>,

    /// Digest of the reviewed retention preview. Recheck before deletion.
    #[arg(long, requires = "keep_days")]
    plan: Option<String>,

    /// `deleted` to destroy the payload. Omit to close an item whose payload
    /// has already been restored.
    #[arg(long)]
    outcome: Option<String>,

    /// Michel's approval, recorded verbatim in the manifest. Required by
    /// --outcome deleted, and it must name him.
    ///
    /// This is friction plus an audit record — NOT authentication. Any caller
    /// can supply a string containing "Michel"; what the gate buys is that the
    /// words are preserved for him to read afterwards, and that destroying
    /// something takes a deliberate sentence rather than a flag.
    #[arg(long)]
    approved: Option<String>,
}

fn main() -> ExitCode {
    // `--no-color` is our flag, but clap renders `--help` and its own errors
    // during parsing — before any flag of ours has been read. Passing the
    // choice into the builder is what makes `qshelf --no-color --help` actually
    // plain; without this the flag would silently mean "plain, except for the
    // one screen most likely to be piped into a file".
    //
    // Done through the builder rather than by setting NO_COLOR in the
    // environment: `std::env::set_var` is unsafe in edition 2024 for good
    // reason, and a CLI should not mutate its own process environment to talk
    // to a library.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let no_color = argv.iter().any(|a| a == "--no-color");

    // The pre-clap pages are intercepted before clap, the way troll and
    // genie do it: they must print before any vault exists, never error
    // on a missing verb, and work in a bare invocation. Only the exact
    // forms (optionally beside `--no-color`) are intercepted; anything
    // else falls through to clap and errors as an unknown argument
    // there. The forms are:
    //
    // - `--llm-guide` (and its `--json` wrap): the agent guide;
    // - `--help` as the first token, and bare `help`: the long curated
    //   page (`help::long_help`). clap ignores tokens after `--help`
    //   today, so taking the first token changes nothing there;
    // - `-h` as the first token: the short front door, so `-h` stays a
    //   summary of the same map the way clap's own short help is.
    //
    // Everything else — `qshelf help <verb>`, `qshelf <verb> --help`,
    // errors — is clap's, wrapped to the terminal by `wrap_help`.
    let rest: Vec<&str> = argv[1..]
        .iter()
        .filter(|a| a.to_str() != Some("--no-color"))
        .filter_map(|a| a.to_str())
        .collect();
    {
        let guide = format!(
            "qshelf {} — LLM guide\n\n{}",
            env!("CARGO_PKG_VERSION"),
            qshelf::llm_guide::GUIDE
        );
        if rest == ["--llm-guide"] {
            print!("{guide}");
            if !guide.ends_with('\n') {
                println!();
            }
            return ExitCode::SUCCESS;
        }
        if rest == ["--llm-guide", "--json"] || rest == ["--json", "--llm-guide"] {
            println!(
                "{{\"version\":{},\"guide\":{}}}",
                qshelf::cmd::json_string(env!("CARGO_PKG_VERSION")),
                qshelf::cmd::json_string(&guide)
            );
            return ExitCode::SUCCESS;
        }
    }
    let help_style = Style::detect(no_color);
    if rest.first() == Some(&"--help") || rest == ["help"] {
        print!(
            "{}",
            help::long_help(&help_style, help::unicode_art(), &vault_label())
        );
        return ExitCode::SUCCESS;
    }
    if rest.first() == Some(&"-h") {
        print!(
            "{}",
            help::front_door(&help_style, help::unicode_art(), &vault_label())
        );
        return ExitCode::SUCCESS;
    }
    let color = if no_color {
        clap::ColorChoice::Never
    } else {
        clap::ColorChoice::Auto
    };

    let matches = <Cli as clap::CommandFactory>::command()
        .color(color)
        .get_matches_from(argv);
    let cli = match <Cli as clap::FromArgMatches>::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    let style = Style::detect(cli.no_color);

    match run(cli, style) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Refusals are not crashes: they are the tool working. They still
            // exit nonzero so a script cannot mistake one for success.
            let prefix = match &e {
                Error::Refused { .. } => style.yellow(""),
                _ => style.red(""),
            };
            eprintln!("{prefix}{e}");
            ExitCode::from(e.exit_code() as u8)
        }
    }
}

/// The vault root as a display string for the curated pages. Resolved,
/// never opened: the pages must render on a machine where the vault
/// cannot be created, and an unresolvable root is reported in place
/// rather than raised.
fn vault_label() -> String {
    Vault::resolve_root()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|e| format!("unresolved — {e}"))
}

fn run(cli: Cli, style: Style) -> Result<(), Error> {
    // Bare `qshelf`: the front door. Like `laws` it must render on a machine
    // where the vault cannot be created — a first run that fails to even
    // *describe* the tool because `$HOME` is odd would be a poor introduction —
    // so the root is resolved, never opened, and an unresolvable one is
    // reported in place rather than raised.
    let Some(command) = cli.command else {
        print!(
            "{}",
            help::front_door(&style, help::unicode_art(), &vault_label())
        );
        return Ok(());
    };

    // `Laws` needs no vault: it must work on a machine where the vault cannot
    // be created, because it is the verb that explains why.
    if let Command::Laws = command {
        print_laws(&style);
        return Ok(());
    }

    // `Completions` needs no vault either: it is generated from the CLI
    // definition alone, and a user installing completions on a fresh
    // machine has no vault yet by definition.
    if let Command::Doctor(args) = &command {
        return cmd::doctor::run(&style, args.json);
    }

    if let Command::Completions(args) = &command {
        use clap::CommandFactory;
        let mut cmd = Cli::command();
        clap_complete::generate(args.shell, &mut cmd, "qshelf", &mut std::io::stdout());
        return Ok(());
    }

    // `Man` needs no vault either, for the completions reason: pages are
    // generated from the CLI definition alone, typically at install time
    // on a machine that has no vault yet.
    if let Command::Man(args) = &command {
        return write_man_pages(&args.dir, args.force);
    }

    // `Skill` needs no vault either: adapters are generated from the
    // embedded body, typically at install time on a fresh machine.
    if let Command::Skill(args) = &command {
        return qshelf::skill::write_skills(&args.dir, args.force);
    }

    let by = match &command {
        Command::Put(args) => args.by.clone(),
        _ => None,
    };

    let vault = Vault::open()?;
    // A configuration file whose only job is choosing where warning lines go
    // must NEVER stop someone quarantining or recovering a file. A parse error
    // degrades to defaults (stderr-only) and is reported loudly; it does not
    // abort the command. See ADR 0006.
    let config = Config::load_or_degrade(vault.root());
    let ctx = Ctx {
        warner: Warner::from_config(&config.warn),
        vault,
        style,
        identity: Ctx::identity(by),
        config,
    };
    ctx.report_vault_warnings();

    match command {
        Command::Put(args) => cmd::put::run(
            &ctx,
            cmd::put::Args {
                path: args.path,
                reason: args.reason,
                task: args.task,
                system: args.system,
                allow_dir: args.dir,
            },
        ),
        Command::List(args) => {
            let state = if args.held {
                State::Held
            } else if args.closed {
                State::Closed
            } else if args.db {
                State::Db
            } else {
                State::Inbox
            };
            cmd::list::run(&ctx, state, args.json)
        }
        Command::Restore(args) => cmd::restore::run(
            &ctx,
            cmd::restore::Args {
                item: args.item,
                to: args.to,
                dry_run: args.dry_run,
            },
        ),
        Command::Hold(args) => cmd::close::hold(&ctx, &args.item),
        Command::Close(args) => match args.keep_days {
            Some(days) => cmd::retention::run(
                &ctx,
                days,
                args.exclude,
                args.plan,
                args.outcome,
                args.approved,
            ),
            None => cmd::close::close(
                &ctx,
                cmd::close::CloseArgs {
                    item: args.item.expect("clap requires item without --keep-days"),
                    outcome: args.outcome,
                    approved: args.approved,
                },
            ),
        },
        Command::Status(args) => cmd::status::run(&ctx, args.json, args.disk),
        Command::Review(args) => {
            let state = match args.state.as_deref() {
                Some("held") => qshelf::vault::State::Held,
                _ => qshelf::vault::State::Inbox,
            };
            cmd::review::run(&ctx, state)
        }
        Command::Query(args) => cmd::query::run(
            &ctx,
            cmd::query::Args {
                system: args.system,
                task: args.task,
                state: args.state,
                outcome: args.outcome,
                since: args.since,
                until: args.until,
                json: args.json,
            },
        ),
        Command::Report(args) => cmd::report::run(
            &ctx,
            cmd::report::Args {
                since: args.since,
                until: args.until,
                json: args.json,
            },
        ),
        Command::Db(args) => cmd::db::run(
            &ctx,
            cmd::db::Args {
                source: args.source,
                pg: args.pg,
                host: args.host,
                port: args.port,
                user: args.user,
                reason: args.reason,
            },
        ),
        Command::Reindex(args) => cmd::reindex::run(&ctx, args.drop),
        Command::Laws
        | Command::Completions(_)
        | Command::Man(_)
        | Command::Skill(_)
        | Command::Doctor(_) => {
            unreachable!("handled before the vault is opened")
        }
    }
}

/// Write `qshelf.1` plus one page per verb into `dir`, generated from the
/// clap tree the parser uses — the pages cannot drift from the CLI.
///
/// All-or-nothing (M10): every page is rendered in memory, then written
/// into a private staging directory beside the destination, and only then
/// renamed into place. Without `--force` an existing page anywhere in the
/// set refuses the whole run before a byte is written — the old behaviour
/// wrote pages until it met one and left a partial set. With `--force`
/// each page replaces its predecessor by `rename`, which swaps the entry
/// itself: a symlink planted at a page name is replaced, never followed.
fn write_man_pages(dir: &std::path::Path, force: bool) -> Result<(), Error> {
    use clap::CommandFactory;
    use qshelf::error::IoContext as _;

    std::fs::create_dir_all(dir).ctx(format!("creating man page directory {}", dir.display()))?;

    // Build the root first, then clone its BUILT subcommands: clones of an
    // unbuilt tree lose inherited globals (per-verb pages would omit
    // `--no-color`), and stamping a version onto each clone would
    // advertise a per-verb `--version` the parser does not provide. The
    // manual's version metadata is set on the Man instead.
    let mut cmd = Cli::command().bin_name("qshelf");
    cmd.build();
    let version = env!("CARGO_PKG_VERSION");
    let mut pages: Vec<(String, clap::Command, bool)> =
        vec![("qshelf.1".to_string(), cmd.clone(), false)];
    for sub in cmd.get_subcommands() {
        if sub.get_name() == "help" {
            continue;
        }
        let page = sub
            .clone()
            .bin_name(format!("qshelf {}", sub.get_name()))
            .display_name(format!("qshelf-{}", sub.get_name()));
        pages.push((format!("qshelf-{}.1", sub.get_name()), page, true));
    }

    // Phase 1: render everything; nothing on disk changes if this fails.
    let mut rendered: Vec<(String, Vec<u8>)> = Vec::with_capacity(pages.len());
    for (file, page_cmd, is_sub) in &pages {
        let mut man = clap_mangen::Man::new(page_cmd.clone());
        if *is_sub {
            man = man.source(format!("qshelf {version}"));
        }
        let mut buf: Vec<u8> = Vec::new();
        man.render(&mut buf)
            .ctx(format!("rendering man page {file}"))?;
        rendered.push((file.clone(), buf));
    }

    // Phase 2: decide, read-only, whether the destination may be written.
    let mut occupied: Vec<String> = Vec::new();
    for (file, _) in &rendered {
        match std::fs::symlink_metadata(dir.join(file)) {
            Ok(meta) if meta.is_dir() => {
                return Err(Error::env(format!(
                    "{} is a directory — refusing to replace it with a man page",
                    dir.join(file).display()
                )));
            }
            Ok(_) => occupied.push(file.clone()),
            Err(_) => {}
        }
    }
    if !force && !occupied.is_empty() {
        return Err(Error::env(format!(
            "{} man page(s) already exist in {} ({}) — refusing to overwrite; nothing was written. `qshelf man --force {}` regenerates the whole set",
            occupied.len(),
            dir.display(),
            occupied.join(", "),
            dir.display()
        )));
    }

    // Phase 3: stage the whole set in a directory we provably created.
    let staging = create_man_staging(dir)?;
    let staged = stage_pages(&staging, &rendered);
    if let Err(e) = staged {
        discard_man_staging(&staging, &rendered);
        return Err(e);
    }

    // Phase 4: publish page by page.
    let mut published: Vec<std::path::PathBuf> = Vec::new();
    for (file, _) in &rendered {
        let from = staging.join(file);
        let to = dir.join(file);
        let outcome = if force {
            std::fs::rename(&from, &to)
                .map(|()| true)
                .ctx(format!("replacing {}", to.display()))
        } else {
            match qshelf::fsident::rename_noreplace(&from, &to) {
                Ok((qshelf::fsident::RenameOutcome::Renamed, _)) => Ok(true),
                Ok((qshelf::fsident::RenameOutcome::Occupied, _)) => Ok(false),
                Ok((qshelf::fsident::RenameOutcome::CrossDevice, _)) => Err(Error::env(format!(
                    "{} and {} are on different filesystems",
                    staging.display(),
                    dir.display()
                ))),
                Err(e) => Err(Error::io(format!("writing {}", to.display()), e)),
            }
        };
        match outcome {
            Ok(true) => published.push(to),
            failed => {
                // Without --force, nothing that existed was replaced, so
                // removing the pages published by THIS run restores the
                // directory as it was. With --force, the pages already
                // swapped are complete new pages, and the rest are the old
                // ones — still a full set; they are reported, not undone.
                if !force {
                    for page in &published {
                        let _ = std::fs::remove_file(page);
                    }
                }
                discard_man_staging(&staging, &rendered);
                return match failed {
                    Ok(_) => Err(Error::env(format!(
                        "{} appeared while the pages were being written — refusing to overwrite; nothing was left behind",
                        to.display()
                    ))),
                    Err(e) => Err(e),
                };
            }
        }
    }
    discard_man_staging(&staging, &rendered);
    for page in &published {
        println!("wrote {}", page.display());
    }
    println!(
        "{} man page(s) in {}{}",
        published.len(),
        dir.display(),
        if force && !occupied.is_empty() {
            format!(" ({} replaced)", occupied.len())
        } else {
            String::new()
        }
    );
    Ok(())
}

/// A fresh, owner-only staging directory inside `dir`: the name carries
/// pid, a nanosecond stamp and an attempt counter, and creation refuses
/// anything already there, so only a directory this run made is used.
fn create_man_staging(dir: &std::path::Path) -> Result<std::path::PathBuf, Error> {
    for attempt in 0..32u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let staging = dir.join(format!(
            ".qshelf-man.tmp-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        match qshelf::platform::create_dir_mode(&staging, 0o700, false) {
            Ok(()) => return Ok(staging),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(Error::io(
                    format!("creating a staging directory in {}", dir.display()),
                    e,
                ));
            }
        }
    }
    Err(Error::env(format!(
        "could not claim a staging directory in {}",
        dir.display()
    )))
}

fn stage_pages(staging: &std::path::Path, rendered: &[(String, Vec<u8>)]) -> Result<(), Error> {
    use qshelf::error::IoContext as _;
    use std::io::Write as _;
    for (file, buf) in rendered {
        let path = staging.join(file);
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .ctx(format!("staging {}", path.display()))?;
        out.write_all(buf)
            .ctx(format!("staging {}", path.display()))?;
    }
    Ok(())
}

/// Remove the staged pages this run wrote (whichever remain), then the
/// staging directory. Never recursive: anything else in it is not ours.
fn discard_man_staging(staging: &std::path::Path, rendered: &[(String, Vec<u8>)]) {
    for (file, _) in rendered {
        let _ = std::fs::remove_file(staging.join(file));
    }
    if let Err(e) = std::fs::remove_dir(staging) {
        eprintln!(
            "warning: the staging directory {} could not be removed: {e}",
            staging.display()
        );
    }
}

fn print_laws(style: &Style) {
    println!(
        "{}",
        style.bold("the laws qshelf enforces — every refusal cites one")
    );
    for law in qshelf::laws::ALL {
        println!("\n{}", style.cyan(law.id));
        println!("  {}", law.statement);
        println!("  {} {}", style.dim("source:"), law.source);
    }
}
