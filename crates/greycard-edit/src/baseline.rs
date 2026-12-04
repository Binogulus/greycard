//! The baseline: the stops a raw is brightened by before its own
//! exposure, per body.
//!
//! The Exposure slider's zero is the default develop, and the default
//! develop of a raw is the scene brightened by its body's baseline
//! (the finish adds it where the exposure turns into a gain). One
//! number served every body until the default develop was measured
//! against each camera's own JPEG over a library (`greycard-ui
//! --measure-baseline`): the bodies differ, and a body whose median
//! sits apart from the bodies the Lightroom comparisons found right at
//! [`DEFAULT`] by more than a body's own spread gets its own number
//! here. This is the structure of Adobe's `BaselineExposure`, one
//! number a body.
//!
//! An edit written before the bodies had numbers of their own was made
//! against [`BEFORE_BODIES`] whatever its body, and keeps it
//! ([`crate::Light::baseline`], set by [`crate::migrate`]), so a
//! picture someone finished does not move under them.
//!
//! A DNG's own `BaselineExposure` is carried on the frame and not yet
//! applied: [`for_frame`] gives every frame its body's number. The tag
//! is additive on Adobe's scale, and the numbers here were fitted
//! against Lightroom renders that already carried Adobe's own baseline
//! for the reference bodies. So the rule to come is a neutral (these
//! numbers less Adobe's baseline for those bodies) plus the file's
//! tag; putting the tag in place of [`DEFAULT`] would open a DNG that
//! Adobe's converter made from a Canon raw about half a stop darker
//! than the raw itself. What has to be measured first: one
//! Adobe-converted DNG of a reference body (an R5 Mark II or an R6
//! Mark II), its `BaselineExposure` read, which is the neutral's
//! offset. Until then a phone's DNG, whose tag says its burst is
//! stored dark, opens darker than the phone's picture; and once the
//! rule is in, the Lightroom import's exposure conversion, which goes
//! by [`for_body`], is off for a DNG by the same difference. A DCP's
//! `BaselineExposureOffset`, which the specification adds on top of
//! the file's tag, is read and not applied either; it comes after.

/// The baseline of a body not in [`BODIES`], in stops: where the
/// first reference frames put a Canon's default against Lightroom's
/// and the camera's JPEG.
pub const DEFAULT: f32 = 0.8;

/// The baseline every edit was made against before [`BODIES`]: what a
/// sidecar written then keeps.
pub const BEFORE_BODIES: f32 = 0.8;

/// The bodies whose default develop sits apart from the rest against
/// their camera's own JPEG, and their baseline in stops: [`DEFAULT`]
/// plus the median over the body's sessions (a folder each, the median
/// of its frames without an adaptive setting) of the stops the
/// Exposure slider moves to land the default develop on the camera's
/// JPEG, less the same median over the R5 Mark II's and R6 Mark II's
/// sessions, the bodies Lightroom's own exports put at [`DEFAULT`].
/// A body is here only when that difference, and the same over frames
/// rather than sessions, are both past 0.15 stops on one side, from
/// five sessions or more. The GFX 100S II: 32 frames in 6 sessions,
/// -0.28 by session and -0.18 by frame. The names are as the library
/// names a camera (`camera_name`), compared with case, spaces and
/// punctuation dropped.
pub const BODIES: &[(&str, f32)] = &[("Fujifilm GFX 100S II", 0.52)];

/// A body's name as the tables compare it: case, spaces and
/// punctuation dropped.
pub fn key(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The baseline for a raw of `camera` (as the library names a body);
/// [`DEFAULT`] for none or one not in [`BODIES`].
pub fn for_body(camera: Option<&str>) -> f32 {
    let Some(camera) = camera else {
        return DEFAULT;
    };
    let want = key(camera);
    BODIES
        .iter()
        .find(|(name, _)| key(name) == want)
        .map_or(DEFAULT, |(_, b)| *b)
}

/// [`for_body`] from a raw's make and model as the decoder gives them.
pub fn for_make_model(make: &str, model: &str) -> f32 {
    for_body(Some(&greycard_core::raw::camera_name(make, model)))
}

/// The baseline of a decoded raw: its body's ([`for_make_model`]) for
/// now, whatever its DNG carries. The seam where the file's tag will
/// join it, by the rule in the module's doc, once its neutral is
/// measured. When the file's BaselineExposure is honored here, a
/// merge's is the reference frame's carried over, and its
/// [`headroom`] must not be added on top of it a second time.
pub fn for_frame(frame: &greycard_core::RawFrame) -> f32 {
    for_make_model(&frame.make, &frame.model)
}

/// The stops a frame's capture puts its meant brightness over its
/// samples, by a dynamic-range setting whose amount its file states
/// (`Shot::exposure_lift`, `decode::exposure_lift_path`: a Fujifilm
/// frame's DR200 one stop, DR400 two): what a new edit of the frame
/// carries in [`crate::Edit::lift`], added to the zero its Exposure
/// rests at. None for DR100 and a frame that says nothing; held to
/// four stops, past any setting a camera has. The one rule every maker
/// of a frame's first state goes by.
pub fn lift(stops: Option<f32>) -> Option<f32> {
    stops
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| s.min(4.0))
}

/// What a frame gives a new edit of it: its capture's lift ([`lift`])
/// and whether its file carries its own render (a phone's DNG,
/// `RawFrame::own_render`). Read from the index row, the file's head,
/// or a probe, and laid on a start by [`FrameStart::start`], the one
/// way every maker of a frame's first state takes it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameStart {
    pub lift: Option<f32>,
    pub own_render: bool,
}

impl FrameStart {
    /// A frame's start with a lift alone, as every frame but a phone's
    /// DNG has.
    pub fn lifted(stops: Option<f32>) -> Self {
        FrameStart {
            lift: stops,
            own_render: false,
        }
    }

    /// `edit` as the frame starts it: its lift as [`lift`] holds it,
    /// and the file's own render on where the file carries one
    /// ([`crate::Edit::own_render`]), none otherwise.
    pub fn start(self, mut edit: crate::Edit) -> crate::Edit {
        edit.lift = lift(self.lift);
        edit.own_render = self.own_render.then_some(true);
        edit
    }

    /// The fact a start holds (a line nobody developed): its lift, and
    /// whether it carries the file's own render, on or off.
    pub fn of(edit: &crate::Edit) -> Self {
        FrameStart {
            lift: edit.lift,
            own_render: edit.own_render.is_some(),
        }
    }
}

/// The stops below our baseline that a raw carrying no
/// `BaselineExposure` of its maker's (every format but DNG) is read at
/// under a camera profile's own tone curve, since Adobe's own numbers
/// for those bodies are inside its converter. Measured, not derived:
/// matching mid grey through Adobe Standard's curve gives 0.53, but
/// against the cameras' own JPEGs that left three Olympus frames 1.9
/// to 3.0 L* dark, and 0.37 centers them. The one number: the curve
/// and the profile's look table both read it ([`adobe_lift`]).
pub const ADOBE_GREY_LIFT: f32 = 0.37;

/// A DNG's own `BaselineExposure`, the maker's word for the camera, in
/// stops: none for a file without the tag, and none for one of ours (a
/// merge, a linear DNG of a develop), whose tag is our headroom.
/// Held to ten stops either way.
pub fn makers(frame: &greycard_core::RawFrame) -> Option<f32> {
    frame
        .dng
        .baseline_exposure
        .filter(|s| s.is_finite() && frame.dng.merged.is_none() && !frame.dng.ours)
        .map(|s| s.clamp(-10.0, 10.0))
}

/// The stops a camera profile's own tone curve, and the profile's look
/// table before it, read the picture at over our baseline `ours`:
/// Adobe's `BaselineExposure` less ours. A DNG's own tag ([`makers`])
/// is Adobe's; a raw without one stands in with ours less
/// [`ADOBE_GREY_LIFT`].
pub fn adobe_lift(ours: f32, makers: Option<f32>) -> f32 {
    makers.map_or(-ADOBE_GREY_LIFT, |adobe| adobe - ours)
}

/// The stops a merge of ours stored its samples under the reference
/// frame's scale, as its own tag says; nothing for any other file. An
/// exposure on top of the baseline, so the merge opens at the
/// reference's brightness, and not part of the baseline: the display
/// white follows the body's alone, and the merge renders as its
/// reference did with the range over it left for the Highlights.
pub fn headroom(frame: &greycard_core::RawFrame) -> f32 {
    frame.dng.merged.as_ref().map_or(0.0, |m| m.headroom_stops)
}

/// A merge's `headroom` as the render shows the merge brighter by it:
/// in hundredths of a stop, as the finish's baseline keeps it. What
/// the capture sharpen and the export's sharpen read a merge's levels
/// at, so the two read one scale, the one the picture is shown at.
pub fn shown(headroom: f32) -> f32 {
    f32::from((headroom * 100.0).round() as i16) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_in_the_table_takes_its_own() {
        let gfx = BODIES[0].1;
        assert_eq!(for_body(Some("Fujifilm GFX 100S II")), gfx);
        assert_eq!(for_body(Some("fujifilm gfx100s ii")), gfx);
        assert_eq!(for_make_model("FUJIFILM", "GFX100S II"), gfx);
    }

    #[test]
    fn a_body_not_in_the_table_keeps_the_default() {
        assert_eq!(for_body(Some("Canon EOS R5 Mark II")), DEFAULT);
        assert_eq!(for_body(Some("Canon EOS R6 Mark II")), DEFAULT);
        assert_eq!(for_body(Some("Some Other Body")), DEFAULT);
        assert_eq!(for_body(None), DEFAULT);
        assert_eq!(DEFAULT, BEFORE_BODIES);
    }

    /// A frame its dynamic range exposed under lifts by that many
    /// stops, DR400 two, DR200 one; DR100 and a frame that says
    /// nothing, none; past four stops is no setting, and is held.
    #[test]
    fn a_dr_frame_lifts_by_its_stops() {
        assert_eq!(lift(Some(2.0)), Some(2.0));
        assert_eq!(lift(Some(1.0)), Some(1.0));
        assert_eq!(lift(Some(0.0)), None);
        assert_eq!(lift(None), None);
        assert_eq!(lift(Some(f32::NAN)), None);
        assert_eq!(lift(Some(-1.0)), None);
        assert_eq!(lift(Some(9.0)), Some(4.0));
    }

    /// The lift is the frame's: a Light preset laid on a DR400 frame's
    /// edit keeps the frame's two stops, and a paste or sync of the
    /// Light, or of its exposure alone, from a DR100 frame onto a DR400
    /// frame and back keeps each frame's own, the exposure going across.
    /// Nor is it a develop: an edit with only its lift is a default.
    #[test]
    fn no_preset_paste_or_sync_carries_a_frames_lift() {
        use crate::preset::{Choice, Part};
        use crate::{Edit, Preset, Section};
        let dr400 = Edit {
            lift: lift(Some(2.0)),
            ..Edit::default()
        };
        let mut dr100 = Edit::default();
        dr100.light.exposure = 0.7;
        let preset = Preset::from_edit("Bright", &dr100, &[Section::Light]);
        let laid = preset.applied(&dr400);
        assert_eq!(laid.lift, Some(2.0));
        assert_eq!(laid.light.exposure, 0.7);
        for choice in [
            Choice::whole(&[Section::Light]),
            Choice {
                parts: vec![Part::LightExposure],
                ..Choice::default()
            },
        ] {
            let onto_dr400 = Preset::between_frames(&dr100, &choice).applied(&dr400);
            assert_eq!(onto_dr400.lift, Some(2.0), "{choice:?}");
            assert_eq!(onto_dr400.light.exposure, 0.7);
            let mut source = dr400.clone();
            source.light.exposure = -0.4;
            let onto_dr100 = Preset::between_frames(&source, &choice).applied(&dr100);
            assert_eq!(onto_dr100.lift, None, "{choice:?}");
            assert_eq!(onto_dr100.light.exposure, -0.4);
        }
        assert!(Edit::raw_defaults().iter().any(|d| dr400.develops_as(d)));
        let mut off = Edit::raw_without_lens();
        off.lift = dr400.lift;
        assert!(Edit::raw_defaults().iter().any(|d| off.develops_as(d)));
    }

    /// The file's own render is the frame's as the lift is: a preset, a
    /// paste, or a sync of the whole edit's sections, or of the camera
    /// alone, from an ordinary raw onto a phone's frame keeps the
    /// phone's own render, on or off, and one from the phone's frame onto
    /// an ordinary raw gives it none and so no level of it. On is a
    /// frame's start and no develop; off is a develop.
    #[test]
    fn no_preset_paste_or_sync_carries_a_frames_own_render() {
        use crate::preset::Choice;
        use crate::{Edit, Preset, Section};
        let ordinary = Edit::default();
        for own in [Some(true), Some(false)] {
            let phone = Edit {
                own_render: own,
                ..Edit::default()
            };
            for sections in [Section::ALL, &[Section::Camera][..]] {
                let preset = Preset::from_edit("Look", &ordinary, sections);
                assert_eq!(preset.applied(&phone).own_render, own, "{sections:?}");
                let choice = Choice::whole(sections);
                let across = Preset::between_frames(&ordinary, &choice).applied(&phone);
                assert_eq!(across.own_render, own, "{sections:?}");
                let back = Preset::between_frames(&phone, &choice).applied(&ordinary);
                assert_eq!(back.own_render, None, "{sections:?}");
                assert!(crate::levels::write_floor([&back]) < 17, "{sections:?}");
                let made = Preset::from_edit("Phone", &phone, sections);
                let laid = made.applied(&ordinary);
                assert_eq!(laid.own_render, None, "{sections:?}");
                assert!(crate::levels::write_floor([&laid]) < 17, "{sections:?}");
            }
        }
        let start = FrameStart {
            lift: None,
            own_render: true,
        }
        .start(Edit::default());
        assert!(start.wants_own_render());
        assert!(Edit::raw_defaults().iter().any(|d| start.develops_as(d)));
        let mut off = start.clone();
        off.own_render = Some(false);
        assert!(!Edit::raw_defaults().iter().any(|d| off.develops_as(d)));
        assert!(!off.develops_as(&start) && !start.develops_as(&off));
        assert_eq!(FrameStart::of(&start), FrameStart::of(&off));
    }

    /// A lift a file holds is read by the same rule: none for zero,
    /// under, or not a number (so the file is not held at its level),
    /// held to the bound past it.
    #[test]
    fn a_lift_is_normalized_on_read() {
        let read = |lift: &str| {
            serde_json::from_str::<crate::Edit>(&format!(r#"{{"version": 10, "lift": {lift}}}"#))
                .unwrap()
                .lift
        };
        assert_eq!(read("2.0"), Some(2.0));
        assert_eq!(read("0"), None);
        assert_eq!(read("-1.5"), None);
        assert_eq!(read("null"), None);
        assert_eq!(read(r#""x""#), None);
        assert_eq!(read("9.5"), Some(4.0));
        let e = crate::Edit {
            lift: read("0"),
            ..crate::Edit::default()
        };
        assert_eq!(crate::levels::write_floor([&e]), crate::VERSION);
    }

    /// An edit a build before the bodies' baselines migrated (its zero
    /// kept at [`BEFORE_BODIES`]) with lens corrections off is not a
    /// default: the zero it was made against is a develop, as on master.
    #[test]
    fn a_pre_v6_lens_off_edit_is_not_a_default() {
        let mut old = crate::Edit::raw_without_lens();
        old.light.baseline = Some(BEFORE_BODIES);
        assert!(
            !crate::Edit::raw_defaults()
                .iter()
                .any(|d| old.develops_as(d))
        );
    }

    /// Until its neutral is measured, a DNG's own baseline is carried
    /// and the frame takes its body's all the same.
    #[test]
    fn a_frame_takes_its_bodys_baseline_whatever_its_dng_carries() {
        use greycard_core::raw::{LevelPattern, Levels, Orientation, Samples, SensorLayout};
        let mut frame = greycard_core::RawFrame {
            make: "FUJIFILM".into(),
            model: "GFX100S II".into(),
            other_names: Vec::new(),
            width: 1,
            height: 1,
            channels: 1,
            layout: SensorLayout::Monochrome,
            samples: Samples::U16(vec![0]),
            levels: Levels {
                black: LevelPattern::uniform(0.0, 1),
                white: LevelPattern::uniform(1.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: None,
            calibrations: Vec::new(),
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        };
        assert_eq!(for_frame(&frame), BODIES[0].1);
        frame.dng.baseline_exposure = Some(0.9);
        assert_eq!(for_frame(&frame), BODIES[0].1);
        // A merge of ours says the stops it stored its samples under,
        // apart from the baseline.
        assert_eq!(headroom(&frame), 0.0);
        frame.dng.merged = Some(greycard_core::merge::Tag {
            kind: "hdr".into(),
            headroom_stops: 2.5,
            ..Default::default()
        });
        assert_eq!(for_frame(&frame), BODIES[0].1);
        assert_eq!(headroom(&frame), 2.5);
    }
}
