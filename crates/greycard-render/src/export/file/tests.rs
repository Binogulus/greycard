use super::*;
use greycard_core::image::WorkingImage;

use super::super::rendering::render;
use super::super::tests::{framed, scratch};
use crate::export::jxl_tests;
use crate::finish;

#[test]
fn every_format_carries_the_source_exif() {
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let edit = greycard_edit::Edit::default();
    let source = (w as u32, h as u32);
    let dir = std::env::temp_dir().join(format!("greycard-exif-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let carries = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    for format in Format::ALL {
        let settings = Settings {
            format,
            ..Settings::default()
        };
        let path = dir.join(format!("e.{}", format.extension()));
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            source,
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let origin = Origin {
            source_name: Some("IMG_0001.CR3".into()),
            edit: Some(edit.to_json()),
            ..Default::default()
        };
        write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        // The export's own account, in the XMP, whatever the container.
        // The TIFF's packet lies in the file as it is (the image crate
        // sizes the tiff crate's buffers by the picture, and refuses a
        // packet longer than this small one's pixels; exiv2 reads it).
        let xmp = match format {
            // Its box is as it is in the file too.
            Format::Tiff | Format::Tiff8 | Format::JpegXl => bytes.clone(),
            _ => {
                let mut decoder = image::ImageReader::open(&path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                image::ImageDecoder::xmp_metadata(&mut decoder)
                    .unwrap()
                    .expect("XMP")
            }
        };
        assert!(carries(
            &xmp,
            b"<greycard:Source>IMG_0001.CR3</greycard:Source>"
        ));
        assert!(carries(&xmp, b"<greycard:Edit>"), "{}", format.name());
        assert!(
            carries(&xmp, settings.describe().as_bytes()),
            "{}",
            format.name()
        );
        // The camera and the software, wherever the container keeps them.
        let exif = match format {
            Format::Tiff | Format::Tiff8 | Format::JpegXl => bytes,
            _ => {
                let mut decoder = image::ImageReader::open(&path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                image::ImageDecoder::exif_metadata(&mut decoder)
                    .unwrap()
                    .expect("EXIF")
            }
        };
        assert!(carries(&exif, b"EOS R6m2"), "{}", format.name());
        assert!(carries(&exif, SOFTWARE.as_bytes()), "{}", format.name());
        // The picture still opens.
        let back = greycard_core::picture::decode_picture_path(&path).unwrap();
        let size = (back.image.width as u32, back.image.height as u32);
        assert_eq!(size, source);
    }
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn the_metadata_policy_leaves_out_what_it_says() {
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let edit = greycard_edit::Edit::default();
    let dir = scratch("metadata");
    let carries = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    let origin = Origin {
        source_name: Some("IMG_0001.CR3".into()),
        edit: Some(edit.to_json()),
        ..Default::default()
    };
    for (policy, format) in Metadata::ALL
        .into_iter()
        .flat_map(|p| Format::ALL.map(|f| (p, f)))
    {
        let settings = Settings {
            metadata: policy,
            format,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let path = dir.join(format!("m-{}.{}", policy.name(), format.extension()));
        write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
        // Whatever the container, the packets lie in the file
        // uncompressed, so the bytes say what is there.
        let bytes = std::fs::read(&path).unwrap();
        let camera = carries(&bytes, b"EOS R6m2");
        let source = carries(&bytes, b"<greycard:Source>");
        let recipe = carries(&bytes, b"<greycard:Edit>");
        let what = format!("{} {}", policy.name(), format.name());
        match policy {
            Metadata::All => assert!(camera && source && recipe, "{what}"),
            Metadata::NoEdit => assert!(camera && source && !recipe, "{what}"),
            Metadata::None => assert!(!camera && !source && !recipe, "{what}"),
        }
        // The profile is written whatever the policy.
        // A PNG's is compressed, so the decoder reads it; the image
        // crate reads none out of a TIFF, whose bytes hold it whole.
        let icc = settings.space.icc().unwrap();
        let profile = match format {
            Format::Tiff | Format::Tiff8 => carries(&bytes, &icc),
            // Named, not carried.
            Format::JpegXl => jxl_tests::open(&bytes).1.is_some(),
            _ => {
                let mut decoder = image::ImageReader::open(&path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                image::ImageDecoder::icc_profile(&mut decoder).unwrap() == Some(icc)
            }
        };
        assert!(profile, "{what}");
    }
    crate::testing::remove_dir_retry(&dir);
}

/// The user's author and copyright, in every format and under every
/// policy, read back by our own picture reader as the EXIF's
/// `Artist` and `Copyright` and found in the XMP as `dc:creator` and
/// `dc:rights`, over the camera's own. With none said, the camera's
/// travel as before. Under None nothing, said or not.
#[test]
fn the_users_rights_are_in_every_format_under_every_policy() {
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let mut metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    metadata.exif.artist = Some("Camera Owner".into());
    metadata.exif.copyright = Some("camera notice".into());
    let edit = greycard_edit::Edit::default();
    let dir = scratch("rights");
    let carries =
        |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let origin = Origin {
        source_name: Some("IMG_0001.CR3".into()),
        edit: Some(edit.to_json()),
        ..Default::default()
    };
    let mine = Rights::new("Zoë Ångström", "© 2026 Zoë Ångström");
    for (said, policy, format) in [false, true].into_iter().flat_map(|said| {
        Metadata::ALL
            .into_iter()
            .flat_map(move |p| Format::ALL.map(|f| (said, p, f)))
    }) {
        let settings = Settings {
            metadata: policy,
            format,
            rights: if said {
                mine.clone()
            } else {
                Rights::default()
            },
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let path = dir.join(format!("r-{said}-{}.{}", policy.name(), format.extension()));
        write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
        let what = format!("{said} {} {}", policy.name(), format.name());
        let back = greycard_core::picture::decode_picture_path(&path)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        let (artist, copyright) = (
            back.metadata.exif.artist.as_deref(),
            back.metadata.exif.copyright.as_deref(),
        );
        let bytes = std::fs::read(&path).unwrap();
        let xmp = match format {
            // The TIFF's packet lies in the file as it is, and the
            // JPEG XL's.
            Format::Tiff | Format::Tiff8 | Format::JpegXl => bytes.clone(),
            _ => {
                let mut decoder = image::ImageReader::open(&path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                image::ImageDecoder::xmp_metadata(&mut decoder)
                    .unwrap()
                    .unwrap_or_default()
            }
        };
        let dc = carries(&xmp, "<rdf:li>Zoë Ångström</rdf:li>")
            && carries(
                &xmp,
                "<rdf:li xml:lang=\"x-default\">© 2026 Zoë Ångström</rdf:li>",
            );
        match (said, policy) {
            (_, Metadata::None) => {
                assert_eq!((artist, copyright), (None, None), "{what}");
                assert!(!carries(&bytes, "Camera Owner") && !dc, "{what}");
                assert!(!carries(&bytes, "Zoë Ångström"), "{what}");
            }
            (true, _) => {
                assert_eq!(artist, Some("Zoë Ångström"), "{what}");
                assert_eq!(copyright, Some("© 2026 Zoë Ångström"), "{what}");
                assert!(dc, "{what}");
                assert!(!carries(&bytes, "Camera Owner"), "{what}");
            }
            (false, _) => {
                assert_eq!(artist, Some("Camera Owner"), "{what}");
                assert_eq!(copyright, Some("camera notice"), "{what}");
                assert!(!carries(&xmp, "dc:"), "{what}");
            }
        }
        // None keeps the camera out whatever the rights.
        if policy == Metadata::None {
            assert!(!carries(&bytes, "EOS R6m2"), "{what}");
            assert!(!carries(&bytes, "<greycard:Source>"), "{what}");
        }
        assert_eq!((back.image.width, back.image.height), (w, h), "{what}");
    }
    // With no source's tags at all, the rights alone.
    let settings = Settings {
        rights: mine.clone(),
        ..Settings::default()
    };
    let rendered = render(
        &image,
        &edit,
        &greycard_edit::NoStores,
        (w as u32, h as u32),
        &settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    );
    let path = dir.join("no-source.jpg");
    write(&rendered, &settings, &path, None, &origin).unwrap();
    let back = greycard_core::picture::decode_picture_path(&path).unwrap();
    assert_eq!(back.metadata.exif.artist.as_deref(), Some("Zoë Ångström"));
    // And under None, with no source either, nothing.
    let settings = Settings {
        metadata: Metadata::None,
        ..settings
    };
    let path = dir.join("no-source-none.jpg");
    write(&rendered, &settings, &path, None, &origin).unwrap();
    let back = greycard_core::picture::decode_picture_path(&path).unwrap();
    assert_eq!(back.metadata.exif.artist, None);
    crate::testing::remove_dir_retry(&dir);
}

/// An export under Metadata None in `format`, with the user's
/// author and copyright said and a camera that names its own, from
/// a source and from none: the file carries neither, no EXIF and
/// no XMP at all.
fn none_carries_no_rights(format: Format) {
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let mut metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    metadata.exif.artist = Some("Camera Owner".into());
    metadata.exif.copyright = Some("camera notice".into());
    let edit = greycard_edit::Edit::default();
    let dir = scratch(&format!("none-rights-{}", format.extension()));
    let settings = Settings {
        metadata: Metadata::None,
        format,
        rights: Rights::new("Zoë Ångström", "© 2026 Zoë Ångström"),
        ..Settings::default()
    };
    let rendered = render(
        &image,
        &edit,
        &greycard_edit::NoStores,
        (w as u32, h as u32),
        &settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    );
    let carries =
        |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let origin = Origin {
        said: framed(),
        ..Origin::default()
    };
    for (i, source) in [Some(&metadata), None].into_iter().enumerate() {
        let path = dir.join(format!("none-{i}.{}", format.extension()));
        write(&rendered, &settings, &path, source, &origin).unwrap();
        let what = format!("{} from source {}", format.name(), source.is_some());
        let bytes = std::fs::read(&path).unwrap();
        for word in [
            "Zoë Ångström",
            "Camera Owner",
            "camera notice",
            "dc:creator",
            "dc:rights",
            "x:xmpmeta",
            "Fish",
            "Boats",
            "Bergen",
            "Bryggen",
            "Vestland",
            "Norge",
            "harbor",
            "subject",
            "Rating",
            "Purple",
        ] {
            assert!(!carries(&bytes, word), "{what}: {word}");
        }
        let back = greycard_core::picture::decode_picture_path(&path)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(back.metadata.exif.artist, None, "{what}");
        assert_eq!(back.metadata.exif.copyright, None, "{what}");
        if !matches!(format, Format::Tiff | Format::Tiff8) {
            let mut decoder = image::ImageReader::open(&path)
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(
                image::ImageDecoder::exif_metadata(&mut decoder).unwrap(),
                None,
                "{what}"
            );
            assert_eq!(
                image::ImageDecoder::xmp_metadata(&mut decoder).unwrap(),
                None,
                "{what}"
            );
        }
    }
    crate::testing::remove_dir_retry(&dir);
}

/// A sidecar's position over the camera's in every format that
/// carries EXIF, with a source and with none; and under Metadata
/// None neither, the camera's nor the sidecar's.
#[test]
fn a_sidecar_position_is_carried_over_the_cameras_and_stripped_with_the_rest() {
    use ::rawler::exif::ExifGPS;
    use ::rawler::formats::tiff::Rational;
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let mut metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let whole = |d: u32| {
        [
            Rational::new(d, 1),
            Rational::new(0, 1),
            Rational::new(0, 1),
        ]
    };
    metadata.exif.gps = Some(ExifGPS {
        gps_latitude_ref: Some("N".into()),
        gps_latitude: Some(whole(10)),
        gps_longitude_ref: Some("E".into()),
        gps_longitude: Some(whole(20)),
        ..Default::default()
    });
    let edit = greycard_edit::Edit::default();
    let dir = scratch("sidecar-position");
    let origin = Origin {
        said: Rights::default().with_position(greycard_core::exif::Position::new(
            -41.2865,
            174.7762,
            Some(17.5),
        )),
        ..Origin::default()
    };
    let number = |r: Rational| f64::from(r.n) / f64::from(r.d);
    let degrees = |c: [Rational; 3]| number(c[0]) + number(c[1]) / 60.0 + number(c[2]) / 3600.0;
    for format in [
        Format::Jpeg,
        Format::Png,
        Format::Tiff,
        Format::Tiff8,
        Format::WebP,
    ] {
        for policy in Metadata::ALL {
            let settings = Settings {
                format,
                metadata: policy,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            for (i, source) in [Some(&metadata), None].into_iter().enumerate() {
                let what = format!("{} {} source {}", format.name(), policy.name(), i == 0);
                let path = dir.join(format!("p-{}-{i}.{}", policy.name(), format.extension()));
                write(&rendered, &settings, &path, source, &origin).unwrap();
                let gps = greycard_core::picture::decode_picture_path(&path)
                    .unwrap_or_else(|e| panic!("{what}: {e}"))
                    .metadata
                    .exif
                    .gps;
                if policy == Metadata::None {
                    assert_eq!(gps, None, "{what}");
                    continue;
                }
                let gps = gps.unwrap_or_else(|| panic!("{what}: no GPS"));
                assert_eq!(gps.gps_latitude_ref.as_deref(), Some("S"), "{what}");
                assert_eq!(gps.gps_longitude_ref.as_deref(), Some("E"), "{what}");
                let lat = degrees(gps.gps_latitude.unwrap());
                let lon = degrees(gps.gps_longitude.unwrap());
                assert!((lat - 41.2865).abs() < 1e-6, "{what}: {lat}");
                assert!((lon - 174.7762).abs() < 1e-6, "{what}: {lon}");
                assert_eq!(gps.gps_altitude.map(number), Some(17.5), "{what}");
                assert_eq!(gps.gps_altitude_ref, Some(0), "{what}");
            }
        }
    }
    // With no sidecar position the camera's stands, as before.
    let settings = Settings {
        format: Format::Jpeg,
        ..Settings::default()
    };
    let rendered = render(
        &image,
        &edit,
        &greycard_edit::NoStores,
        (w as u32, h as u32),
        &settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    );
    let path = dir.join("camera.jpg");
    write(
        &rendered,
        &settings,
        &path,
        Some(&metadata),
        &Origin::default(),
    )
    .unwrap();
    let gps = greycard_core::picture::decode_picture_path(&path)
        .unwrap()
        .metadata
        .exif
        .gps
        .expect("the camera's GPS");
    assert_eq!(gps.gps_latitude.map(degrees), Some(10.0));
    crate::testing::remove_dir_retry(&dir);
}

/// A JPEG of a frame with keywords carries them as `dc:subject`'s
/// bag in the packet read back, and as `XPKeywords`; one with none
/// carries no subject at all.
#[test]
fn a_jpeg_carries_the_frames_keywords() {
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let edit = greycard_edit::Edit::default();
    let dir = scratch("frame-keywords");
    let settings = Settings {
        format: Format::Jpeg,
        ..Settings::default()
    };
    let rendered = render(
        &image,
        &edit,
        &greycard_edit::NoStores,
        (w as u32, h as u32),
        &settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    );
    let meta = |words: &[&str]| {
        let mut meta = greycard_edit::Meta::default();
        meta.set_keywords(words.iter().map(|w| w.to_string()).collect());
        said_of(&meta)
    };
    let packet_of = |said: Rights, name: &str| {
        let path = dir.join(name);
        let origin = Origin {
            said,
            ..Default::default()
        };
        write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
        let mut decoder = image::ImageReader::open(&path)
            .unwrap()
            .into_decoder()
            .unwrap();
        let xmp = image::ImageDecoder::xmp_metadata(&mut decoder)
            .unwrap()
            .expect("a packet");
        let exif = image::ImageDecoder::exif_metadata(&mut decoder)
            .unwrap()
            .expect("an EXIF");
        (String::from_utf8(xmp).unwrap(), exif)
    };
    let (packet, exif) = packet_of(
        meta(&["Harbor & <quay>", "港の夕暮れ", "harbor & <QUAY>"]),
        "k.jpg",
    );
    let subject = packet
        .split_once("<dc:subject>")
        .and_then(|(_, rest)| rest.split_once("</dc:subject>"))
        .map(|(s, _)| s)
        .unwrap_or_else(|| panic!("no subject: {packet}"));
    let items: Vec<&str> = subject
        .split("<rdf:li>")
        .skip(1)
        .map(|li| li.split_once("</rdf:li>").unwrap().0)
        .collect();
    assert!(subject.contains("<rdf:Bag>"), "{packet}");
    assert_eq!(items, ["Harbor &amp; &lt;quay&gt;", "港の夕暮れ"]);
    let xp: Vec<u8> = "Harbor & <quay>;港の夕暮れ\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");

    let (packet, _) = packet_of(meta(&[]), "none.jpg");
    assert!(!packet.contains("subject"), "{packet}");

    // A path goes in as its flat words, every part, with
    // Lightroom's paths beside them in the XMP.
    let items_of = |packet: &str, prop: &str| -> Vec<String> {
        let (open, close) = (format!("<{prop}>"), format!("</{prop}>"));
        let inner = packet
            .split_once(open.as_str())
            .and_then(|(_, rest)| rest.split_once(close.as_str()))
            .map(|(s, _)| s)
            .unwrap_or_else(|| panic!("no {prop}: {packet}"));
        inner
            .split("<rdf:li>")
            .skip(1)
            .map(|li| li.split_once("</rdf:li>").unwrap().0.to_string())
            .collect()
    };
    let paths = meta(&["Places/Scotland/Skye", "Sea"]);
    let (packet, exif) = packet_of(paths.clone(), "paths.jpg");
    assert_eq!(
        items_of(&packet, "dc:subject"),
        ["Places", "Scotland", "Skye", "Sea"]
    );
    assert_eq!(
        items_of(&packet, "lr:hierarchicalSubject"),
        ["Places|Scotland|Skye", "Sea"]
    );
    assert!(packet.contains(r#"xmlns:lr="http://ns.adobe.com/lightroom/1.0/""#));
    let xp: Vec<u8> = "Places;Scotland;Skye;Sea\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");
    // Plain words make no paths.
    let (packet, _) = packet_of(meta(&["Sea", "Rocks"]), "plain.jpg");
    assert!(!packet.contains("hierarchicalSubject"), "{packet}");

    // And under no metadata, none of them.
    let bare = Settings {
        metadata: Metadata::None,
        ..settings.clone()
    };
    let path = dir.join("bare.jpg");
    let origin = Origin {
        said: paths,
        ..Default::default()
    };
    write(&rendered, &bare, &path, Some(&metadata), &origin).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    for word in [&b"hierarchicalSubject"[..], b"Scotland"] {
        assert!(!bytes.windows(word.len()).any(|w| w == word));
    }
    crate::testing::remove_dir_retry(&dir);
}

/// Each part of a frame's terms and its creator's contact is said as
/// itself, none as another.
#[test]
fn a_frames_terms_and_contact_are_each_said_as_themselves() {
    let said = said_of(&greycard_edit::Meta {
        credit: greycard_edit::meta::Credit {
            usage_terms: "terms".into(),
            rights_url: "web".into(),
            email: "email".into(),
            website: "website".into(),
            phone: "phone".into(),
            address: "address".into(),
            contact_city: "city".into(),
            contact_region: "region".into(),
            contact_postcode: "postcode".into(),
            contact_country: "country".into(),
            data_mining: "mining".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    let some = |text: &str| Some(text.to_string());
    let want = Rights {
        usage_terms: some("terms"),
        web_statement: some("web"),
        email: some("email"),
        website: some("website"),
        phone: some("phone"),
        address: some("address"),
        contact_city: some("city"),
        contact_region: some("region"),
        contact_postcode: some("postcode"),
        contact_country: some("country"),
        data_mining: some("mining"),
        ..Default::default()
    };
    assert_eq!(said, want);
}

/// A frame's stars and label as its meta holds them: the stars 1 to
/// 5 and the label by the sidecar's own name; none for an unrated or
/// unlabeled frame, and a reject not at all.
#[test]
fn a_frames_stars_and_label_are_said_as_the_sidecar_names_them() {
    use greycard_edit::meta::{Flag, Label};
    let of = |rating: u8, flag: Flag, label: Label| {
        let said = said_of(&greycard_edit::Meta {
            rating,
            flag,
            label,
            ..Default::default()
        });
        (said.rating, said.label)
    };
    assert_eq!(of(4, Flag::None, Label::None), (Some(4), None));
    assert_eq!(of(0, Flag::Pick, Label::None), (None, None));
    assert_eq!(of(0, Flag::Reject, Label::None), (None, None));
    assert_eq!(of(2, Flag::Reject, Label::None), (Some(2), None));
    assert_eq!(of(0, Flag::None, Label::Blue), (None, Some("Blue".into())));
    assert_eq!(
        of(5, Flag::None, Label::Yellow),
        (Some(5), Some("Yellow".into()))
    );
    for label in greycard_edit::meta::Label::ALL {
        let said = of(0, Flag::None, label).1;
        assert_eq!(said.is_none(), label == Label::None);
        if let Some(name) = said {
            assert_eq!(name, label.name());
        }
    }
}

/// A frame's position is said for its GPS directory; withheld, none
/// is said and the camera's is left out; with neither, nothing is
/// said of where.
#[test]
fn a_frames_position_is_said_or_withheld() {
    use greycard_edit::meta::{Place, Position};
    let here = Position::new(50.829612, -0.857104, Some(3.2));
    let placed = greycard_edit::Meta {
        position: here.map(Place::At),
        ..Default::default()
    };
    assert_eq!(said_of(&placed).position, here.map(Into::into));
    assert!(said_of(&placed).says_where());
    let withheld = said_of(&greycard_edit::Meta {
        position: Some(Place::Withheld),
        ..Default::default()
    });
    assert!(withheld.position.is_none() && withheld.position_withheld);
    assert!(withheld.says_where());
    assert!(!said_of(&greycard_edit::Meta::default()).says_where());
}

/// A frame's title, caption, and location in every format, under
/// All and No edit, from a source and from none: in the XMP, escaped
/// and in the standard places, and the caption in the EXIF too; the
/// settings' author beside them.
#[test]
fn a_frames_words_are_in_every_format() {
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let edit = greycard_edit::Edit::default();
    let dir = scratch("frame-words");
    let carries =
        |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let said = framed();
    let caption = said.caption.clone().unwrap();
    let origin = Origin {
        source_name: Some("IMG_0001.CR3".into()),
        edit: Some(edit.to_json()),
        said: said.clone(),
        ..Default::default()
    };
    let escaped = caption
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    for (policy, format, from) in [Metadata::All, Metadata::NoEdit]
        .into_iter()
        .flat_map(|p| Format::ALL.map(|f| (p, f)))
        .flat_map(|(p, f)| [(p, f, true), (p, f, false)])
    {
        let settings = Settings {
            metadata: policy,
            format,
            rights: Rights::new("Jo Doe", ""),
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let what = format!("{} {} from source {from}", policy.name(), format.name());
        let path = dir.join(format!("w-{}-{from}.{}", policy.name(), format.extension()));
        let source = from.then_some(&metadata);
        write(&rendered, &settings, &path, source, &origin).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        for word in [
            "<dc:title>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">Fish &amp; &lt;chips&gt; \"to go\"</rdf:li>",
            &format!(
                "<dc:description>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{escaped}</rdf:li>"
            ),
            "<dc:subject>\n    <rdf:Bag>\n     <rdf:li>harbor &amp; &lt;quay&gt;</rdf:li>\n     <rdf:li>港の夕暮れ</rdf:li>\n    </rdf:Bag>",
            "<photoshop:City>Bergen</photoshop:City>",
            "<photoshop:State>Vestland</photoshop:State>",
            "<photoshop:Country>Norge \"NO\"</photoshop:Country>",
            "<Iptc4xmpCore:Location>Bryggen &amp; quay</Iptc4xmpCore:Location>",
            "xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"",
            "xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"",
            "<rdf:li>Jo Doe</rdf:li>",
            "<xmp:Rating>4</xmp:Rating>",
            "<xmp:Label>Purple</xmp:Label>",
            // The EXIF's `ImageDescription`, as written.
            &caption,
        ] {
            assert!(carries(&bytes, word), "{what}: {word}");
        }
        let back = greycard_core::picture::decode_picture_path(&path)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(
            back.metadata.exif.artist.as_deref(),
            Some("Jo Doe"),
            "{what}"
        );
    }
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_jpeg_under_none_carries_no_author_or_copyright() {
    none_carries_no_rights(Format::Jpeg);
}

#[test]
fn a_png_under_none_carries_no_author_or_copyright() {
    none_carries_no_rights(Format::Png);
}

#[test]
fn a_tiff_under_none_carries_no_author_or_copyright() {
    none_carries_no_rights(Format::Tiff);
}

#[test]
fn a_webp_under_none_carries_no_author_or_copyright() {
    none_carries_no_rights(Format::WebP);
}

/// A WebP is lossless: every 8-bit value comes back as written,
/// beside the space's profile, the camera's EXIF, and the export's
/// XMP, whatever the space.
#[test]
fn a_webp_reads_back_exact_with_its_profile_and_metadata() {
    let (w, h) = (37u32, 23u32);
    let pixels: Vec<u8> = (0..w * h * 3)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let rendered = Rendered {
        width: w,
        height: h,
        pixels: Pixels::Eight(pixels.clone()),
        picture: None,
    };
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let origin = Origin {
        source_name: Some("IMG_0001.CR3".into()),
        edit: None,
        ..Default::default()
    };
    let dir = scratch("webp");
    let carries = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    for space in Space::ALL {
        let settings = Settings {
            format: Format::WebP,
            space: space.into(),
            ..Settings::default()
        };
        let path = dir.join(format!("{}.webp", space.name()));
        write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
        let mut decoder = image::ImageReader::open(&path)
            .unwrap()
            .into_decoder()
            .unwrap();
        let icc = image::ImageDecoder::icc_profile(&mut decoder).unwrap();
        assert_eq!(icc, Some(space.icc().unwrap()), "{}", space.name());
        let exif = image::ImageDecoder::exif_metadata(&mut decoder)
            .unwrap()
            .expect("EXIF");
        assert!(carries(&exif, b"EOS R6m2") && carries(&exif, SOFTWARE.as_bytes()));
        let xmp = image::ImageDecoder::xmp_metadata(&mut decoder)
            .unwrap()
            .expect("XMP");
        assert!(carries(&xmp, settings.describe().as_bytes()));
        let back = image::open(&path).unwrap().into_rgb8();
        assert_eq!(back.dimensions(), (w, h));
        assert!(back.into_raw() == pixels, "{}", space.name());
    }

    // `FocalLengthIn35mmFormat` from `Origin` rides into the exported JPEG.
    let jpeg_path = dir.join("focal35.jpg");
    let focal_origin = Origin {
        focal_length_35mm: Some(70),
        ..origin.clone()
    };
    let jpeg_settings = Settings {
        format: Format::Jpeg,
        ..Settings::default()
    };
    write(
        &rendered,
        &jpeg_settings,
        &jpeg_path,
        Some(&metadata),
        &focal_origin,
    )
    .unwrap();
    let mut decoder = image::ImageReader::open(&jpeg_path)
        .unwrap()
        .into_decoder()
        .unwrap();
    let exif = image::ImageDecoder::exif_metadata(&mut decoder)
        .unwrap()
        .expect("EXIF");
    use ::rawler::formats::tiff::reader::TiffReader;
    let tiff =
        ::rawler::formats::tiff::GenericTiffReader::new_with_buffer(&exif, 0, 0, None).unwrap();
    let exif_ifd = tiff
        .root_ifd()
        .get_sub_ifd(::rawler::tags::TiffCommonTag::ExifIFDPointer)
        .unwrap();
    assert_eq!(
        exif_ifd
            .get_entry(::rawler::tags::ExifTag::FocalLengthIn35mmFormat)
            .unwrap()
            .force_u16(0),
        70
    );
    // Without a source, nothing but the profile; without the
    // profile, nothing at all.
    let bare = Settings {
        format: Format::WebP,
        embed_profile: false,
        ..Settings::default()
    };
    let path = dir.join("bare.webp");
    write(&rendered, &bare, &path, None, &origin).unwrap();
    let mut decoder = image::ImageReader::open(&path)
        .unwrap()
        .into_decoder()
        .unwrap();
    assert_eq!(
        image::ImageDecoder::icc_profile(&mut decoder).unwrap(),
        None
    );
    assert_eq!(
        image::ImageDecoder::exif_metadata(&mut decoder).unwrap(),
        None
    );
    assert_eq!(
        image::ImageDecoder::xmp_metadata(&mut decoder).unwrap(),
        None
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A side longer than WebP can hold is refused in the encoder's
/// words, and no file is left; the longest one that fits is written.
#[test]
fn a_webp_too_long_a_side_is_refused_and_writes_nothing() {
    let dir = scratch("webp-limit");
    let settings = Settings {
        format: Format::WebP,
        ..Settings::default()
    };
    let line = |w: u32, h: u32| Rendered {
        width: w,
        height: h,
        pixels: Pixels::Eight(vec![128; (w * h * 3) as usize]),
        picture: None,
    };
    for (w, h) in [(WEBP_MAX_SIDE + 1, 1), (1, WEBP_MAX_SIDE + 1)] {
        let path = dir.join(format!("{w}x{h}.webp"));
        let err = write(&line(w, h), &settings, &path, None, &Origin::default()).unwrap_err();
        assert_eq!(format!("{err:#}"), "Invalid dimensions");
        assert!(!path.exists());
    }
    let path = dir.join("fits.webp");
    write(
        &line(WEBP_MAX_SIDE, 1),
        &settings,
        &path,
        None,
        &Origin::default(),
    )
    .unwrap();
    let back = image::open(&path).unwrap();
    assert_eq!((back.width(), back.height()), (WEBP_MAX_SIDE, 1));
    crate::testing::remove_dir_retry(&dir);
}
