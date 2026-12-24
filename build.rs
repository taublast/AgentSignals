use std::{env, fs, path::Path};

// Windows: the exe's icon (resource 1), shown by Explorer, the window and the taskbar.
// Desktop: the assets go next to the exe, where drawnui reads them first, so the app also runs
// when it is started from another folder. Linux reads the window icon from icon.ico next to the exe.
fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=assets");
    dev_iteration();
    // The build machine runs this script: look at the target, not at the host. The web build
    // takes its assets and favicon from web.ps1 / web.sh, Android from the APK.
    let target = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target == "emscripten" || target == "android" {
        return;
    }
    if target == "windows" {
        embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
    // OUT_DIR is target/<profile>/build/<package>-<hash>/out; the exe is in target/<profile>.
    let out = env::var("OUT_DIR").unwrap();
    let exe_folder = Path::new(&out).ancestors().nth(3).unwrap();
    copy_folder(Path::new("assets"), &exe_folder.join("assets"));
    if target == "linux" {
        fs::copy("icon.ico", exe_folder.join("icon.ico")).unwrap();
    }
}

/// A build that is not a release (dev/release.ps1 and dev/release.sh set AGENTSIGNALS_RELEASE)
/// gets a number that grows with every build of changed sources, shown in the title bar.
fn dev_iteration() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=AGENTSIGNALS_RELEASE");
    if env::var_os("AGENTSIGNALS_RELEASE").is_some() {
        return;
    }
    // One counter for all profiles and targets: target/dev-iteration.
    let out = env::var("OUT_DIR").unwrap();
    let Some(target) = Path::new(&out).ancestors().find(|p| p.file_name().is_some_and(|n| n == "target")) else { return };
    let file = target.join("dev-iteration");
    // The same sources keep their number, so both halves of a universal macOS build show one.
    let stamp = newest(Path::new("src")).max(newest(Path::new("Cargo.toml")));
    let saved = fs::read_to_string(&file).unwrap_or_default();
    let mut parts = saved.split_whitespace().map(|x| x.parse::<u64>().unwrap_or(0));
    let (last, last_stamp) = (parts.next().unwrap_or(0) as u32, parts.next().unwrap_or(0));
    let n = if last_stamp == stamp && last > 0 { last } else { last + 1 };
    let _ = fs::write(&file, format!("{n} {stamp}"));
    println!("cargo:rustc-env=AGENTSIGNALS_DEV={n}");
}

/// The newest modification time under `path`, in seconds.
fn newest(path: &Path) -> u64 {
    let own = fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let inner = fs::read_dir(path).into_iter().flatten().flatten().map(|e| newest(&e.path())).max().unwrap_or(0);
    own.max(inner)
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            copy_folder(&source, &target);
        } else {
            fs::copy(&source, &target).unwrap();
        }
    }
}
