//! `qshelf db` — consistent database copies into `db/`. The copy is the
//! safety operation: source untouched (opened read-only, copied via the
//! SQLite Online Backup API), verified in staging, published by rename,
//! recorded in INDEX.md. PostgreSQL drives the real `pg_dump` argument
//! shape against a stub binary, so no server is needed to prove the flow.

mod common;

use common::TestVault;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn make_sqlite(path: &std::path::Path, rows: i64) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);")
        .unwrap();
    for i in 0..rows {
        conn.execute(
            "INSERT INTO notes (body) VALUES (?1)",
            rusqlite::params![format!("row {i}")],
        )
        .unwrap();
    }
}

fn db_dir_files(vault: &TestVault, ext: &str) -> Vec<String> {
    let dir = vault.root.join("db");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(ext))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn sqlite_copy_publishes_a_verified_copy_and_leaves_the_source_alone() {
    let vault = TestVault::new("db-sqlite");
    let source = vault.work.join("app.db");
    make_sqlite(&source, 3);
    let before = std::fs::read(&source).unwrap();

    let out = vault.run(["db", "app.db", "--reason", "before the migration"]);
    out.assert_ok();
    assert!(out.stdout.contains("copied to"), "{}", out.stdout);
    assert!(out.stdout.contains("integrity ok"), "{}", out.stdout);

    let copies = db_dir_files(&vault, ".db");
    assert_eq!(copies.len(), 1, "exactly one copy published");
    let dest = vault.root.join("db").join(&copies[0]);
    let conn = rusqlite::Connection::open(&dest).unwrap();
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 3);
    assert_eq!(
        std::fs::read(&source).unwrap(),
        before,
        "the source must be byte-identical afterwards (read-only copy)"
    );
    let index = std::fs::read_to_string(vault.root.join("INDEX.md")).unwrap();
    assert!(
        index.contains("db copy · before the migration"),
        "the copy is recorded with its reason:\n{index}"
    );
}

#[test]
fn sqlite_copy_refuses_non_sqlite_missing_and_tmp_sources() {
    let vault = TestVault::new("db-refusals");
    vault.write("not-a-db.txt", "hello, definitely not sqlite");
    let out = vault.run(["db", "not-a-db.txt", "--reason", "x"]);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("not a SQLite"), "{}", out.stderr);

    let out = vault.run(["db", "missing.db", "--reason", "x"]);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);

    // A real SQLite file under /tmp is still refused: reboots eat it.
    let tmp_db = common::temp_root().join(format!("qshelf-db-test-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_db);
    make_sqlite(&tmp_db, 1);
    let out = vault.run(["db", &tmp_db.to_string_lossy(), "--reason", "x"]);
    out.assert_refused("not-in-tmp");
    let _ = std::fs::remove_file(&tmp_db);

    assert!(db_dir_files(&vault, ".db").is_empty(), "nothing published");
}

#[test]
fn sqlite_copy_refuses_a_symlinked_source() {
    let vault = TestVault::new("db-symlink");
    let source = vault.work.join("real.db");
    make_sqlite(&source, 1);
    common::make_symlink(&source, vault.work.join("link.db"));
    vault
        .run(["db", "link.db", "--reason", "x"])
        .assert_refused("no-symlinks");
}

/// Stub `pg_dump`/`pg_restore` that record their argv, one argument per
/// line, beside themselves — so a test can assert the exact shape qshelf
/// hands the real tools, and that no credential ever rides in it.
#[cfg(unix)]
fn stub_pg_tools_with(vault: &TestVault, dump_exit: i32, restore_exit: i32) -> std::path::PathBuf {
    let bin = vault.work.join("stubbin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = bin.join("pg_dump.argv");
    let dump = format!(
        "#!/bin/sh\n: > '{log}'\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{log}'; case \"$a\" in --file=*) printf 'PGDMP-stub-bytes' > \"${{a#--file=}}\";; esac; done\nprintf 'stub pg_dump\\n' >&2\nexit {dump_exit}\n",
        log = log.display()
    );
    let restore = format!("#!/bin/sh\necho '; archive contents'\nexit {restore_exit}\n");
    for (name, body) in [("pg_dump", dump), ("pg_restore", restore)] {
        let p = bin.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

#[cfg(unix)]
fn stub_pg_tools(vault: &TestVault, dump_exit: i32) -> std::path::PathBuf {
    stub_pg_tools_with(vault, dump_exit, 0)
}

#[cfg(unix)]
fn run_pg_with(
    vault: &TestVault,
    stubbin: &std::path::Path,
    extra: &[&str],
    env: &[(&str, &str)],
) -> common::Out {
    let path_var = format!(
        "{}:{}",
        stubbin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = vault.qshelf();
    cmd.args(["db", "--pg", "testdb", "--reason", "nightly safety"])
        .args(extra)
        .env("PATH", path_var)
        .env_remove("PGHOST")
        .env_remove("PGPORT");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let output = cmd.output().unwrap();
    common::Out {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[cfg(unix)]
fn run_pg(vault: &TestVault, stubbin: &std::path::Path) -> common::Out {
    run_pg_with(vault, stubbin, &[], &[])
}

#[cfg(unix)]
fn recorded_argv(stubbin: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(stubbin.join("pg_dump.argv"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
#[cfg(unix)]
fn pg_copy_publishes_the_dump_and_records_it() {
    let vault = TestVault::new("db-pg");
    let bin = stub_pg_tools(&vault, 0);
    let out = run_pg(&vault, &bin);
    out.assert_ok();
    assert!(
        out.stdout.contains("pg_restore --list ok"),
        "{}",
        out.stdout
    );

    let dumps = db_dir_files(&vault, ".dump");
    assert_eq!(dumps.len(), 1);
    let dest = vault.root.join("db").join(&dumps[0]);
    assert_eq!(std::fs::read(&dest).unwrap(), b"PGDMP-stub-bytes");
}

#[test]
#[cfg(unix)]
fn pg_dump_failure_publishes_nothing() {
    let vault = TestVault::new("db-pg-fail");
    let bin = stub_pg_tools(&vault, 3);
    let out = run_pg(&vault, &bin);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("pg_dump failed"), "{}", out.stderr);
    assert!(
        db_dir_files(&vault, ".dump").is_empty(),
        "a failed dump must not publish"
    );
}

#[test]
fn pg_database_names_that_look_like_options_are_refused() {
    let vault = TestVault::new("db-pg-name");
    let out = vault.run(["db", "--pg=--evil", "--reason", "x"]);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("invalid database"), "{}", out.stderr);
}

// ---- Review fixes: INDEX encoding, visibility, staging, live writer ------

#[test]
fn sqlite_copy_index_row_encodes_newlines_in_reason_and_file_name() {
    let vault = TestVault::new("db-index-encode");
    #[cfg(unix)]
    let file_name = "evil\nname.db";
    #[cfg(not(unix))]
    let file_name = "plain-name.db";
    make_sqlite(&vault.work.join(file_name), 2);

    let out = vault.run([
        "db",
        file_name,
        "--reason",
        "first line\n2099-01-01 · forged · /x · y · inbox",
    ]);
    out.assert_ok();

    let rows = vault.index_rows();
    assert_eq!(
        rows.len(),
        1,
        "one copy must write exactly one INDEX row, never a forged second:\n{}",
        vault.index()
    );
    assert!(
        rows[0].contains(r"first line\n2099-01-01"),
        "the reason's newline is encoded, not written raw:\n{}",
        rows[0]
    );
    #[cfg(unix)]
    assert!(
        rows[0].contains(r"evil\nname.db"),
        "the file name's newline is encoded, not written raw:\n{}",
        rows[0]
    );
}

#[test]
fn db_copies_are_visible_to_list_status_and_report() {
    let vault = TestVault::new("db-visible");
    make_sqlite(&vault.work.join("app.db"), 3);
    vault
        .run(["db", "app.db", "--reason", "before the migration"])
        .assert_ok();
    let copy = db_dir_files(&vault, ".db").remove(0);

    let out = vault.run(["list", "--db"]);
    out.assert_ok();
    assert!(
        out.stdout.contains(&copy),
        "list --db must show the copy {copy}:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("before the migration"),
        "list --db shows the copy's reason from its INDEX row:\n{}",
        out.stdout
    );
    assert!(!out.stdout.contains("db is empty"), "{}", out.stdout);

    let out = vault.run(["list", "--db", "--json"]);
    out.assert_ok();
    assert!(
        out.stdout.contains(&format!("\"item\":\"{copy}\"")),
        "{}",
        out.stdout
    );

    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        !out.stdout.contains("nothing is set aside"),
        "status must not say the vault is empty while a db copy exists:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("db         1 item"),
        "status counts the copy under db:\n{}",
        out.stdout
    );
    assert!(!out.stdout.contains("DRIFT"), "{}", out.stdout);

    let out = vault.run(["status", "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"db\":{\"items\":1"), "{}", out.stdout);

    let date = &copy[..10];
    let out = vault.run(["report", "--since", date]);
    out.assert_ok();
    assert!(
        out.stdout.contains(&copy),
        "report must list the copy taken in its window:\n{}",
        out.stdout
    );
    let out = vault.run(["report", "--since", date, "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"db\":1"), "{}", out.stdout);
}

#[test]
fn a_crashed_db_staging_file_is_not_a_permanent_drift_alarm() {
    let vault = TestVault::new("db-staging-leftover");
    make_sqlite(&vault.work.join("app.db"), 1);
    vault.run(["db", "app.db", "--reason", "x"]).assert_ok();
    // What a `qshelf db` killed mid-copy leaves behind: its unguessable
    // staging name, never a published one, and no INDEX row.
    std::fs::write(
        vault.root.join("db").join(".app.tmp-4242-deadbeef"),
        b"partial",
    )
    .unwrap();

    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        !out.stdout.contains("DRIFT"),
        "a staging leftover has no INDEX row by design — it is not drift:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("abandoned"),
        "the leftover is still named, not hidden:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("db         1 item"),
        "the leftover is not counted as a copy:\n{}",
        out.stdout
    );

    let out = vault.run(["doctor"]);
    assert!(
        out.stdout.contains("INDEX.md drift") && !out.stdout.contains("disagree"),
        "doctor must not report drift for a staging leftover:\n{}",
        out.stdout
    );
}

#[test]
fn sqlite_copy_verifies_against_a_live_writer() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let vault = TestVault::new("db-live-writer");
    let source = vault.work.join("live.db");
    {
        let conn = rusqlite::Connection::open(&source).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);",
        )
        .unwrap();
        // Enough pages that the backup takes many steps.
        let tx = conn.unchecked_transaction().unwrap();
        for i in 0..4000 {
            tx.execute(
                "INSERT INTO notes (body) VALUES (?1)",
                rusqlite::params![format!("{i:0>200}")],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }

    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = Arc::clone(&stop);
        let source = source.clone();
        std::thread::spawn(move || {
            let conn = rusqlite::Connection::open(&source).unwrap();
            conn.busy_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            let mut written = 0_u32;
            // Bounded, so a copy that cannot keep up still terminates;
            // long enough to overlap the copy's count and backup.
            while !stop.load(Ordering::Relaxed) && written < 400 {
                conn.execute(
                    "INSERT INTO notes (body) VALUES ('live')",
                    rusqlite::params![],
                )
                .unwrap();
                written += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        })
    };
    // Let the writer get going before the copy starts.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let out = vault.run(["db", "live.db", "--reason", "while the app runs"]);
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();

    out.assert_ok();
    assert!(out.stdout.contains("integrity ok"), "{}", out.stdout);
    let copies = db_dir_files(&vault, ".db");
    assert_eq!(copies.len(), 1, "exactly one copy published");
}

#[test]
fn sqlite_copy_skips_an_unknown_virtual_table_with_a_warning() {
    let vault = TestVault::new("db-vtab");
    let source = vault.work.join("vt.db");
    make_sqlite(&source, 2);
    {
        // A virtual table whose module this build does not have, the way
        // a database written by an app with an extension looks to us.
        let conn = rusqlite::Connection::open(&source).unwrap();
        conn.execute_batch(
            "PRAGMA writable_schema=ON;
             INSERT INTO sqlite_master (type, name, tbl_name, rootpage, sql)
             VALUES ('table', 'search', 'search', 0,
                     'CREATE VIRTUAL TABLE search USING qshelf_no_such_module(body)');
             PRAGMA writable_schema=OFF;",
        )
        .unwrap();
    }
    let out = vault.run(["db", "vt.db", "--reason", "extension db"]);
    out.assert_ok();
    assert!(
        out.stderr.contains("search") && out.stderr.contains("not counted"),
        "the skipped virtual table is named in a warning:\n{}",
        out.stderr
    );
    assert_eq!(db_dir_files(&vault, ".db").len(), 1);
}

#[test]
#[cfg(unix)]
fn pg_dump_argv_has_the_expected_shape_and_no_credential() {
    let vault = TestVault::new("db-pg-argv");
    let bin = stub_pg_tools(&vault, 0);
    let secret = "s3cret-pg-password-do-not-leak";
    let out = run_pg_with(
        &vault,
        &bin,
        &["--port", "5433", "--user", "backup_role"],
        &[("PGPASSWORD", secret)],
    );
    out.assert_ok();
    let argv = recorded_argv(&bin);
    assert_eq!(argv.len(), 6, "unexpected pg_dump argv: {argv:?}");
    assert_eq!(argv[0], "--format=custom");
    assert_eq!(
        argv[1], "--no-password",
        "never prompt: a lane has no terminal to answer on"
    );
    assert!(argv[2].starts_with("--file="), "{argv:?}");
    assert_eq!(argv[3], "--dbname=testdb");
    assert_eq!(argv[4..], ["--port=5433", "--username=backup_role"]);
    assert!(
        !argv
            .iter()
            .any(|a| a == "--no-privileges" || a == "--no-owner"),
        "the copy must keep GRANTs and ownership: {argv:?}"
    );
    assert!(
        !argv.iter().any(|a| a.contains(secret)),
        "no credential may appear in pg_dump's argv: {argv:?}"
    );
    out.assert_never_leaks(secret);
    assert!(!vault.index().contains(secret));
}

#[test]
#[cfg(unix)]
fn pg_restore_list_failure_publishes_nothing() {
    let vault = TestVault::new("db-pg-restore-fail");
    let bin = stub_pg_tools_with(&vault, 0, 1);
    let out = run_pg(&vault, &bin);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("pg_restore could not list"),
        "{}",
        out.stderr
    );
    let leftovers: Vec<_> = std::fs::read_dir(vault.root.join("db"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .collect();
    assert!(
        leftovers.is_empty(),
        "a dump that does not list must leave nothing in db/, staging included: {leftovers:?}"
    );
    assert!(
        vault.index_rows().is_empty(),
        "no INDEX row for a failed copy"
    );
}

#[test]
#[cfg(unix)]
fn pg_host_accepts_a_socket_directory_and_ipv6_and_is_recorded() {
    let vault = TestVault::new("db-pg-host");
    let bin = stub_pg_tools(&vault, 0);
    let socket_dir = vault.work.join("pg-socket");
    std::fs::create_dir_all(&socket_dir).unwrap();
    let socket = socket_dir.to_string_lossy().into_owned();

    let out = run_pg_with(&vault, &bin, &["--host", &socket], &[]);
    out.assert_ok();
    assert!(
        recorded_argv(&bin).contains(&format!("--host={socket}")),
        "{:?}",
        recorded_argv(&bin)
    );

    let out = run_pg_with(&vault, &bin, &["--host", "::1", "--port", "5432"], &[]);
    out.assert_ok();
    assert!(recorded_argv(&bin).contains(&"--host=::1".to_string()));

    let rows = vault.index_rows();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows[0].contains(&socket),
        "the INDEX row records which server was dumped: {}",
        rows[0]
    );
    assert!(rows[1].contains("::1"), "{}", rows[1]);

    // Still refused: something that reads as an option, and a relative
    // path that is neither a host name nor a socket directory.
    for bad in ["-oProxyCommand=x", "relative/dir", "host name"] {
        let flag = format!("--host={bad}");
        let out = run_pg_with(&vault, &bin, &[&flag], &[]);
        assert_eq!(out.code, 1, "{bad}: {}", out.stderr);
        assert!(out.stderr.contains("invalid host"), "{bad}: {}", out.stderr);
    }
}
