//! `scripts/install.sh` — driven end to end against a fake release served
//! from `file://` URLs (`QSHELF_RELEASE_BASE`), so no network and no real
//! release is involved. The "binary" in each fake archive is a shell
//! script that prints `qshelf <version>`, which is all the installer asks
//! of a candidate before it replaces anything.

#![cfg(unix)]

mod common;

use common::TestVault;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn have(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The installer's own `<arch>-<os>` label for this machine, or `None`
/// where it ships no asset (and refuses by design).
fn label() -> Option<String> {
    let uname = |flag: &str| {
        let out = Command::new("uname").arg(flag).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let os = match uname("-s")?.as_str() {
        s if s.starts_with("Linux") => "linux",
        s if s.starts_with("Darwin") => "macos",
        _ => return None,
    };
    let arch = match uname("-m")?.as_str() {
        "x86_64" | "amd64" => "x86_64",
        "arm64" | "aarch64" => "aarch64",
        _ => return None,
    };
    if os == "linux" && arch == "aarch64" {
        return None;
    }
    Some(format!("{arch}-{os}"))
}

fn sha256(path: &Path) -> String {
    let out = if have("sha256sum") {
        Command::new("sha256sum").arg(path).output().unwrap()
    } else {
        Command::new("shasum")
            .args(["-a", "256"])
            .arg(path)
            .output()
            .unwrap()
    };
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

/// A fake release `version` under `root/<version>/`, whose binary reports
/// `reports` (normally the same version). Returns the `file://` base URL.
fn fake_release(root: &Path, label: &str, version: &str, reports: &str) -> String {
    let dir = root.join(version);
    let stage = dir.join("stage");
    std::fs::create_dir_all(&stage).unwrap();
    let bin = stage.join("qshelf");
    std::fs::write(&bin, format!("#!/bin/sh\necho 'qshelf {reports}'\n")).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let asset = format!("qshelf-{version}-{label}.tar.gz");
    let status = Command::new("tar")
        .arg("-czf")
        .arg(dir.join(&asset))
        .arg("-C")
        .arg(&stage)
        .arg("qshelf")
        .status()
        .unwrap();
    assert!(status.success(), "building the fake archive");
    std::fs::write(
        dir.join("SHA256SUMS"),
        format!("{}  {asset}\n", sha256(&dir.join(&asset))),
    )
    .unwrap();
    format!("file://{}", dir.display())
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn install(install_dir: &Path, base: &str, args: &[&str]) -> Run {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/install.sh");
    let out = Command::new("sh")
        .arg(script)
        .args(args)
        .env("QSHELF_INSTALL_DIR", install_dir)
        .env("QSHELF_RELEASE_BASE", base)
        .env_remove("QSHELF_VERSION")
        .env_remove("QSHELF_FORCE")
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn reported(bin: &Path) -> String {
    let out = Command::new(bin).arg("--version").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `None` (with a SKIPPED line) when the machine lacks what the installer
/// needs, rather than a pass that proved nothing.
fn setup(name: &str) -> Option<(TestVault, String)> {
    let Some(label) = label() else {
        eprintln!("SKIPPED: the installer ships no asset for this OS/arch");
        return None;
    };
    if !have("curl") || !have("tar") || !(have("sha256sum") || have("shasum")) {
        eprintln!("SKIPPED: curl, tar and sha256sum/shasum are needed");
        return None;
    }
    Some((TestVault::new(name), label))
}

#[test]
fn install_upgrades_and_keeps_the_previous_binary() {
    let Some((vault, label)) = setup("install-upgrade") else {
        return;
    };
    let releases = vault.work.join("releases");
    let bin = vault.work.join("bin");
    let old = fake_release(&releases, &label, "0.4.0", "0.4.0");
    let new = fake_release(&releases, &label, "0.5.0", "0.5.0");

    let run = install(&bin, &old, &["v0.4.0"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(names(&bin), vec!["qshelf"]);
    assert!(
        run.stdout.contains("does not authenticate the publisher"),
        "{}",
        run.stdout
    );

    let run = install(&bin, &new, &["0.5.0"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(reported(&bin.join("qshelf")), "qshelf 0.5.0");
    assert_eq!(
        names(&bin),
        vec!["qshelf", "qshelf.bak-0.4.0"],
        "the replaced binary is kept, and no staged file is left behind"
    );
    assert_eq!(reported(&bin.join("qshelf.bak-0.4.0")), "qshelf 0.4.0");
}

#[test]
fn install_refuses_a_downgrade_unless_forced() {
    let Some((vault, label)) = setup("install-downgrade") else {
        return;
    };
    let releases = vault.work.join("releases");
    let bin = vault.work.join("bin");
    let old = fake_release(&releases, &label, "0.4.0", "0.4.0");
    let new = fake_release(&releases, &label, "0.5.0", "0.5.0");
    assert_eq!(install(&bin, &new, &["0.5.0"]).code, 0);

    let run = install(&bin, &old, &["0.4.0"]);
    assert_eq!(run.code, 1, "{}\n{}", run.stdout, run.stderr);
    assert!(
        run.stderr.contains("refusing to downgrade"),
        "{}",
        run.stderr
    );
    assert_eq!(reported(&bin.join("qshelf")), "qshelf 0.5.0");
    assert_eq!(names(&bin), vec!["qshelf"], "nothing staged is left behind");

    let run = install(&bin, &old, &["--force", "0.4.0"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(reported(&bin.join("qshelf")), "qshelf 0.4.0");
    assert_eq!(names(&bin), vec!["qshelf", "qshelf.bak-0.5.0"]);
}

#[test]
fn install_removes_a_rejected_candidate_and_keeps_the_installed_binary() {
    let Some((vault, label)) = setup("install-reject") else {
        return;
    };
    let releases = vault.work.join("releases");
    let bin = vault.work.join("bin");
    let good = fake_release(&releases, &label, "0.4.0", "0.4.0");
    // An archive whose binary claims the wrong version.
    let lying = fake_release(&releases, &label, "0.5.0", "9.9.9");
    assert_eq!(install(&bin, &good, &["0.4.0"]).code, 0);

    let run = install(&bin, &lying, &["0.5.0"]);
    assert_eq!(run.code, 1, "{}\n{}", run.stdout, run.stderr);
    assert!(
        run.stderr.contains("existing installation kept"),
        "{}",
        run.stderr
    );
    assert_eq!(reported(&bin.join("qshelf")), "qshelf 0.4.0");
    assert_eq!(
        names(&bin),
        vec!["qshelf"],
        "the rejected candidate must not be left staged beside the binary"
    );
}

#[test]
fn install_refuses_an_archive_whose_checksum_does_not_match() {
    let Some((vault, label)) = setup("install-checksum") else {
        return;
    };
    let releases = vault.work.join("releases");
    let bin = vault.work.join("bin");
    let base = fake_release(&releases, &label, "0.5.0", "0.5.0");
    std::fs::write(
        releases.join("0.5.0").join("SHA256SUMS"),
        format!("{}  qshelf-0.5.0-{label}.tar.gz\n", "0".repeat(64)),
    )
    .unwrap();
    let run = install(&bin, &base, &["0.5.0"]);
    assert_eq!(run.code, 1, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("checksum mismatch"), "{}", run.stderr);
    assert!(!bin.join("qshelf").exists());
}
