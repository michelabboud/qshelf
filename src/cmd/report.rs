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
    /// Checked contents of the payload, for an unreadable manifest (M9).
    payload_state: Option<crate::cmd::list::PayloadState>,
    /// A `qshelf db` copy (a file in db/), not a quarantine item (I1).
    db_copy: bool,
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
                        payload_state: None,
                        db_copy: false,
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
                        payload_state: Some(crate::cmd::list::PayloadState::of(&item)),
                        db_copy: false,
                    });
                }
            }
        }
    }
    // Database copies are files in db/ with their provenance in INDEX.md
    // (I1). Their date is the row's, falling back to the name's
    // `YYYY-MM-DD_` prefix for a copy whose row is missing.
    // INDEX.md is the secondary record: unreadable, it costs the copies
    // their provenance, not their visibility.
    let index_rows = crate::index::rows(&ctx.vault).unwrap_or_else(|e| {
        eprintln!("warning: {e} — db copies are shown without their source and reason");
        Vec::new()
    });
    for copy in crate::cmd::db::list_copies(&ctx.vault)?.copies {
        let provenance = crate::cmd::db::provenance_of(&index_rows, &copy.name);
        let when = provenance
            .as_ref()
            .map(|p| p.date.clone())
            .or_else(|| copy.name.get(..10).map(str::to_string));
        if !when.as_deref().is_some_and(&in_window) {
            continue;
        }
        items.push(ReportItem {
            name: copy.name,
            state: State::Db,
            when,
            from: provenance.as_ref().map(|p| p.source.clone()),
            reason: provenance.as_ref().map(|p| p.reason.clone()),
            outcome: None,
            manifest_error: None,
            payload_state: None,
            db_copy: true,
        });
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
    let retention = retention_buckets(items, today_days());
    if retention.total() > 0 {
        println!(
            "\nRetention (in this window) — still set aside: {} fresh (<7d) · {} aged (7-30d) · {} old (31-90d) · {} ancient (>90d)",
            retention.fresh, retention.aged_7_30, retention.old_31_90, retention.ancient_over_90
        );
    }
    println!();
    for item in items {
        match &item.manifest_error {
            Some(e) => {
                let payload = item
                    .payload_state
                    .as_ref()
                    .map(crate::cmd::list::PayloadState::describe)
                    .unwrap_or_default();
                println!(
                    "- `{}` — in {}, manifest unreadable ({e}); {payload}",
                    item.name,
                    item.state.dir_name()
                );
            }
            None if item.db_copy => {
                println!(
                    "- `{}` — database copy of {} — {} — in db/",
                    item.name,
                    item.from
                        .as_deref()
                        .unwrap_or("(no INDEX row: source unknown)"),
                    item.reason
                        .as_deref()
                        .unwrap_or("(no INDEX row: reason unknown)"),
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
    let retention = retention_buckets(items, today_days());
    let retention_json = format!(
        "\"retention\":{{\"fresh\":{},\"aged_7_30\":{},\"old_31_90\":{},\"ancient_over_90\":{}}}",
        retention.fresh, retention.aged_7_30, retention.old_31_90, retention.ancient_over_90
    );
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
            "{{\"item\":{},\"kind\":{},\"state\":{},\"when\":{},\"from\":{},\"reason\":{},\"outcome\":{},\"restore_command\":{},\"manifest\":{},\"error\":{}}}",
            json_string(&item.name),
            json_string(if item.db_copy { "db-copy" } else { "item" }),
            json_string(item.state.dir_name()),
            opt_str(&item.when),
            opt_str(&item.from),
            opt_str(&item.reason),
            opt_str(&item.outcome),
            opt_str(&item.restore_command()),
            json_string(match (item.db_copy, &item.manifest_error) {
                (true, _) => "none",
                (false, None) => "ok",
                (false, Some(_)) => "unreadable",
            }),
            opt_str(&item.manifest_error),
        ));
    }
    out.push_str(&format!("],{retention_json}}}"));
    println!("{out}");
    Ok(())
}

/// Age buckets for items still set aside (inbox/held) in the window:
/// fresh under a week, aged to a month, old to a quarter, ancient past
/// that. The close-out view of "what have we been carrying, and for how
/// long" — retention is a risk the same way size is.
#[derive(Debug, Default, PartialEq, Eq)]
struct Retention {
    fresh: usize,
    aged_7_30: usize,
    old_31_90: usize,
    ancient_over_90: usize,
}

impl Retention {
    fn total(&self) -> usize {
        self.fresh + self.aged_7_30 + self.old_31_90 + self.ancient_over_90
    }
}

fn retention_buckets(items: &[ReportItem], today_days: i64) -> Retention {
    let mut retention = Retention::default();
    for item in items {
        if !matches!(item.state, State::Inbox | State::Held) {
            continue;
        }
        let Some(days) = item.when.as_deref().and_then(parse_date_days) else {
            continue;
        };
        let age = today_days - days;
        if age < 0 {
            // Future-dated (clock skew or a hand-edited manifest): not
            // evidence of anything about retention — skip, do not call
            // it fresh.
            continue;
        }
        if age < 7 {
            retention.fresh += 1;
        } else if age <= 30 {
            retention.aged_7_30 += 1;
        } else if age <= 90 {
            retention.old_31_90 += 1;
        } else {
            retention.ancient_over_90 += 1;
        }
    }
    retention
}

/// Days since the Unix epoch for a `YYYY-MM-DD[THH:MM:SSZ]` date prefix.
/// Howard Hinnant's days-from-civil algorithm; no date dependency for one
/// subtraction.
pub(super) fn parse_date_days(text: &str) -> Option<i64> {
    let mut parts = text.splitn(3, '-');
    let year_text = parts.next()?;
    // The documented format is a four-digit year. Anything else is not
    // a date we bucket — and an unbounded year would overflow the
    // calendar arithmetic below (release overflow-checks would panic).
    if year_text.len() != 4 || !year_text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i64 = year_text.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day_text = parts.next()?.split('T').next()?;
    let day: i64 = day_text.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Reject impossible dates (Feb 30, Apr 31) instead of rolling them
    // into the next month: the algorithm below would silently map them
    // to Mar 2 / May 1 and bucket the item wrong.
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day > days_in_month {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn today_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(state: State, when: &str) -> ReportItem {
        ReportItem {
            name: "x".to_string(),
            state,
            manifest_error: None,
            from: None,
            reason: None,
            when: Some(when.to_string()),
            outcome: None,
            payload_state: None,
            db_copy: false,
        }
    }

    #[test]
    fn retention_buckets_by_age_and_state() {
        let today = parse_date_days("2026-12-09").unwrap();
        let items = vec![
            item(State::Inbox, "2026-12-09"),
            item(State::Held, "2026-11-20"),
            item(State::Inbox, "2026-09-30"),
            item(State::Held, "2026-08-01"),
            item(State::Closed, "2020-01-01"),
        ];
        let retention = retention_buckets(&items, today);
        assert_eq!(retention.fresh, 1);
        assert_eq!(retention.aged_7_30, 1);
        assert_eq!(retention.old_31_90, 1);
        assert_eq!(retention.ancient_over_90, 1);
        assert_eq!(retention.total(), 4, "closed items are not retention");
    }

    #[test]
    fn date_parser_known_days() {
        assert_eq!(parse_date_days("1970-01-01"), Some(0));
        assert_eq!(parse_date_days("1970-01-02T00:00:00Z"), Some(1));
        assert_eq!(parse_date_days("not-a-date"), None);
        assert_eq!(parse_date_days("2026-13-40"), None);
    }

    #[test]
    fn date_parser_handles_leap_years_and_eras() {
        // 2000 is a leap year (divisible by 400); 1900 is not (divisible
        // by 100 only). Feb 29 exists in one, not the other.
        assert!(parse_date_days("2000-02-29").is_some());
        assert!(parse_date_days("2024-02-29").is_some());
        assert_eq!(parse_date_days("1900-02-29"), None);
        assert_eq!(parse_date_days("2023-02-29"), None);
        // Impossible dates are rejected, not rolled into next month.
        assert_eq!(parse_date_days("2026-02-30"), None);
        assert_eq!(parse_date_days("2026-04-31"), None);
        // Jan/Feb exercise the month<=2 year decrement (era math):
        // 2024-01-01 is exactly 31 days before 2024-02-01.
        let jan = parse_date_days("2024-01-01").unwrap();
        let feb = parse_date_days("2024-02-01").unwrap();
        assert_eq!(feb - jan, 31);
        let dec31 = parse_date_days("2023-12-31").unwrap();
        assert_eq!(jan - dec31, 1);
    }

    #[test]
    fn retention_bucket_boundaries_are_exact() {
        let today = parse_date_days("2026-12-09").unwrap();
        // Ages 6/7, 30/31, 90/91 sit on bucket edges; a future-dated item
        // is skipped, not counted fresh.
        let cases = [
            ("2026-12-03", "fresh"),     // age 6
            ("2026-12-02", "aged_7_30"), // age 7
            ("2026-11-09", "aged_7_30"), // age 30
            ("2026-11-08", "old_31_90"), // age 31
            ("2026-09-10", "old_31_90"), // age 90
            ("2026-09-09", "ancient"),   // age 91
            ("2026-12-10", "skip"),      // age -1 (future)
        ];
        for (when, bucket) in cases {
            let items = vec![item(State::Inbox, when)];
            let r = retention_buckets(&items, today);
            let got = match (r.fresh, r.aged_7_30, r.old_31_90, r.ancient_over_90) {
                (1, 0, 0, 0) => "fresh",
                (0, 1, 0, 0) => "aged_7_30",
                (0, 0, 1, 0) => "old_31_90",
                (0, 0, 0, 1) => "ancient",
                (0, 0, 0, 0) => "skip",
                other => panic!("{when}: impossible bucket spread {other:?}"),
            };
            assert_eq!(got, bucket, "{when}");
        }
    }
}
