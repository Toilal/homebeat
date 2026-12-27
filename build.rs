use std::{env, path::Path};

/// Rebuilds when the UI does, and refuses a release that would ship without it.
fn main() {
    println!("cargo::rerun-if-changed=ui/dist");
    let release = env::var("PROFILE").is_ok_and(|profile| profile == "release");
    if release && !Path::new("ui/dist/index.html").exists() {
        println!("cargo::error=the UI is not built: run `npm ci && npm run build` in ui/");
    }
}
