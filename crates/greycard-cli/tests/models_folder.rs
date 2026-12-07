//! `greycard models` and the models folder the editor's Settings
//! choose: the store the command line lists is the folder the settings
//! name, the cache's when they name none, and a folder that is not
//! there is said so and never made, the cache's never used in its
//! place.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of the test's own, gone when the test is, however it ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        greycard_core::testing::remove_dir_retry(&self.0);
    }
}

/// `greycard models`, its settings, caches and log in `home`.
fn models(home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_greycard"))
        .arg("models")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .output()
        .expect("greycard runs")
}

/// The `store` line `greycard models` prints.
fn store_line(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.starts_with("store "))
        .unwrap_or_default()
        .split_whitespace()
        .skip(1)
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_command_line_keeps_the_models_where_the_settings_say() {
    let scratch = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("cli-models-folder-{}", std::process::id())),
    );
    let home = &scratch.0;
    greycard_core::testing::remove_dir_retry(home);
    std::fs::create_dir_all(home.join("config").join("greycard")).unwrap();

    // No setting: the cache's store, as always.
    let out = models(home);
    assert!(out.status.success(), "{out:?}");
    let cache = home.join("cache").join("greycard").join("models");
    assert_eq!(store_line(&out), cache.display().to_string());

    // A folder chosen: that one.
    let chosen = home.join("big drive").join("models");
    std::fs::create_dir_all(&chosen).unwrap();
    // As the editor leaves a folder it was given: marked.
    std::fs::write(chosen.join(".greycard-models"), "").unwrap();
    let settings = home.join("config").join("greycard").join("settings.json");
    std::fs::write(&settings, format!(r#"{{"models_folder": {chosen:?}}}"#)).unwrap();
    let out = models(home);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(store_line(&out), chosen.display().to_string());

    // An empty mount point, its drive gone: not taken for the folder.
    let mount = home.join("mnt");
    std::fs::create_dir_all(&mount).unwrap();
    std::fs::write(&settings, format!(r#"{{"models_folder": {mount:?}}}"#)).unwrap();
    let out = models(home);
    assert_eq!(store_line(&out), format!("{} (not found)", mount.display()));

    // Unplugged: said, not made, and not the cache's.
    let gone = home.join("unplugged").join("models");
    std::fs::write(&settings, format!(r#"{{"models_folder": {gone:?}}}"#)).unwrap();
    let out = models(home);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(store_line(&out), format!("{} (not found)", gone.display()));
    assert!(!home.join("unplugged").exists());
}
