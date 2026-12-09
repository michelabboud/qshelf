//! `qshelf report` — the close-out section, taken from the vault.
//!
//! `QUARANTINE.md` §4 requires every lane's final message to carry a
//! "Quarantined" section: item, original path, reason, restore command.
//! Hand-written, it drifts from what actually happened — an item restored
//! mid-task gets forgotten, a held one gets described as still in the
//! inbox. This verb reads the manifests (the truth, ADR 0004) and emits
//! the section, so the report cannot drift from the vault it describes.
//!
//! Items whose manifests cannot be read are listed with the error rather
//! than skipped: the window cannot be proven for them, and a report that
//! silently omits the unexplained item is the failure this verb exists to
//! prevent (the same rule `list` follows).

use crate::cmd::{Ctx, check_date, json_string};
use crate::error::{Error, Result};
use crate::manifest::Manifest;
use crate::vault::State;

pub struct Args {
    pub since: String,
    pub until: Option<String>,
    pub json: bool,
}

struct ReportItem {
    name: String,
    state: State,
    when: Option<String>,
    from: Option<String>,
    reason: Option<String>,
    outcome: Option<String>,
    manifest_error: Option<String>,
}

impl ReportItem {
    fn restore_command(&self) -> Option<String> {
        match (&self.manifest_error, self.state) {
            (None, State::Inbox | State::Held) => Some(format!("qshelf restore {}", self.name)),
            _ => None,
        }
    }
}

pub fn run(ctx: &Ctx, args: Args) -> Result<()> {
    check_date(&args.since, "--since")?;
    if let Some(until) = &args.until {
        check_date(until, "--until")?;
        if until.as_str() < args.since.as_str() {
            return Err(Error::env("--until is before --since"));
        }
    }

    let in_window = |when: &str| {
        let day = when.get(..10).unwrap_or(when);
        day >= args.since.as_str()
            && args
                .until
                .as_ref()
                .is_none_or(|until| day <= until.as_str())
    };

    let mut items: Vec<ReportItem> = Vec::new();
    for state in State::ALL {
        for item in ctx.vault.items_in(state)? {
            match Manifest::load(&item.manifest_path()) {
                Ok(manifest) => {
                    if !in_window(&manifest.when) {
                        continue;
                    }
                    items.push(ReportItem {
                        name: item.name.clone(),
                        state,
                        when: Some(manifest.when.clone()),
                        from: Some(manifest.original_path.clone()),
                        reason: Some(
                            manifest
                                .reason
                                .lines()
                                .next()
                                .unwrap_or("")
                                .trim()
                                .to_string(),
                        ),
                        outcome: (!manifest.outcome.trim().is_empty())
                            .then(|| manifest.outcome.clone()),
                        manifest_error: None,
                    });
                }
                Err(e) => {
                    // No readable date, so no window judgement is possible.
                    // Listed, named, and marked — never silently dropped.
                    items.push(ReportItem {
                        name: item.name.clone(),
                        state,
                        when: None,
                        from: None,
                        reason: None,
                        outcome: None,
                        manifest_error: Some(e.to_string()),
                    });
                }
            }
        }
    }
    items.sort_by(|a, b| {
        (a.when.is_none(), a.when.as_deref(), a.name.as_str()).cmp(&(
            b.when.is_none(),
            b.when.as_deref(),
            b.name.as_str(),
        ))
    });

    if args.json {
        return print_json(&args, &items);
    }
    print_human(&args, &items);
    Ok(())
}

fn counts(items: &[ReportItem]) -> (usize, usize, usize, usize) {
    let mut c = (0usize, 0usize, 0usize, 0usize);
    for item in items {
        match item.state {
            State::Inbox => c.0 += 1,
            State::Held => c.1 += 1,
            State::Closed => c.2 += 1,
            State::Db => c.3 += 1,
        }
    }
    c
}

fn print_human(args: &Args, items: &[ReportItem]) {
    match &args.until {
        Some(until) => println!("## Quarantined since {} until {until}", args.since),
        None => println!("## Quarantined since {}", args.since),
    }
    println!();
    if items.is_empty() {
        println!("Nothing was quarantined in that window.");
        return;
    }
    let (inbox, held, closed, db) = counts(items);
    let set_aside = inbox + held;
    println!(
        "{} item{} quarantined ({} still set aside, {} closed{})",
        items.len(),
        if items.len() == 1 { "" } else { "s" },
        set_aside,
        closed,
        if db > 0 {
            format!(", {db} in db/")
        } else {
            String::new()
        },
    );
    println!();
    for item in items {
        match &item.manifest_error {
            Some(e) => {
                println!(
                    "- `{}` — manifest unreadable ({e}); the payload is still in {}",
                    item.name,
                    item.state.dir_name()
                );
            }
            None => {
                let mut line = format!(
                    "- `{}` — {} — {}",
                    item.name,
                    item.from.as_deref().unwrap_or_default(),
                    item.reason.as_deref().unwrap_or_default(),
                );
                match &item.outcome {
                    Some(outcome) => line.push_str(&format!(" — {outcome}")),
                    None => line.push_str(&format!(" — still in {}", item.state.dir_name())),
                }
                if let Some(restore) = item.restore_command() {
                    line.push_str(&format!(" — restore: `{restore}`"));
                }
                println!("{line}");
            }
        }
    }
}

fn print_json(args: &Args, items: &[ReportItem]) -> Result<()> {
    let (inbox, held, closed, db) = counts(items);
    let opt_str = |v: &Option<String>| match v {
        Some(s) => json_string(s),
        None => "null".to_string(),
    };
    let mut out = format!(
        "{{\"since\":{},\"until\":{},\"total\":{},\"counts\":{{\"inbox\":{inbox},\"held\":{held},\"closed\":{closed},\"db\":{db}}},\"items\":[",
        json_string(&args.since),
        opt_str(&args.until),
        items.len(),
    );
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"item\":{},\"state\":{},\"when\":{},\"from\":{},\"reason\":{},\"outcome\":{},\"restore_command\":{},\"manifest\":{},\"error\":{}}}",
            json_string(&item.name),
            json_string(item.state.dir_name()),
            opt_str(&item.when),
            opt_str(&item.from),
            opt_str(&item.reason),
            opt_str(&item.outcome),
            opt_str(&item.restore_command()),
            json_string(if item.manifest_error.is_none() {
                "ok"
            } else {
                "unreadable"
            }),
            opt_str(&item.manifest_error),
        ));
    }
    out.push_str("]}");
    println!("{out}");
    Ok(())
}
