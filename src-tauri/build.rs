use std::path::Path;

/// "owner/name" of the GitHub project this copy of the code publishes to: where the app looks for updates.
fn repo() -> Option<String> {
    let out = std::process::Command::new("git").args(["config", "--get", "remote.origin.url"]).output().ok()?;
    let url = String::from_utf8(out.stdout).ok()?;
    let name = url.trim().rsplit_once("github.com")?.1.trim_start_matches([':', '/']).trim_end_matches(".git").to_string();
    (name.split('/').count() == 2 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))).then_some(name)
}

fn main() {
    println!("cargo:rerun-if-changed=icons"); // tauri-build does not watch them: the .exe kept the old one
    if Path::new("../.git/config").exists() {
        println!("cargo:rerun-if-changed=../.git/config");
    }
    if let Some(r) = repo() {
        println!("cargo:rustc-env=CS2HL_REPO={r}");
    }
    tauri_build::build()
}
