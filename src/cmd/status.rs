//! `qshelf status` — the whole vault on one screen.
//!
//! Read-only, always. This is the verb that gets run against the real vault to
//! check the tool is alive, so it must be incapable of changing anything beyond
//! the layout assertion every invocation performs.

use crate::cmd::{Ctx, json_string, size};
use crate::error::Result;
use crate::index;
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

/// The derived index, summarised for both renderers.
enum IndexState {
    InStep(i64),
    /// The ledger exists but could not be read for a reason outside the
    /// file (permission denied, an I/O error, a full disk). Never a reason
    /// to reindex: reindex refuses it too (F9). Name the cause instead.
    Inaccessible(String),
    /// Rows disagree with the disk. `unreadable` of the `missing` items
    /// could not be indexed at all (their manifests do not parse), which
    /// `reindex` cannot heal — saying only "run reindex" there sends the
    /// operator in circles (the live vault sat in exactly that state).
    Stale {
        rows: i64,
        missing: usize,
        unreadable: usize,
    },
    Unreadable(String),
    /// Another process holds the ledger right now. Transient: the advice
    /// is "retry", never `reindex --drop`, which would unlink a live
    /// database under its writer (I3).
    Busy(String),
    Absent,
}

impl IndexState {
    fn as_str(&self) -> &'static str {
        match self {
            IndexState::InStep(_) => "in-step",
            IndexState::Stale { .. } => "stale",
            IndexState::Unreadable(_) => "unreadable",
            IndexState::Inaccessible(_) => "inaccessible",
            IndexState::Busy(_) => "busy",
            IndexState::Absent => "absent",
        }
    }
    fn rows(&self) -> Option<i64> {
        match self {
            IndexState::InStep(n) => Some(*n),
            IndexState::Stale { rows, .. } => Some(*rows),
            IndexState::Unreadable(_)
            | IndexState::Inaccessible(_)
            | IndexState::Busy(_)
            | IndexState::Absent => None,
        }
    }
}

pub fn run(ctx: &Ctx, json: bool, disk: bool) -> Result<()> {
    let style = &ctx.style;
    let now = timefmt::now_unix();

    // ---- Collect once, render either way ----------------------------------
    let mut per_state: Vec<(State, usize, u64)> = Vec::new();
    let mut on_disk: Vec<(String, std::path::PathBuf)> = Vec::new();
    // Per-item sizes for `--disk`: collected in the same walk the totals
    // already pay for, so the breakdown costs no extra traversal.
    let mut sized: Vec<(State, String, u64)> = Vec::new();
    let mut total_items = 0_usize;
    let mut total_bytes = 0_u64;
    let mut oldest: Option<(String, i64)> = None;
    // One walker for the whole page: a file hard-linked into two items is
    // counted once in the totals, as `du` would count it (M13).
    let mut walker = size::Walker::new();
    let mut unreadable_entries: u64 = 0;
    // `qshelf db` copies are plain files in db/, which `items_in` (item
    // directories only) never sees — without this the page said "nothing
    // is set aside" over a db/ full of copies (I1).
    let db_listing = crate::cmd::db::list_copies(&ctx.vault)?;

    for state in State::ALL {
        let items = ctx.vault.items_in(state)?;
        let mut bytes: u64 = 0;
        let mut count = items.len();
        for item in &items {
            let usage = walker.measure(&item.dir);
            bytes += usage.bytes;
            unreadable_entries += usage.unreadable;
            if disk {
                sized.push((state, item.name.clone(), usage.bytes));
            }
        }
        if state == State::Db {
            for copy in &db_listing.copies {
                let usage = walker.measure(&copy.path);
                bytes += usage.bytes;
                unreadable_entries += usage.unreadable;
                count += 1;
                if disk {
                    sized.push((state, copy.name.clone(), usage.bytes));
                }
            }
        }
        total_items += count;
        total_bytes += bytes;

        if state == State::Inbox {
            for item in &items {
                let age = std::fs::metadata(&item.dir)
                    .and_then(|m| m.modified())
                    .map(|t| now - timefmt::to_unix(t))
                    .unwrap_or(0);
                if oldest.as_ref().is_none_or(|(_, best)| age > *best) {
                    oldest = Some((item.name.clone(), age));
                }
            }
        }
        on_disk.extend(items.iter().map(|i| (i.name.clone(), i.manifest_path())));
        per_state.push((state, count, bytes));
    }

    let oldest_reason = match &oldest {
        Some((name, _)) => ctx
            .vault
            .find_item(name)
            .ok()
            .and_then(|item| Manifest::load(&item.manifest_path()).ok())
            .map(|m| m.reason)
            .unwrap_or_default(),
        None => String::new(),
    };

    let index_rows = index::rows(&ctx.vault)?;
    let ledger_rows = index_rows.len();
    // INDEX.md drift by NAME, not just count: a missing row for A plus a
    // duplicate for B kept the counts equal while the records disagreed.
    // Only manifest-bearing dirs count as disk items here — a stray
    // directory without a manifest can never gain an INDEX row, so
    // counting it would raise a DRIFT alarm `reindex` cannot clear.
    let disk_manifest_names: std::collections::HashSet<String> = on_disk
        .iter()
        .filter(|(_, path)| path.exists())
        .map(|(name, _)| name.clone())
        .collect();
    // Expected INDEX rows: one per manifest-bearing item plus one per
    // published db copy. Staging leftovers of an interrupted `qshelf db`
    // never got a row and never will, so they are not drift (M5) — they
    // are named on their own line below instead.
    let mut expected_index_names = disk_manifest_names.clone();
    expected_index_names.extend(db_listing.copies.iter().map(|c| c.name.clone()));
    let index_md_drift = index::drifts(&index_rows, &expected_index_names);

    let db_path = ctx.vault.root().join(crate::ledger::FILE_NAME);
    let index_state = derived_index_state(ctx, &db_path, &on_disk);
    let ledger_items = on_disk.len();

    // Largest-first, name as tiebreak so equal sizes order stably.
    sized.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    let largest: Vec<&(State, String, u64)> = sized.iter().take(20).collect();

    if json {
        return print_json(
            ctx,
            &per_state,
            total_items,
            total_bytes,
            &oldest,
            &oldest_reason,
            ledger_rows,
            index_md_drift,
            &index_state,
            &largest,
            &db_listing.staging_leftovers,
            unreadable_entries,
        );
    }

    // ---- The human page -----------------------------------------------------
    println!(
        "{}",
        style.banner(
            &format!("qshelf {} — quarantine vault", env!("CARGO_PKG_VERSION")),
            &ctx.vault.root().display().to_string(),
        )
    );

    println!("  {}", style.dim("state     items        on disk"));

    for (state, count_items, bytes) in &per_state {
        let count = format!(
            "{:>3} item{}",
            count_items,
            if *count_items == 1 { " " } else { "s" }
        );
        let line = format!(
            "  {:<8} {count}   {:>10}",
            state.dir_name(),
            timefmt::fmt_size(*bytes)
        );
        // Colour carries emphasis, never information: an inbox with items is
        // the one state that wants attention at a glance.
        if *state == State::Inbox && *count_items > 0 {
            println!("{}", style.yellow(&line));
        } else {
            println!("{line}");
        }
    }

    // Padded before styling, so the column survives colour.
    println!(
        "{}",
        style.bold(&format!(
            "  {:<8} {:>3} item{}   {:>10}",
            "total",
            total_items,
            if total_items == 1 { " " } else { "s" },
            timefmt::fmt_size(total_bytes)
        ))
    );

    match &oldest {
        Some((name, age)) => {
            println!(
                "\n  {} {name} ({} old)",
                style.dim("oldest in inbox:"),
                timefmt::fmt_age(*age)
            );
            if !oldest_reason.is_empty() {
                println!("  {} {oldest_reason}", style.dim("                "));
            }
        }
        None => println!("\n  {}", style.dim("inbox is clear")),
    }

    println!(
        "  {} {ledger_rows} row{} · {}",
        style.dim("ledger:"),
        if ledger_rows == 1 { "" } else { "s" },
        ctx.vault.index_path().display()
    );
    if index_md_drift {
        println!(
            "  {} {}",
            style.dim("index.md:"),
            style.yellow(&format!(
                "{ledger_rows} rows for {} indexed things on disk (manifests + db backups) — DRIFT from the manifests (INDEX.md is a secondary record; the manifests are the truth)",
                expected_index_names.len()
            ))
        );
    }

    // The derived index: present or absent, and whether it agrees with the
    // filesystem. Disagreement is not an error — it is a `reindex` away — but
    // it must be visible rather than quietly wrong.
    match &index_state {
        IndexState::InStep(indexed) => println!(
            "  {} {indexed} row{} · in step with the manifests · {}",
            style.dim("index:"),
            if *indexed == 1 { "" } else { "s" },
            db_path.display()
        ),
        IndexState::Stale {
            rows: indexed,
            missing,
            unreadable,
        } => {
            let msg = if *unreadable == *missing && *missing > 0 {
                format!(
                    "{indexed} rows for {ledger_items} items on disk — {unreadable} unreadable manifest{} cannot be indexed; repair them, then `qshelf reindex`",
                    if *unreadable == 1 { "" } else { "s" }
                )
            } else {
                format!(
                    "{indexed} rows for {ledger_items} items on disk — STALE; run `qshelf reindex`"
                )
            };
            println!("  {} {}", style.dim("index:"), style.yellow(&msg));
        }
        // `reindex` (no --drop) already replaces a damaged or
        // wrong-schema ledger, and refuses a busy one; --drop is never
        // the advice from a read-only page.
        IndexState::Unreadable(e) => println!(
            "  {} {}",
            style.dim("index:"),
            style.yellow(&format!("unreadable ({e}) — run `qshelf reindex`"))
        ),
        IndexState::Inaccessible(e) => println!(
            "  {} {}",
            style.dim("index:"),
            style.yellow(&format!(
                "cannot be read ({e}) — check its permissions and the disk; this is not a reason to reindex"
            ))
        ),
        IndexState::Busy(e) => println!(
            "  {} {}",
            style.dim("index:"),
            style.yellow(&format!(
                "busy ({e}) — another qshelf process holds it; retry when it finishes"
            ))
        ),
        IndexState::Absent => println!(
            "  {} none yet · the manifests are the record; `qshelf reindex` builds one",
            style.dim("index:")
        ),
    }

    if !db_listing.staging_leftovers.is_empty() {
        println!(
            "  {} {}",
            style.dim("db/:"),
            style.yellow(&format!(
                "{} abandoned staging file{} from an interrupted `qshelf db` ({}) — never published, never verified, not a copy; check and remove by hand",
                db_listing.staging_leftovers.len(),
                if db_listing.staging_leftovers.len() == 1 { "" } else { "s" },
                db_listing.staging_leftovers.join(", ")
            ))
        );
    }
    if unreadable_entries > 0 {
        println!(
            "  {} {}",
            style.dim("sizes:"),
            style.yellow(&format!(
                "{unreadable_entries} unreadable entr{} not counted — the sizes above are a lower bound",
                if unreadable_entries == 1 { "y" } else { "ies" }
            ))
        );
    }

    // The warning channel names itself here, once — never per operation.
    println!("  {} {}", style.dim("warn:"), ctx.warner.describe());

    if disk && !largest.is_empty() {
        println!(
            "\n  {} (top {} of {})",
            style.dim("largest items:"),
            largest.len(),
            total_items
        );
        for (state, name, size) in &largest {
            println!(
                "  {:>10}  {}/{}",
                timefmt::fmt_size(*size),
                state.dir_name(),
                name
            );
        }
    }

    if total_items == 0 {
        println!("\n{}", style.green("nothing is set aside."));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn print_json(
    ctx: &Ctx,
    per_state: &[(State, usize, u64)],
    total_items: usize,
    total_bytes: u64,
    oldest: &Option<(String, i64)>,
    oldest_reason: &str,
    ledger_rows: usize,
    index_md_drift: bool,
    index_state: &IndexState,
    largest: &[&(State, String, u64)],
    staging_leftovers: &[String],
    unreadable_entries: u64,
) -> Result<()> {
    let mut states = String::new();
    for (i, (state, count, bytes)) in per_state.iter().enumerate() {
        if i > 0 {
            states.push(',');
        }
        states.push_str(&format!(
            "{}:{{\"items\":{count},\"bytes\":{bytes}}}",
            json_string(state.dir_name()),
            count = count,
            bytes = bytes,
        ));
    }
    let oldest_json = match oldest {
        Some((name, age)) => format!(
            "{{\"item\":{},\"age_seconds\":{age},\"reason\":{}}}",
            json_string(name),
            json_string(oldest_reason),
        ),
        None => "null".to_string(),
    };
    let index_error = match index_state {
        IndexState::Unreadable(e) | IndexState::Inaccessible(e) | IndexState::Busy(e) => {
            json_string(e)
        }
        _ => "null".to_string(),
    };
    let leftovers_json = staging_leftovers
        .iter()
        .map(|n| json_string(n))
        .collect::<Vec<_>>()
        .join(",");
    let index_rows = match index_state.rows() {
        Some(n) => n.to_string(),
        None => "null".to_string(),
    };
    let unreadable_manifests = match index_state {
        IndexState::Stale { unreadable, .. } => unreadable.to_string(),
        _ => "null".to_string(),
    };
    let largest_json = if largest.is_empty() {
        String::new()
    } else {
        let mut s = String::from(",\"largest\":[");
        for (i, (state, name, size)) in largest.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"item\":{},\"state\":{},\"bytes\":{size}}}",
                json_string(name),
                json_string(state.dir_name()),
            ));
        }
        s.push(']');
        s
    };
    println!(
        "{{\"version\":{},\"root\":{},\"states\":{{{states}}},\"total_items\":{total_items},\"total_bytes\":{total_bytes},\"oldest_inbox\":{oldest_json},\"ledger_rows\":{ledger_rows},\"index_md_drift\":{index_md_drift},\"index\":{{\"state\":{},\"rows\":{index_rows},\"unreadable_manifests\":{unreadable_manifests},\"error\":{index_error}}},\"db_staging_leftovers\":[{leftovers_json}],\"unreadable_entries\":{unreadable_entries},\"warn\":{}{largest_json}}}",
        json_string(env!("CARGO_PKG_VERSION")),
        json_string(&ctx.vault.root().display().to_string()),
        json_string(index_state.as_str()),
        json_string(&ctx.warner.describe()),
    );
    Ok(())
}

/// Classify the derived ledger without ever writing to it (M1): the
/// schema is probed read-only first, and only a current-schema ledger is
/// opened — read-only — to compare its rows with the manifests. `status`
/// used to open it writable, which could create the schema in, and
/// tighten the mode of, a file a read-only page has no business changing.
fn derived_index_state(
    ctx: &Ctx,
    db_path: &std::path::Path,
    on_disk: &[(String, std::path::PathBuf)],
) -> IndexState {
    use crate::ledger::{Ledger, SCHEMA_VERSION, SchemaState};
    match Ledger::schema_state(db_path) {
        SchemaState::Missing => return IndexState::Absent,
        SchemaState::Busy(e) => return IndexState::Busy(e),
        SchemaState::Damaged(e) => return IndexState::Unreadable(e),
        SchemaState::Unreadable(e) => return IndexState::Inaccessible(e),
        SchemaState::Version(v) if v != SCHEMA_VERSION => {
            return IndexState::Unreadable(format!(
                "schema version {v}, this qshelf speaks {SCHEMA_VERSION}"
            ));
        }
        SchemaState::Version(_) => {}
    }
    let compared = Ledger::open_readonly(ctx.vault.root()).and_then(|ledger| {
        // Names + states + fingerprints, not just the count: a crashed
        // lane can leave counts equal and rows stale.
        if ledger.matches_disk(&ctx.vault)? {
            return Ok(IndexState::InStep(ledger.count()?));
        }
        let indexed = ledger.count()?;
        // Which items are missing, and why: only manifests that fail to
        // parse explain a gap reindex cannot close.
        let indexed_names: std::collections::HashSet<String> =
            ledger.all()?.into_iter().map(|r| r.item).collect();
        let missing: Vec<&(String, std::path::PathBuf)> = on_disk
            .iter()
            .filter(|(name, _)| !indexed_names.contains(name))
            .collect();
        let unreadable = missing
            .iter()
            .filter(|(_, path)| Manifest::load(path).is_err())
            .count();
        Ok(IndexState::Stale {
            rows: indexed,
            missing: missing.len(),
            unreadable,
        })
    });
    match compared {
        Ok(state) => state,
        // A writer can take the ledger between the probe and the read;
        // re-probe so a busy ledger is never reported as a damaged one.
        Err(e) => match Ledger::schema_state(db_path) {
            SchemaState::Busy(busy) => IndexState::Busy(busy),
            _ => IndexState::Unreadable(e.to_string()),
        },
    }
}
