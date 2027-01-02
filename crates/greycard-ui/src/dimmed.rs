//! A section dimmed because something else stands in for it says why:
//! at the pointer after a rest on its header or its dead switch, and to
//! a screen reader as the description of both. Acting, it says nothing.

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use std::time::Duration;

use crate::App;
use crate::testing::{Bounds, header, section_bounds, section_part, segment, settle, window};

fn move_to(app: &App, x: f32, y: f32) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
    slint::platform::update_timers_and_animations();
}

fn wait(ms: u64) {
    mock_elapsed_time(Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

/// The hover text after a rest 24 px into `b`, past a header's chevron
/// and short of its switch, and gone again once the pointer leaves.
fn hover(app: &App, b: Bounds) -> String {
    let inset = (b.1.width / 2.0).min(24.0);
    move_to(app, b.0.x + inset, b.0.y + b.1.height / 2.0);
    wait(800);
    let tip = app.get_tip_text().to_string();
    move_to(app, 2.0, 2.0);
    assert_eq!(app.get_tip_text(), "", "it leaves with the pointer");
    tip
}

/// The header of `section`, and its switch where it has one, say `why`
/// at the pointer and to a screen reader.
fn says(app: &App, section: &str, why: &str, when: &str) {
    settle(app);
    // White balance alone has no switch.
    let parts: &[&str] = if section == "WhiteBalanceSection" {
        &["Section::row"]
    } else {
        &["Section::row", "Section::header-switch"]
    };
    for part in parts {
        // Scrolled into view by the lookup, so read after it.
        let at = section_bounds(app, section, part);
        let told = section_part(app, section, part)
            .and_then(|e| e.accessible_description())
            .unwrap_or_default();
        assert_eq!(told, why, "{section}'s {part} spoken, {when}");
        assert_eq!(hover(app, at), why, "{section}'s {part}, {when}");
    }
}

/// A raw open on `tab`, with the film data here and FILM off.
fn raw_on(tab: &str) -> App {
    let app = window(1);
    app.set_raw_input(true);
    app.set_film_available(true);
    app.set_film_enabled(false);
    app.set_panel_tab(tab.into());
    settle(&app);
    app
}

#[test]
fn grain_says_the_films_stands_in_until_it_is_at_nothing() {
    let app = raw_on("Effects");
    let why = crate::tr!("FILM's own grain is used instead. Set it to 0% there to use this one.");
    says(&app, "GrainSection", "", "FILM off");
    app.set_film_enabled(true);
    says(&app, "GrainSection", &why, "FILM on");
    app.set_film_grain(0.0);
    says(&app, "GrainSection", "", "the film's at 0%");
    // Split, its color alone is grain of its own.
    app.set_film_grain_split(true);
    app.set_film_grain_chroma(0.5);
    says(&app, "GrainSection", &why, "Chroma alone");
    app.set_film_one_color(true);
    says(&app, "GrainSection", "", "a print of one color");
    app.set_film_one_color(false);
    app.set_film_grain_chroma(0.0);
    says(&app, "GrainSection", "", "Luma and Chroma at 0%");
}

#[test]
fn halation_says_the_films_stands_in_until_it_is_at_nothing() {
    let app = raw_on("Effects");
    let why =
        crate::tr!("FILM's own halation is used instead. Set it to 0% there to use this one.");
    says(&app, "HalationSection", "", "FILM off");
    app.set_film_enabled(true);
    says(&app, "HalationSection", &why, "FILM on");
    app.set_film_halation(0.0);
    says(&app, "HalationSection", "", "the film's at 0%");
}

#[test]
fn look_says_film_sets_it() {
    let app = raw_on("Develop");
    let why = crate::tr!("FILM sets the look while it is on");
    for folded in [false, true] {
        app.set_collapsed_look(folded);
        app.set_film_enabled(false);
        says(&app, "LookSection", "", "FILM off");
        app.set_film_enabled(true);
        says(&app, "LookSection", &why, "FILM on");
    }
}

#[test]
fn the_color_mixer_says_black_and_white_is_on() {
    let app = raw_on("Develop");
    let why = crate::tr!("Has no effect while BLACK & WHITE is on");
    says(&app, "MixerSection", "", "in color");
    app.set_bw_enabled(true);
    says(&app, "MixerSection", &why, "in black and white");
}

#[test]
fn white_balance_says_the_camera_records_no_color() {
    let app = raw_on("Develop");
    let why = crate::tr!("Has no effect: this camera records no color");
    says(&app, "WhiteBalanceSection", "", "a color raw");
    app.set_monochrome_open(true);
    says(&app, "WhiteBalanceSection", &why, "a monochrome raw");
}

/// The display curve's words and its options both say what stands in
/// for it, and a click on a dimmed option still chooses nothing.
#[test]
fn the_display_curve_says_what_stands_in_for_it() {
    let app = raw_on("Develop");
    app.set_collapsed_light(false);
    let curve = "LightSection::display-curve-choice";
    let agx = |app: &App| {
        crate::testing::by_id(app, curve);
        ElementHandle::find_by_element_id(app, curve)
            .next()
            .expect("the choice")
            .query_descendants()
            .match_id("Segmented::seg")
            .find_all()
            .into_iter()
            .find(|e| crate::testing::key_of(e).as_deref() == Some("AgX"))
            .expect("AgX")
    };
    let check = |why: &str, when: &str| {
        settle(&app);
        // Scrolled into view, then read where it lies.
        crate::testing::by_id(&app, curve);
        let words = crate::testing::by_id(&app, "LightSection::display-curve-words");
        assert_eq!(hover(&app, words), why, "the words, {when}");
        assert_eq!(hover(&app, segment(&app, curve, "AgX")), why, "AgX, {when}");
        let told = agx(&app).accessible_description().unwrap_or_default();
        assert_eq!(told, why, "AgX spoken, {when}");
    };
    let film = crate::tr!("FILM sets the display curve while it is on");
    let profile = crate::tr!("Profile tone curve takes its place while it is on");
    check("", "nothing in its place");
    app.set_camera_profile_has_curve(true);
    app.set_camera_tone_curve(true);
    check(&profile, "the profile's curve on");
    app.set_film_enabled(true);
    check(&film, "FILM on, over the profile's curve");
    app.set_camera_tone_curve(false);
    check(&film, "FILM on");
    let was = app.get_display_curve();
    assert_ne!(was, "AgX");
    crate::testing::click_segment(&app, curve, "AgX");
    assert_eq!(app.get_display_curve(), was, "dimmed, it takes no click");
    app.set_film_enabled(false);
    check("", "FILM off again");
    crate::testing::click_segment(&app, curve, "AgX");
    assert_eq!(app.get_display_curve(), "AgX");
}

/// A dimmed section's header still folds it, and its dead switch still
/// takes a click for itself and changes nothing. A press takes the
/// words down, and none come up while the header is dragged.
#[test]
fn a_dimmed_header_folds_and_drags_as_before() {
    let app = raw_on("Effects");
    app.set_film_enabled(true);
    app.set_collapsed_grain(true);
    settle(&app);
    let (at, size) = section_bounds(&app, "GrainSection", "Section::header-switch");
    let on = app.get_grain_enabled();
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(app.get_grain_enabled(), on);
    assert!(app.get_collapsed_grain(), "the dead switch folds nothing");

    let (at, size) = header(&app, "GrainSection");
    let (x, y) = (at.x + 24.0, at.y + size.height / 2.0);
    crate::testing::click(&app, x, y);
    assert!(!app.get_collapsed_grain(), "the header unfolds it");
    crate::testing::click(&app, x, y);
    assert!(app.get_collapsed_grain(), "and folds it");
    settle(&app);

    move_to(&app, x, y);
    wait(800);
    assert_ne!(app.get_tip_text(), "", "up after a rest");
    let button = PointerEventButton::Left;
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(x, y),
        button,
    });
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_tip_text(), "", "a press takes it down");
    // Past the 8 px that make a press a drag, and held there.
    move_to(&app, x, y + 12.0);
    wait(800);
    assert_eq!(app.get_tip_text(), "", "none over a drag");
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(x, y + 12.0),
        button,
    });
    settle(&app);
    assert!(
        !app.get_collapsed_grain(),
        "a drop that moves nothing is a click, as on any header"
    );
}

/// Words up as the section comes back to itself under a still pointer
/// (a key, an undo) go down with it.
#[test]
fn the_words_go_down_when_the_section_acts_again() {
    for part in ["header", "switch", "words", "choice"] {
        let app = raw_on("Develop");
        app.set_collapsed_light(false);
        app.set_film_enabled(true);
        settle(&app);
        let b = match part {
            "header" => header(&app, "LookSection"),
            "switch" => section_bounds(&app, "LookSection", "Section::header-switch"),
            "words" => crate::testing::by_id(&app, "LightSection::display-curve-words"),
            _ => {
                crate::testing::by_id(&app, "LightSection::display-curve-choice");
                segment(&app, "LightSection::display-curve-choice", "AgX")
            }
        };
        move_to(
            &app,
            b.0.x + (b.1.width / 2.0).min(24.0),
            b.0.y + b.1.height / 2.0,
        );
        wait(800);
        assert_ne!(app.get_tip_text(), "", "up on the {part}");
        app.set_film_enabled(false);
        wait(800);
        assert_eq!(app.get_tip_text(), "", "down on the {part}");
    }
}
