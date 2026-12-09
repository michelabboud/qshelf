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

#[cfg(unix)]
fn stub_pg_tools(vault: &TestVault, dump_exit: i32) -> std::path::PathBuf {
    let bin = vault.work.join("stubbin");
    std::fs::create_dir_all(&bin).unwrap();
    let dump = format!(
        "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in --file=*) printf 'PGDMP-stub-bytes' > \"${{a#--file=}}\";; esac; done\nprintf 'stub pg_dump\\n' >&2\nexit {dump_exit}\n"
    );
    let restore = "#!/bin/sh\necho '; archive contents'\nexit 0\n";
    for (name, body) in [("pg_dump", dump), ("pg_restore", restore.to_string())] {
        let p = bin.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

#[cfg(unix)]
fn run_pg(vault: &TestVault, stubbin: &std::path::Path) -> common::Out {
    let path_var = format!(
        "{}:{}",
        stubbin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = vault
        .qshelf()
        .args(["db", "--pg", "testdb", "--reason", "nightly safety"])
        .env("PATH", path_var)
        .output()
        .unwrap();
    common::Out {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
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
