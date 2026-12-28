//! Pictures of invoices and gifts: they come in the background, and what did not come is asked for
//! again after a pause that gets longer, never in every frame.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tg_app_core::chat_helpers::backend::StickerMedia;
use tg_app_core::info::backend::SharedMediaThumb;
use tg_app_core::payments::backend::PaymentsBackend;
use tg_app_core::view_work::retry_after;
use tg_chat::DocumentId;
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::LiveSession;
use crate::chat_helpers::{gift_sticker_failed, gift_sticker_media, ingest_gift_sticker_documents};
use crate::tests_money::{Server, post_form, session};
use crate::tests_reply_targets::wait_until;
use crate::window_waits::while_drawing;

type WebFile = tl_fns::upload::GetWebFile;
type File = tl_fns::upload::GetFile;
type GetForm = tl_fns::payments::GetPaymentForm;

const INVOICE: &str = "https://t.me/$shop-link";

fn web_file(bytes: &[u8]) -> tl_enums::upload::WebFile {
    tl_enums::upload::WebFile::WebFile(tl_types::upload::WebFile {
        size: bytes.len() as i32,
        mime_type: "image/png".to_owned(),
        file_type: tl_enums::storage::FileType::FilePng,
        mtime: 0,
        bytes: bytes.to_vec(),
    })
}

/// An invoice for Stars, with a picture or without.
fn load(server: &Server, live: &LiveSession, with_photo: bool) {
    let mut form = post_form(50);
    if let tl_enums::payments::PaymentForm::Stars(form) = &mut form {
        form.photo = with_photo.then(|| {
            tl_enums::WebDocument::WebDocument(tl_types::WebDocument {
                url: "https://shop.example/tea.png".to_owned(),
                access_hash: 77,
                size: 4,
                mime_type: "image/png".to_owned(),
                attributes: Vec::new(),
            })
        });
    }
    server.answers::<GetForm>(&form);
    let (live, handle) = (live.clone(), live.runtime().tokio_handle().clone());
    let loaded = handle.spawn_blocking(move || live.load_checkout_form(INVOICE).map(|_| ()));
    let loaded = handle.block_on(loaded).expect("thread");
    loaded.expect("form");
}

fn frames(live: &LiveSession, count: usize) -> Option<SharedMediaThumb> {
    let mut shown = None;
    for _ in 0..count {
        shown = while_drawing(|| live.invoice_photo(INVOICE));
    }
    shown
}

#[test]
fn an_invoice_has_the_picture_of_its_product() {
    let server = Server::default();
    let live = session(&server);
    load(&server, &live, true);
    server.answers::<WebFile>(&web_file(b"tea!"));
    assert!(matches!(
        frames(&live, 1),
        Some(SharedMediaThumb::Loading { .. })
    ));
    assert!(wait_until(|| matches!(
        frames(&live, 1),
        Some(SharedMediaThumb::Ready { bytes }) if bytes == b"tea!"
    )));
    assert_eq!(server.times::<WebFile>(), 1);
    // The same link without a picture now, and an invoice nobody loaded.
    load(&server, &live, false);
    assert!(frames(&live, 1).is_none());
    assert!(live.invoice_photo("other").is_none());
}

#[test]
fn a_picture_that_did_not_come_is_asked_for_again_after_a_pause() {
    let server = Server::default();
    let live = session(&server);
    load(&server, &live, true);
    frames(&live, 1);
    let gave_up = || {
        matches!(
            live.invoice_photo(INVOICE),
            Some(SharedMediaThumb::Unavailable)
        )
    };
    assert!(wait_until(gave_up));
    let since = Instant::now();
    frames(&live, 200);
    assert_eq!(server.times::<WebFile>(), 1, "not in every frame");
    let drawn = live.bridge_state().generation();
    assert!(
        wait_until(|| live.bridge_state().generation() > drawn),
        "the window is drawn when the next try is due"
    );
    server.answers::<WebFile>(&web_file(b"tea!"));
    assert!(wait_until(|| matches!(
        frames(&live, 1),
        Some(SharedMediaThumb::Ready { .. })
    )));
    assert!(since.elapsed() >= retry_after(1) - Duration::from_millis(500));
    assert_eq!(server.times::<WebFile>(), 2);
}

#[test]
fn the_picture_of_a_gift_that_did_not_load_is_asked_for_again() {
    let server = Server::default();
    let live = session(&server);
    let state = Arc::clone(&live.chat_helpers.state);
    let sticker = tl_types::DocumentAttributeSticker {
        mask: false,
        alt: "🎁".to_owned(),
        stickerset: tl_enums::InputStickerSet::Empty,
        mask_coords: None,
    };
    let document = tl_types::Document {
        id: 901,
        access_hash: 7,
        file_reference: vec![1, 2, 3],
        date: 1_764_000_000,
        mime_type: "application/x-tgsticker".to_owned(),
        size: 8,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes: vec![tl_enums::DocumentAttribute::Sticker(sticker)],
    };
    ingest_gift_sticker_documents(&state, &[tl_enums::Document::Document(document)]);
    let ask = || {
        while_drawing(|| {
            gift_sticker_media(
                &state,
                live.runtime().rpc(),
                live.runtime().tokio_handle(),
                Arc::downgrade(live.bridge_state()),
                DocumentId(901),
            )
        })
    };
    server.refuses::<File>(500, "TIMEOUT");
    let drawn = live.bridge_state().generation();
    assert!(ask().is_none());
    // Other things draw the window too: the download itself has to have ended.
    assert!(wait_until(|| gift_sticker_failed(&state, DocumentId(901))));
    assert!(wait_until(|| live.bridge_state().generation() > drawn));
    let failed = server.times::<File>();
    for _ in 0..200 {
        assert!(ask().is_none());
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(server.times::<File>(), failed, "not in every frame");
    server.answers::<File>(&tl_enums::upload::File::File(tl_types::upload::File {
        r#type: tl_enums::storage::FileType::FileUnknown,
        mtime: 0,
        bytes: vec![0x1f, 0x8b, 8, 0, 1, 2, 3, 4],
    }));
    assert!(wait_until(|| matches!(
        ask(),
        Some(StickerMedia::LottieTgs(_))
    )));
}
