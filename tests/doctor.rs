mod common;

use common::TestVault;

#[test]
fn doctor_passes_a_healthy_vault_in_text_and_json() {
    let vault = TestVault::new("doctor");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();

    let out = vault.run(["doctor"]);
    out.assert_ok();
    for needle in [
        "vault root",
        "filesystem",
        "owner-only root",
        "vault sentinel",
        "derived ledger",
    ] {
        assert!(
            out.stdout.contains(needle),
            "missing `{needle}`:\n{}",
            out.stdout
        );
    }

    assert!(
        !out.stdout.contains("FAIL"),
        "a healthy vault must have no failing check:\n{}",
        out.stdout
    );

    let out = vault.run(["doctor", "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"ok\":true"), "{}", out.stdout);
    assert!(out.stdout.contains("\"level\":\"pass\""), "{}", out.stdout);
}

#[test]
fn doctor_fails_loudly_for_a_root_the_law_refuses() {
    let vault = TestVault::new("doctor-tmp");
    let bad_root = common::temp_root().join("qshelf-doctor-refused-vault");
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &bad_root)
        .args(["doctor"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL"), "{stdout}");
    assert!(stdout.contains("vault-root-in-tmp"), "{stdout}");
}

#[test]
fn doctor_reports_a_vault_that_does_not_exist_yet_without_failing() {
    let vault = TestVault::new("doctor-fresh");
    let missing = vault.work.join("not-created-yet");
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &missing)
        .args(["doctor"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("does not exist yet"), "{stdout}");
    assert!(!missing.exists(), "doctor must not create the vault");
}
