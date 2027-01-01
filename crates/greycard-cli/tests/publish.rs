//! Integration tests for `greycard publish`: add, list, status,
//! dry-run, initial publish, incremental no-op, edit-triggered update,
//! filter-triggered removal, and service removal.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        greycard_core::testing::remove_dir_retry(&self.0);
    }
}

fn dng(path: &Path, width: usize, height: usize) {
    use greycard_core::raw::{
        Calibration, CfaPattern, LevelPattern, Levels, Orientation, RawFrame, Samples, SensorLayout,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let m = greycard_core::color::WORKING_SPACE
        .from_xyz_matrix()
        .expect("working space matrix");
    let frame = RawFrame {
        make: "Test".into(),
        model: "Cam".into(),
        other_names: Vec::new(),
        width,
        height,
        channels: 1,
        layout: SensorLayout::Cfa(CfaPattern::rggb()),
        samples: Samples::U16(Vec::new()),
        levels: Levels {
            black: LevelPattern::uniform(0.0, 1),
            white: LevelPattern::uniform(65535.0, 1),
            black_deltas: None,
            saturation: None,
        },
        as_shot_coefficients: Some([2.0, 1.0, 1.6]),
        calibrations: vec![Calibration {
            illuminant: 21,
            color_matrix: m.rows.iter().flatten().map(|v| *v as f32).collect(),
            forward_matrix: None,
        }],
        crop: None,
        orientation: Orientation::Normal,
        shot: Default::default(),
        dng: Default::default(),
    };
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            let v = 0.5 + 0.2 * (x as f32 * 0.13).sin() * (y as f32 * 0.09).cos();
            let ramp = 0.02 + 0.9 * x as f32 / width as f32;
            data.extend_from_slice(&[ramp * v * 0.5, ramp * v, ramp * v * 0.6]);
        }
    }
    let image = greycard_core::CameraImage::from_data(width, height, data).unwrap();
    let mut file = std::fs::File::create(path).unwrap();
    greycard_core::dng::write_linear_dng(
        &mut file,
        &frame,
        &image,
        [2.0, 1.0, 1.6],
        &Default::default(),
    )
    .unwrap();
}

fn publish_cmd(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_greycard"))
        .arg("publish")
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .output()
        .expect("greycard publish starts")
}

#[test]
fn publish_cli_end_to_end_sync() {
    let dir = std::env::temp_dir().join(format!("greycard-cli-publish-e2e-{}", std::process::id()));
    greycard_core::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = Scratch(dir.clone());
    let home = dir.join("home");
    let src = dir.join("raws");
    let dst = dir.join("published");
    let f1 = src.join("trip").join("one.dng");
    let f2 = src.join("trip").join("two.dng");
    dng(&f1, 16, 16);
    dng(&f2, 16, 16);

    for f in [&f1, &f2] {
        let mut sc = greycard_edit::Sidecar::default();
        sc.meta.flag = greycard_edit::meta::Flag::Pick;
        sc.save(f).unwrap();
    }

    // 1. Add publish service with opt-in --remove.
    let out = publish_cmd(
        &home,
        &[
            "add",
            "web",
            src.to_str().unwrap(),
            dst.to_str().unwrap(),
            "--recursive",
            "--remove",
            "--filter",
            "flag:pick",
            "--format",
            "jpeg",
        ],
    );
    assert!(
        out.status.success(),
        "add failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        home.join("data")
            .join("greycard")
            .join("publish")
            .join("targets.json")
            .is_file()
    );

    // 2. List targets.
    let out = publish_cmd(&home, &["list"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("web"), "list output: {stdout}");

    // 3. `--no-sidecars` is refused on a target with a filter.
    let out = publish_cmd(&home, &["run", "web", "--cpu", "--no-sidecars"]);
    assert!(!out.status.success());

    // 4. Dry run reports 2 to add on both stdout and stderr and writes nothing.
    let out = publish_cmd(&home, &["run", "web", "--dry-run", "--cpu"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("2 to add"), "dry-run stdout: {stdout}");
    assert!(stderr.contains("2 to add"), "dry-run stderr: {stderr}");
    assert!(!dst.exists());

    // 5. First real run exports both DNGs to JPEGs.
    let out = publish_cmd(&home, &["run", "web", "--cpu"]);
    assert!(
        out.status.success(),
        "run 1 failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("2 added"), "run 1 stderr: {stderr}");
    assert!(dst.join("trip").join("one.jpg").is_file());
    assert!(dst.join("trip").join("two.jpg").is_file());

    // 6. Status immediately after shows 0 pending, 2 unchanged.
    let out = publish_cmd(&home, &["status", "web"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("0 to add, 0 to update, 0 to remove, 2 unchanged"),
        "status output: {stdout}"
    );

    // 7. Edit `one.dng` and unpick `two.dng`.
    let default_edit = greycard_edit::Edit::default();
    let mut sc1 = greycard_edit::Sidecar::load(&f1, &default_edit)
        .unwrap()
        .unwrap();
    let mut e1 = sc1.current().clone();
    e1.light.exposure = 0.75;
    sc1.record(e1);
    sc1.save(&f1).unwrap();

    let mut sc2 = greycard_edit::Sidecar::load(&f2, &default_edit)
        .unwrap()
        .unwrap();
    sc2.meta.flag = greycard_edit::meta::Flag::None;
    sc2.save(&f2).unwrap();

    // 8. Re-run updates `one.jpg` and removes `two.jpg`.
    let out = publish_cmd(&home, &["run", "web", "--cpu"]);
    assert!(
        out.status.success(),
        "run 2 failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("1 updated") && stderr.contains("1 removed"),
        "run 2 stderr: {stderr}"
    );
    assert!(dst.join("trip").join("one.jpg").is_file());
    assert!(!dst.join("trip").join("two.jpg").exists());

    // 9. Remove target leaves exported file intact.
    let out = publish_cmd(&home, &["remove", "web"]);
    assert!(out.status.success());
    assert!(dst.join("trip").join("one.jpg").is_file());
}
