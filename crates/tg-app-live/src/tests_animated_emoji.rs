//! The stickers of single emoji (`Stickers::EmojiPack`): the set is asked for once, a file only
//! for an emoji that stands alone in a message.

use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};
use tg_ui::animated_emoji::animated_emoji;

use super::tests_reply_targets::{PEER_ID, build_live, tl_message, tl_user_peer, wait_until};

const LOTTIE: &str = r#"{"v":"5.5.2","fr":20,"ip":0,"op":10,"w":64,"h":64,"layers":[]}"#;

fn document(id: i64) -> tl_enums::Document {
    tl_enums::Document::Document(tl_types::Document {
        id,
        access_hash: id * 13 + 5,
        file_reference: vec![9, 8, 7],
        date: 1_750_000_000,
        mime_type: "application/x-tgsticker".to_owned(),
        size: 0,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes: Vec::new(),
    })
}

fn set() -> tl_enums::messages::StickerSet {
    let pack = |emoticon: &str, documents: Vec<i64>| {
        tl_enums::StickerPack::StickerPack(tl_types::StickerPack {
            emoticon: emoticon.to_owned(),
            documents,
        })
    };
    tl_enums::messages::StickerSet::StickerSet(tl_types::messages::StickerSet {
        set: tl_enums::StickerSet::StickerSet(tl_types::StickerSet {
            archived: false,
            official: true,
            masks: false,
            emojis: false,
            text_color: false,
            channel_emoji_status: false,
            creator: false,
            installed_date: None,
            id: 1,
            access_hash: 2,
            title: "AnimatedEmojies".to_owned(),
            short_name: "AnimatedEmojies".to_owned(),
            thumbs: None,
            thumb_dc_id: None,
            thumb_version: None,
            thumb_document_id: None,
            count: 3,
            hash: 0,
        }),
        packs: vec![
            pack("🦩", vec![610_001, 610_002]),
            pack("🦥", vec![610_003]),
            pack("👋", vec![610_002]),
        ],
        keywords: Vec::new(),
        documents: vec![document(610_001), document(610_002), document(610_003)],
    })
}

#[test]
fn the_sticker_of_an_emoji_is_loaded_when_it_stands_alone() {
    let peer = tl_user_peer(PEER_ID);
    let (rpc, live) = build_live(
        DataPeerId::from_user(DataUserId(PEER_ID as u64)),
        vec![
            tl_message(700, peer.clone(), PEER_ID, "🦩", None),
            tl_message(701, peer.clone(), PEER_ID, "🦩", None),
            tl_message(702, peer.clone(), PEER_ID, "a 🦥 in words", None),
            // Only the yellow one has a sticker.
            tl_message(704, peer.clone(), PEER_ID, "👋🏽", None),
            // The server has none for this one.
            tl_message(703, peer, PEER_ID, "🪫", None),
        ],
    );
    rpc.set_handler(|ctor, _| {
        if ctor == tl_fns::messages::GetStickerSet::CONSTRUCTOR_ID {
            return Some(set().to_bytes());
        }
        (ctor == tl_fns::upload::GetFile::CONSTRUCTOR_ID).then(|| {
            tl_enums::upload::File::File(tl_types::upload::File {
                r#type: tl_enums::storage::FileType::FileUnknown,
                mtime: 0,
                bytes: LOTTIE.as_bytes().to_vec(),
            })
            .to_bytes()
        })
    });
    let open = || {
        let user = PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0);
        crate::window_waits::in_background(|| {
            live.load_slice_around(user, MsgId::SHOW_AT_END, 50, 0)
        })
    };
    open();
    assert!(wait_until(|| animated_emoji("🦩").is_some()));
    let sticker = animated_emoji("🦩").expect("loaded");
    assert_eq!((sticker.id, &*sticker.json), (610_001, LOTTIE));
    assert_eq!(animated_emoji("🦥"), None);
    assert!(wait_until(|| animated_emoji("👋🏽").is_some()));
    let toned = animated_emoji("👋🏽").expect("loaded");
    assert_eq!((toned.id, toned.tone), (610_002, 3));

    open();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let sets = rpc.calls::<tl_fns::messages::GetStickerSet>();
    let animated = |r: &&tl_fns::messages::GetStickerSet| {
        matches!(r.stickerset, tl_enums::InputStickerSet::AnimatedEmoji)
    };
    assert_eq!(sets.iter().filter(animated).count(), 1, "one set");
    assert_eq!(
        rpc.calls::<tl_fns::upload::GetFile>().len(),
        2,
        "a file each"
    );
}

/// `GifSectionsValue`: the categories of the GIFs are the emoji the server names, as far as the
/// set of animated emoji has a sticker for them.
#[test]
fn the_gif_categories_are_the_emoji_of_the_config_that_have_a_sticker() {
    use tg_api::AppConfigValue;
    use tg_app_core::chat_helpers::backend::ChatHelpersBackend;

    let (rpc, live) = build_live(
        DataPeerId::from_user(DataUserId(PEER_ID as u64)),
        vec![tl_message(
            710,
            tl_user_peer(PEER_ID),
            PEER_ID,
            "words",
            None,
        )],
    );
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::messages::GetStickerSet::CONSTRUCTOR_ID).then(|| set().to_bytes())
    });
    let texts = |live: &crate::session::LiveSession| -> Vec<String> {
        let list = live.gif_categories();
        assert_eq!(list[0].id, "recent", "the saved ones come first");
        list.into_iter().skip(1).map(|c| c.query).collect()
    };
    // None of the usual ones is in this set.
    assert!(texts(&live).is_empty());
    let named = ["🦥", "🪫", "👋"].map(|emoji| AppConfigValue::String(emoji.to_owned()));
    if let Ok(mut cache) = live.cache.lock() {
        let list = AppConfigValue::Array(named.to_vec());
        cache
            .app_config
            .insert("gif_search_emojies".to_owned(), list);
    }
    assert!(wait_until(|| texts(&live) == ["🦥", "👋"]));
}
