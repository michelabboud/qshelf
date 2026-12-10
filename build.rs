//! Windows: link a longPathAware manifest into the `qshelf` binary.
//!
//! The manifest alone does NOT lift the 260-character limit: Windows
//! honours it only when the `LongPathsEnabled` registry policy is also on
//! (`qshelf doctor` reports the policy). qshelf does not depend on either:
//! the Windows platform crate hands every Win32 call an absolute
//! `\\?\`-prefixed path, and std does the same for its own calls, so long
//! paths work with the policy off. The manifest is kept for whatever else
//! the process loads that takes unprefixed paths. MSVC only: the GNU linker has no
//! `/MANIFESTINPUT`. `rustc-link-arg-bins` also reaches the
//! `bin "qshelf" test` harness; that is harmless (the longPathAware
//! setting only widens what paths the test process may open).

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    const MANIFEST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
        <assembly xmlns=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\">\n\
        <application xmlns=\"urn:schemas-microsoft-com:asm.v3\">\n\
        <windowsSettings>\n\
        <longPathAware xmlns=\"http://schemas.microsoft.com/SMI/2016/WindowsSettings\">true</longPathAware>\n\
        </windowsSettings>\n\
        </application>\n\
        </assembly>\n";

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR is set by cargo");
    let manifest_path = Path::new(&out_dir).join("qshelf-longpath.manifest");
    std::fs::write(&manifest_path, MANIFEST).expect("writing the long-path manifest");

    // Unquoted path: rustc writes link arguments to a response file and
    // quotes entries containing spaces itself. Embedding literal quotes
    // here would pass them to mt.exe, which fails to parse the manifest
    // path (LNK1327 on windows-latest).
    // /MANIFEST:EMBED rides along: rustc passes it for the shipped
    // binary (whose generated manifest then merges with ours), but NOT
    // for the `bin "qshelf" test` harness — and the linker rejects
    // /MANIFESTINPUT without it (LNK1220, seen on windows-latest CI).
    // Repeating /MANIFEST:EMBED on the shipped binary is harmless.
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest_path.display()
    );
}
