//! Boxes that once showed sample content or saved nothing.

use image::{Rgba, RgbaImage};

use crate::boxes::create_peer::CreateGroupBoxState;
use crate::boxes::peer_qr::PeerQrBoxState;
use crate::boxes::photo_crop::PhotoCropBoxState;
use crate::boxes::share::ShareBoxState;
use crate::boxes::{BoxHost, BoxKind};
use crate::info::backend::{InfoBackend, InfoPeerKind, PeerProfile};
use crate::info::colors::InfoColors;
use crate::info::mock::MockBackend;

#[test]
fn a_chosen_picture_becomes_the_photo_of_the_new_group() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("cat.png");
    RgbaImage::from_pixel(800, 640, Rgba([200, 40, 40, 255]))
        .save(&path)
        .expect("write picture");
    let mut crop = PhotoCropBoxState::from_file("Photo", &path).expect("open picture");
    let jpeg = crop.finalize_jpeg().expect("crop");
    let shown = image::load_from_memory(&jpeg).expect("a jpeg").to_rgb8();
    assert_eq!(shown.width(), shown.height());
    let [r, g, b] = shown.get_pixel(shown.width() / 2, shown.height() / 2).0;
    assert!(r > 180 && g < 70 && b < 70, "{r} {g} {b}");

    let mut backend = MockBackend::new();
    let mut group = CreateGroupBoxState::new();
    group.name = "Cats".to_owned();
    group.photo = Some(jpeg.clone());
    let id = group.submit(&mut backend).expect("create");
    assert_eq!(backend.set_photos, vec![(id, jpeg)]);

    std::fs::write(&path, b"not a picture").expect("write");
    assert!(PhotoCropBoxState::from_file("Photo", &path).is_err());
}

fn peer(backend: &MockBackend, find: impl Fn(&PeerProfile) -> bool) -> PeerProfile {
    backend.all_peers().into_iter().find(find).expect("a peer")
}

/// Presses the button `action` of the box `kind` and returns the text put on the clipboard.
fn copied_by(kind: BoxKind, action: &str) -> Option<String> {
    let ctx = egui::Context::default();
    let colors = InfoColors::day();
    let mut host = BoxHost::new();
    host.push_immediate(kind, &colors);
    let id = host.stack.last().expect("the box").id.clone();
    host.handle_layer_event(
        &ctx,
        &id,
        action,
        &mut MockBackend::new(),
        &colors,
        &mut Vec::new(),
        &mut None,
    );
    ctx.output(|out| {
        out.commands.iter().find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
    })
}

#[test]
fn copy_link_puts_the_link_on_the_clipboard() {
    let backend = MockBackend::new();
    let peer = peer(&backend, |p| p.primary_username().is_some());
    let link = format!(
        "https://t.me/{}",
        peer.primary_username().expect("username")
    );
    let qr = BoxKind::PeerQr(PeerQrBoxState::from_profile(&peer));
    assert_eq!(
        copied_by(qr, "copy_qr_link").as_deref(),
        Some(link.as_str())
    );
    let share = BoxKind::Share(ShareBoxState::new(Vec::new(), Some(link.clone())));
    assert_eq!(
        copied_by(share, "copy_link").as_deref(),
        Some(link.as_str())
    );
}

#[test]
fn sharing_a_link_sends_the_link() {
    let link = "https://t.me/example";
    for (comment, sent) in [
        ("", link.to_owned()),
        ("look", format!("{link}\nlook")),
        (
            "https://t.me/example and text",
            "https://t.me/example and text".to_owned(),
        ),
    ] {
        let mut backend = MockBackend::new();
        let target = peer(&backend, |p| p.kind == InfoPeerKind::User).id;
        let mut share = ShareBoxState::new(Vec::new(), Some(link.to_owned()));
        share.selected = vec![target];
        share.comment = comment.to_owned();
        share.submit(&mut backend).expect("share");
        assert_eq!(backend.forward_records.len(), 1);
        assert_eq!(backend.forward_records[0].comment, sent);
    }
}

#[test]
fn the_qr_card_of_another_person_never_shows_your_own_contact_link() {
    let backend = MockBackend::new();
    let mut other = peer(&backend, |p| p.kind == InfoPeerKind::User);
    other.usernames.clear();
    other.invite_link = None;
    let card = PeerQrBoxState::from_profile_with_backend(&other, &backend);
    assert!(!card.is_contact_token && !card.can_export_contact_token);
}

#[test]
fn a_photo_from_a_phone_is_not_set_on_its_side() {
    // The camera wrote the picture turned; EXIF says "turn right to show it" (orientation 6).
    let stored = image::RgbImage::from_fn(800, 640, |x, _| {
        image::Rgb(if x < 400 {
            [220, 20, 20]
        } else {
            [20, 20, 220]
        })
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
        .encode_image(&stored)
        .expect("encode");
    let mut exif = b"\xFF\xE1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
    jpeg.splice(2..2, exif);
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("phone.jpg");
    std::fs::write(&path, &jpeg).expect("write");

    let mut crop = PhotoCropBoxState::from_file("Photo", &path).expect("open picture");
    let shown = crop.finalize_jpeg().expect("crop");
    let shown = image::load_from_memory(&shown).expect("a jpeg").to_rgb8();
    let (x, h) = (shown.width() / 2, shown.height());
    let (top, bottom) = (shown.get_pixel(x, h / 4).0, shown.get_pixel(x, h * 3 / 4).0);
    assert!(top[0] > 150 && bottom[2] > 150, "{top:?} over {bottom:?}");
}

#[test]
fn a_comment_with_a_longer_link_does_not_swallow_the_shared_one() {
    let link = "https://t.me/example";
    let mut backend = MockBackend::new();
    let target = peer(&backend, |p| p.kind == InfoPeerKind::User).id;
    let mut share = ShareBoxState::new(Vec::new(), Some(link.to_owned()));
    share.selected = vec![target];
    share.comment = format!("better than {link}_old");
    share.submit(&mut backend).expect("share");
    let sent = &backend.forward_records[0].comment;
    assert!(sent.starts_with(&format!("{link}\n")), "{sent}");
}

/// A window with only the box `kind`; what is typed goes where the keyboard is.
fn typed_into(kind: BoxKind, text: &str) -> egui_kittest::Harness<'static, (BoxHost, MockBackend)> {
    let mut host = BoxHost::new();
    host.push_immediate(kind, &InfoColors::day());
    let mut harness = egui_kittest::HarnessBuilder::default()
        .with_size(egui::vec2(900.0, 700.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, (host, backend): &mut (BoxHost, MockBackend)| {
                let ctx = ui.ctx().clone();
                let _ = host.show(&ctx, ui.max_rect(), backend, &InfoColors::day());
            },
            (host, MockBackend::new()),
        );
    type_text(&mut harness, text);
    harness
}

fn type_text(harness: &mut egui_kittest::Harness<'static, (BoxHost, MockBackend)>, text: &str) {
    for _ in 0..3 {
        harness.step();
    }
    harness.event(egui::Event::Text(text.to_owned()));
    harness.step();
}

#[test]
fn a_box_with_a_name_opens_with_the_keyboard_in_it() {
    use crate::boxes::add_contact::AddContactBoxState;
    use crate::boxes::contacts::ContactsBoxState;
    use crate::boxes::create_peer::CreateChannelBoxState;

    let group = BoxKind::CreateGroup(CreateGroupBoxState::new());
    let mut harness = typed_into(group, "Hikers");
    {
        let Some(BoxKind::CreateGroup(group)) = harness.state_mut().0.top_kind_mut() else {
            panic!("the box is gone");
        };
        assert_eq!(group.name, "Hikers");
        group.advance_to_members().expect("a name");
    }
    // The next step has its own field.
    type_text(&mut harness, "Mira");
    let Some(BoxKind::CreateGroup(group)) = harness.state().0.top_kind() else {
        panic!("the box is gone");
    };
    assert_eq!(group.member_picker.search_query, "Mira");
    assert_eq!(group.name, "Hikers");

    let channel = BoxKind::CreateChannel(CreateChannelBoxState::new());
    let harness = typed_into(channel, "Trails");
    assert!(matches!(
        harness.state().0.top_kind(),
        Some(BoxKind::CreateChannel(channel)) if channel.name == "Trails"
    ));
    let harness = typed_into(BoxKind::AddContact(AddContactBoxState::new()), "Robin");
    assert!(matches!(
        harness.state().0.top_kind(),
        Some(BoxKind::AddContact(contact)) if contact.first_name == "Robin"
    ));
    let harness = typed_into(BoxKind::Contacts(ContactsBoxState::default()), "Ro");
    assert!(matches!(
        harness.state().0.top_kind(),
        Some(BoxKind::Contacts(contacts)) if contacts.search_query == "Ro"
    ));
}

#[test]
fn a_field_gets_the_keyboard_back_when_the_box_over_it_closes() {
    use crate::boxes::add_contact::AddContactBoxState;
    let group = BoxKind::CreateGroup(CreateGroupBoxState::new());
    let mut harness = typed_into(group, "Hik");
    let over = BoxKind::AddContact(AddContactBoxState::new());
    let colors = InfoColors::day();
    harness.state_mut().0.push_immediate(over, &colors);
    type_text(&mut harness, "Robin");
    harness.state_mut().0.pop_immediate();
    type_text(&mut harness, "ers");
    assert!(matches!(
        harness.state().0.top_kind(),
        Some(BoxKind::CreateGroup(group)) if group.name == "Hikers"
    ));
}
