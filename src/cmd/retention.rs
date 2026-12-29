//! Read-only selection for close. No deletion primitive lives here.
use super::{Ctx, close, report};
use crate::{
    error::{Error, Result},
    hash, laws,
    manifest::Manifest,
    platform, timefmt,
    vault::{Item, State},
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn refuse(reason: &str) -> Error {
    Error::refused_str(laws::ITEM_STATE, "retention").with_detail(reason)
}

// Match only the UTC form emitted by put. Fixed-width canonical UTC strings sort chronologically.
fn old_timestamp(s: &str, cutoff: i64) -> bool {
    s.len() == 20
        && s.is_ascii()
        && report::parse_date_days(s).is_some()
        && s[11..13].parse::<u8>().is_ok_and(|h| h < 24)
        && s[14..16].parse::<u8>().is_ok_and(|m| m < 60)
        && s[17..19].parse::<u8>().is_ok_and(|n| n < 60)
        && s.as_bytes().iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            10 => *b == b'T',
            13 | 16 => *b == b':',
            19 => *b == b'Z',
            _ => b.is_ascii_digit(),
        })
        && s < timefmt::fmt_datetime_utc(cutoff).as_str()
}

fn protected(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "session",
        "transcript",
        "rollout-",
        "sqlite",
        ".db",
        ".sql",
        "pgdata",
        "recovery",
        "dump",
        "backup",
        ".env",
        "credential",
        "secret",
    ]
    .iter()
    .any(|p| name.contains(p))
}

type Selection<T> = std::result::Result<T, &'static str>;

fn inspect(path: &Path, cutoff: i64, dir: bool) -> Selection<()> {
    let meta = fs::symlink_metadata(path).map_err(|_| "missing or unreadable")?;
    if dir {
        if !meta.is_dir() {
            return Err("not a directory");
        }
        platform::open_dir_no_follow(path).map_err(|_| "unsafe directory")?;
    } else if !meta.is_file() || platform::link_count(path) != 1 {
        return Err("linked or special file");
    }
    if timefmt::to_unix(meta.modified().map_err(|_| "unknown age")?) >= cutoff {
        return Err("recent");
    }
    Ok(())
}

fn tree(path: &Path, cutoff: i64, depth: u32) -> Selection<()> {
    if depth > 128 {
        return Err("depth limit");
    }
    inspect(path, cutoff, true)?;
    for child in fs::read_dir(path).map_err(|_| "unreadable directory")? {
        let child = child.map_err(|_| "unreadable entry")?;
        if protected(child.file_name().to_str().ok_or("unknown name")?) {
            return Err("protected name");
        }
        if child.file_type().map_err(|_| "unknown type")?.is_dir() {
            tree(&child.path(), cutoff, depth + 1)?;
        } else {
            inspect(&child.path(), cutoff, false)?;
        }
    }
    Ok(())
}

#[derive(PartialEq)]
pub(super) struct Candidate {
    name: String,
    fingerprint: String,
    bytes: u64,
    pub(super) cutoff: i64,
}
impl Candidate {
    pub(super) fn check(&self, ctx: &Ctx, item: &Item) -> Result<()> {
        if select(ctx, item, self.cutoff).as_ref() != Ok(self) {
            return Err(refuse("item changed since preview, review again"));
        }
        Ok(())
    }
}

fn select(ctx: &Ctx, item: &Item, cutoff: i64) -> Selection<Candidate> {
    if item.state != State::Inbox
        || !item
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || protected(&item.name)
    {
        return Err("protected item");
    }
    for state in State::ALL {
        if state != State::Inbox
            && !matches!(fs::symlink_metadata(ctx.vault.state_dir(state).join(&item.name)),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err("ambiguous state");
        }
    }
    inspect(&item.dir, cutoff, true)?;
    let path = item.manifest_path();
    inspect(&path, cutoff, false)?;
    let fingerprint = hash::sha256_file(&path).map_err(|_| "unreadable manifest")?;
    let m = Manifest::load(&path).map_err(|_| "invalid manifest")?;
    if !old_timestamp(&m.when, cutoff) {
        return Err("recent or invalid time");
    }
    if m.item != item.name
        || !m.outcome.is_empty()
        || m.approved.is_some()
        || m.entries.is_empty()
        || m.original_path.is_empty()
    {
        return Err("incomplete or previously reviewed");
    }
    if protected(&m.original_path) || protected(&m.reason) {
        return Err("protected provenance");
    }
    let payload = item.payload_dir();
    tree(&payload, cutoff, 0)?;
    let actual = hash::describe_payload_dir(&payload).map_err(|_| "unreadable payload")?;
    crate::movefs::verify_retention_entries(&m.entries, &actual).map_err(|_| "integrity")?;
    if hash::sha256_file(&path).as_ref().ok() != Some(&fingerprint) {
        return Err("manifest changed");
    }
    Ok(Candidate {
        name: item.name.clone(),
        fingerprint,
        bytes: hash::total_size(&m.entries),
        cutoff,
    })
}

pub fn run(
    ctx: &Ctx,
    days: u32,
    mut exclude: Vec<String>,
    plan: Option<String>,
    outcome: Option<String>,
    approved: Option<String>,
) -> Result<()> {
    if std::env::var_os("QSHELF_TEST_SWAP_BEFORE_DELETE").is_some() {
        return Err(refuse("test hook set"));
    }
    let preview = plan.is_none() && outcome.is_none() && approved.is_none();
    if !preview && (plan.is_none() || outcome.as_deref() != Some("deleted") || approved.is_none()) {
        return Err(refuse(
            "apply requires --plan, --outcome deleted and --approved together",
        ));
    }
    if !(1..=36500).contains(&days) {
        return Err(refuse("invalid retention window"));
    }
    let cutoff = timefmt::now_unix() - i64::from(days) * 86400;
    let root = ctx.vault.root();
    let mut digest = Sha256::new();
    digest.update(format!(
        "qshelf-retention-v1\0{days}\0{}\0",
        platform::identity_of_path(root).map_err(|_| refuse("unknown vault identity"))?
    ));
    digest.update(root.as_os_str().as_encoded_bytes());
    exclude.sort();
    exclude.dedup();
    let items = ctx.vault.items_in(State::Inbox)?;
    for name in &exclude {
        if !items.iter().any(|i| &i.name == name) {
            return Err(refuse("unknown exclusion, use the exact inbox name"));
        }
        digest.update(format!("\0exclude\0{name}"));
    }
    let mut batch = Vec::new();
    for item in items {
        let result = if exclude.contains(&item.name) {
            Err("excluded")
        } else {
            select(ctx, &item, cutoff)
        };
        match result {
            Ok(c) => {
                digest.update(format!("\0item\0{}\0{}", c.name, c.fingerprint));
                if preview {
                    println!("eligible {} {}", c.name, c.bytes);
                }
                batch.push(c);
            }
            Err(why) if preview => println!("keep {} {why}", item.name.escape_default()),
            Err(_) => {}
        }
    }
    let key = hash::hex(&digest.finalize());
    if preview {
        println!(
            "items {} bytes {} before {}",
            batch.len(),
            batch.iter().map(|c| u128::from(c.bytes)).sum::<u128>(),
            timefmt::fmt_datetime_utc(cutoff)
        );
        println!("plan {key}");
        return Ok(());
    }
    if plan.as_ref() != Some(&key) {
        return Err(refuse("plan mismatch, review a fresh preview"));
    }
    for candidate in batch {
        close::close_checked(
            ctx,
            close::CloseArgs {
                item: candidate.name.clone(),
                outcome: outcome.clone(),
                approved: approved.clone(),
            },
            Some(&candidate),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cutoff_is_strict_and_utc_is_canonical() {
        let limit = 1_700_000_000;
        assert!(old_timestamp(&timefmt::fmt_datetime_utc(limit - 1), limit));
        assert!(!old_timestamp(&timefmt::fmt_datetime_utc(limit), limit));
        for bad in [
            "2020-02-30T00:00:00Z",
            "2020-02-28T24:00:00Z",
            "2020-02-28T00:00:00+00:00",
            "2020-02-28T00:00:60Z",
        ] {
            assert!(!old_timestamp(bad, limit));
        }
    }
}
