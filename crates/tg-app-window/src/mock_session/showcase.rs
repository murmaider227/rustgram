//! The showcase session: the chats of an invented person, for the pictures on the repository page
//! (`window/screenshots.rs` says how to make them).
//!
//! It is the demo session ([`MockSession`]) with other people, other chats and real photos. The
//! photos are the CC0 files of `assets/showcase/photos`, read from disk when a picture is made.
//! The whole module exists in test builds only, so neither it nor a photo is in the program.
//!
//! Every person, chat and text is made up. Rules for changes: no real people, brands, phone
//! numbers or links; nobody's recognisable face as a profile picture; times, unread counts and
//! check marks agree between the chat list and the chat.

use std::path::{Path, PathBuf};

use tg_app_info::info::backend::SharedMediaThumb;
use tg_app_media::media::backend::MediaItemKind;
use tg_ui::userpic_images::{UserpicImage, UserpicImageSource};

use super::*;

/// The account's owner.
pub(crate) const ME: PeerId = session_peers::SELF;
/// The hiking group (`main`, `media_viewer`, `settings`).
pub(crate) const HIKERS: PeerId = PeerId::from_chat(7001);
/// A close friend (`night`).
pub(crate) const NORA: PeerId = PeerId::from_user(7101);
/// The travel channel (`channel`).
pub(crate) const DETOURS: PeerId = PeerId::from_channel(7201);
/// The book club (`panel`).
pub(crate) const READERS: PeerId = PeerId::from_chat(7002);
/// A friend who calls (`call`).
pub(crate) const INES: PeerId = PeerId::from_user(7102);

const LEO: PeerId = PeerId::from_user(7103);
const THEO: PeerId = PeerId::from_user(7104);
const MAYA: PeerId = PeerId::from_user(7105);
const DAD: PeerId = PeerId::from_user(7106);
const JUNE: PeerId = PeerId::from_user(7107);
const MUM: PeerId = PeerId::from_user(7108);
const KIT: PeerId = PeerId::from_user(7109);
const FAMILY: PeerId = PeerId::from_chat(7003);
const WALKERS: PeerId = PeerId::from_chat(7004);
const NIGHT_SKY: PeerId = PeerId::from_channel(7202);
const DOUGH_BOT: PeerId = PeerId::from_user(7301);

/// The photo of the album in the hiking group that the viewer shows.
pub(crate) const HIKERS_VIEWER_MSG: MsgId = MsgId(1101);

/// The day of the pictures: Sunday, 22 November 2026 ([`SESSION_NOW`]).
const TODAY: u8 = 22;

/// A photo file and its pixel size.
type Photo = (&'static str, i32, i32);
const ALPS: Photo = ("alps_autumn.jpg", 1024, 683);
const TRAIL: Photo = ("group_trail.jpg", 1024, 683);
const MEADOW: Photo = ("tents_meadow.jpg", 1024, 576);
const REST: Photo = ("mountains_rest.jpg", 1024, 681);
const TENT_ORANGE: Photo = ("tent_orange.jpg", 1024, 683);
const RIVER: Photo = ("river_dusk.jpg", 1280, 857);
const AURORA: Photo = ("aurora_green.jpg", 1280, 853);
const OLD_TOWN: Photo = ("old_town_night.jpg", 1280, 905);
const CITY: Photo = ("city_dusk.jpg", 1280, 832);
const WINTER_LAKE: Photo = ("alpine_lake_winter.jpg", 1024, 768);
const ROAD: Photo = ("mountain_road.jpg", 1024, 656);
const SUNSET: Photo = ("hiker_sunset.jpg", 1024, 745);
const TENT_VIEW: Photo = ("tent_view_lake.jpg", 853, 1280);
const BALLOONS: Photo = ("balloons_dawn.jpg", 1280, 960);
const PLANT: Photo = ("hanging_plant.jpg", 798, 1280);
const LAZY_DOG: Photo = ("spaniel_grass.jpg", 1024, 683);

/// Profile pictures: peer, file and the square cut out of it (centre x, centre y, side).
const USERPICS: [(PeerId, &str, [u32; 3]); 17] = [
    (ME, "spaniel_sunset.jpg", [700, 215, 400]),
    (HIKERS, "mountain_goat.jpg", [372, 132, 228]),
    (NORA, "cat_a.jpg", [600, 354, 700]),
    (INES, "cat_b.jpg", [625, 290, 440]),
    (LEO, "tent_orange.jpg", [440, 440, 480]),
    (THEO, "tent_night.jpg", [600, 440, 390]),
    (MAYA, "hoya_pot.jpg", [390, 790, 660]),
    (DAD, "spaniel_grass.jpg", [690, 400, 480]),
    (JUNE, "golden_puppy.jpg", [560, 330, 480]),
    (MUM, "hoya_pot.jpg", [390, 790, 660]),
    (KIT, "white_puppy.jpg", [580, 250, 460]),
    (FAMILY, "hanging_plant.jpg", [400, 660, 780]),
    (WALKERS, "dog_licking.jpg", [455, 385, 580]),
    (READERS, "cat_c.jpg", [270, 390, 400]),
    (DETOURS, "balloons_dawn.jpg", [890, 560, 640]),
    (NIGHT_SKY, "galaxy_spiral.jpg", [610, 640, 1100]),
    (DOUGH_BOT, "buns_box.jpg", [560, 360, 660]),
];

fn photos_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/showcase/photos")
}

fn read_photo(file: &str) -> Vec<u8> {
    let path = photos_dir().join(file);
    std::fs::read(&path).unwrap_or_else(|e| panic!("showcase photo {}: {e}", path.display()))
}

/// The tiny preview the chat list shows before the text of a photo message.
fn tiny_thumb(file: &str) -> Vec<u8> {
    let photo = image::load_from_memory(&read_photo(file))
        .unwrap_or_else(|e| panic!("showcase photo {file}: {e}"));
    let small = photo.resize(40, 40, image::imageops::FilterType::Lanczos3);
    tg_media::image::inline::encode_stripped_thumb(&small.to_rgba8())
}

/// Unix time of `day` November 2026, `hour`:`minute` on the local clock, so that a bubble and
/// the chat list show the same time in every time zone.
fn at(day: u8, hour: u8, minute: u8) -> i32 {
    let as_utc = LocalDateTime::new(2026, 11, day, hour, minute, 0).to_local_epoch_secs();
    let shift = LocalDateTime::from_unix_local(as_utc).to_local_epoch_secs() - as_utc;
    i32::try_from(as_utc - shift).expect("November 2026 fits a TimeId")
}

fn name_of(peer: PeerId) -> &'static str {
    match peer {
        ME => "Robin Hale",
        NORA => "Nora Lindqvist",
        INES => "Ines Duarte",
        LEO => "Leo Marsh",
        THEO => "Theo Brandt",
        MAYA => "Maya Osei",
        DAD => "Dad",
        JUNE => "Grandma June",
        MUM => "Mum",
        KIT => "Kit",
        _ => "",
    }
}

fn message(id: i32, from: PeerId, date_unix: i32, text: &str) -> HistoryMessage {
    HistoryMessage {
        id: MsgId(id),
        // Set by `Showcase::chat`.
        peer_id: PeerId(0),
        from_id: from,
        sender_name: name_of(from).to_owned(),
        date_unix,
        outgoing: from == ME,
        is_post: false,
        text: TextWithEntities::simple(text),
        media: None,
        service: None,
        reply: None,
        forward: None,
        reactions: Vec::new(),
        views: None,
        edited: false,
        is_read: true,
        is_sending: false,
        is_pinned: false,
        extra: MessageExtra::default(),
    }
}

/// Short forms for the parts a message can have.
trait Build: Sized {
    fn media(self, media: HistoryMedia) -> Self;
    fn photo(self, photo: Photo) -> Self;
    fn reactions(self, list: &[(&str, u32, bool)]) -> Self;
    fn reply_to(self, target: &HistoryMessage, preview: &str) -> Self;
    fn bold(self, part: &str) -> Self;
}

impl Build for HistoryMessage {
    fn media(mut self, media: HistoryMedia) -> Self {
        self.media = Some(media);
        self
    }

    fn photo(self, (file, width, height): Photo) -> Self {
        self.media(HistoryMedia::Photo(PhotoAttachment {
            width,
            height,
            stripped_thumb: Some(tiny_thumb(file)),
            fallback_rgb: ([0x55, 0x66, 0x77], [0x22, 0x2A, 0x33]),
            file_name: file.to_owned(),
            size_bytes: 240_000,
        }))
    }

    fn reactions(mut self, list: &[(&str, u32, bool)]) -> Self {
        self.reactions = list
            .iter()
            .map(|&(emoji, count, chosen)| ReactionCounter {
                emoji: emoji.to_owned(),
                count,
                chosen,
            })
            .collect();
        self
    }

    fn reply_to(mut self, target: &HistoryMessage, preview: &str) -> Self {
        self.reply = Some(ReplyHeader {
            reply_to_msg_id: target.id,
            author_name: target.sender_name.clone(),
            author_color_id: target.from_id.bare(),
            author_accent: None,
            preview_text: preview.to_owned(),
            preview_thumb_rgb: None,
            preview_thumb: None,
            preview_colored_len: 0,
            preview_spoilers: Vec::new(),
            preview_italic: false,
            quote_text: None,
        });
        self
    }

    fn bold(mut self, part: &str) -> Self {
        self.text = rich_text_with_entities(&self.text.text, &[(part, EntityType::Bold)]);
        self
    }
}

fn album(first_id: i32, photos: &[Photo]) -> HistoryMedia {
    HistoryMedia::Album(
        (first_id..)
            .zip(photos)
            .map(|(id, &(file, width, height))| AlbumItem {
                msg_id: MsgId(id),
                width,
                height,
                stripped_thumb: None,
                fallback_rgb: ([0x55, 0x66, 0x77], [0x22, 0x2A, 0x33]),
                video_duration_secs: None,
                is_gif: false,
                label: file.to_owned(),
            })
            .collect(),
    )
}

/// A voice message whose bars look like speech: words of uneven loudness with pauses.
fn voice(duration_secs: u32, seed: u32, is_unread: bool) -> HistoryMedia {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) % 100
    };
    let mut bars = Vec::with_capacity(100);
    while bars.len() < 100 {
        let word = 3 + next() % 8;
        // Some words are loud, most are not.
        let loud = if next() % 3 == 0 { 40 } else { 9 + next() % 14 };
        for i in 0..word {
            let edge = (i.min(word - 1 - i) + 2).min(3);
            let bar = loud * edge * (40 + next() % 61) / 300;
            bars.push(u8::try_from(bar.clamp(2, 31)).unwrap_or(31));
        }
        bars.extend(std::iter::repeat_n(1, 1 + (next() % 6) as usize));
    }
    bars.truncate(100);
    HistoryMedia::Voice(VoiceAttachment {
        duration_secs,
        waveform_5bit: tg_media::audio::waveform_encode_5bit(&bars),
        size_bytes: u64::from(duration_secs) * 4_000,
        is_unread,
        transcription: None,
    })
}

fn poll(question: &str, options: &[(&str, u32, bool)]) -> HistoryMedia {
    HistoryMedia::Poll(PollAttachment {
        question: question.to_owned(),
        is_quiz: false,
        is_anonymous: true,
        multiple_choice: false,
        closed: false,
        options: options
            .iter()
            .map(|&(text, votes, chosen)| PollOption {
                text: text.to_owned(),
                votes,
                chosen,
                correct: false,
            })
            .collect(),
        total_voters: options.iter().map(|o| o.1).sum(),
        explanation: None,
        sending: Vec::new(),
        ..Default::default()
    })
}

/// A chat list entry without anything special; the callers change single fields.
fn peer(id: PeerId, kind: InfoPeerKind, title: &str, status: &str, color_index: u8) -> PeerRecord {
    PeerRecord {
        id,
        kind,
        title: title.to_owned(),
        status: status.to_owned(),
        is_online: status == "online",
        verified: false,
        premium: false,
        color_index,
        avatar_rgb: avatar_rgb_for_index(color_index),
        initials: initials_for(title),
        phone: None,
        usernames: Vec::new(),
        bio: String::new(),
        birthday: None,
        invite_link: None,
        muted: false,
        pinned: false,
        archived: false,
        unread_count: 0,
        unread_mark: false,
        unread_mentions: 0,
        is_contact: kind == InfoPeerKind::User,
        is_blocked: false,
        can_send: kind != InfoPeerKind::Channel,
        can_edit: false,
        can_add_members: false,
        can_manage_admins: false,
        can_manage_permissions: false,
        is_public: false,
        no_forwards: false,
        is_forum: false,
        members_count: 0,
        online_count: 0,
        admins_count: 0,
        default_banned_rights: ChatBannedRights::empty(),
        slowmode_seconds: 0,
        auto_delete_ttl_seconds: 0,
        linked_discussion_peer: None,
        bot_commands_count: 0,
        bot_reads_all_messages: false,
        has_mini_app: false,
        folders: Vec::new(),
        contact_status: None,
        typing: None,
        last_message_time: SESSION_NOW,
    }
}

/// The chats under construction.
#[derive(Default)]
struct Showcase {
    peers: Vec<PeerRecord>,
    histories: HashMap<PeerId, Vec<HistoryMessage>>,
    photos: HashMap<MediaItemId, Arc<[u8]>>,
    msg_media_map: HashMap<(PeerId, MsgId), MediaItemId>,
    media_items: Vec<ViewerMediaItem>,
}

impl Showcase {
    /// Adds a chat. Its row in the chat list shows the time of the last message.
    fn chat(&mut self, mut record: PeerRecord, mut messages: Vec<HistoryMessage>) {
        for msg in &mut messages {
            msg.peer_id = record.id;
            if record.kind == InfoPeerKind::Channel {
                msg.from_id = record.id;
                msg.sender_name.clone_from(&record.title);
                msg.is_post = true;
            }
            if record.kind == InfoPeerKind::Bot && !msg.outgoing {
                msg.sender_name.clone_from(&record.title);
            }
            match &msg.media {
                Some(HistoryMedia::Photo(p)) => {
                    let photo = (p.file_name.clone(), p.width, p.height);
                    self.viewer_item(msg, msg.id, photo, None);
                }
                Some(HistoryMedia::Album(items)) => {
                    for item in items {
                        let photo = (item.label.clone(), item.width, item.height);
                        self.viewer_item(msg, item.msg_id, photo, Some(i64::from(msg.id.0)));
                    }
                }
                _ => {}
            }
        }
        if let Some(last) = messages.last() {
            record.last_message_time = LocalDateTime::from_unix_local(last.date_unix.into());
        }
        self.histories.insert(record.id, messages);
        self.peers.push(record);
    }

    fn viewer_item(
        &mut self,
        msg: &HistoryMessage,
        msg_id: MsgId,
        (file, width, height): (String, i32, i32),
        grouped_id: Option<i64>,
    ) {
        let bytes: Arc<[u8]> = read_photo(&file).into();
        let id = MediaItemId(880_000 + self.media_items.len() as u64);
        let time = LocalDateTime::from_unix_local(msg.date_unix.into());
        self.msg_media_map.insert((msg.peer_id, msg_id), id);
        self.media_items.push(ViewerMediaItem {
            id,
            peer_id: msg.peer_id.0,
            msg_id: msg_id.0,
            kind: MediaItemKind::Photo,
            width: width.unsigned_abs(),
            height: height.unsigned_abs(),
            duration_ms: 0,
            file_size: bytes.len() as u64,
            file_name: file,
            mime_type: "image/jpeg".to_owned(),
            sender_name: msg.sender_name.clone(),
            date_text: format!("today at {:02}:{:02}", time.hour, time.minute),
            caption: msg.text.clone(),
            rotation_degrees: 0,
            has_alpha: false,
            allows_forward: true,
            allows_delete: true,
            allows_save: true,
            local_path: None,
            attached_stickers_media: None,
            grouped_id,
        });
        self.photos.insert(id, bytes);
    }

    fn hikers(&mut self) {
        let album_msg = message(
            110,
            LEO,
            at(TODAY, 13, 48),
            "Yesterday in four pictures. My knees voted against it, the rest of me had a great time 🏔️",
        )
        .media(album(1101, &[ALPS, TRAIL, MEADOW, REST]))
        .reactions(&[("❤️", 7, true), ("🔥", 4, false), ("😂", 2, false)]);
        let story = message(111, INES, at(TODAY, 13, 57), "").media(voice(23, 11, false));
        let goat = message(
            112,
            ME,
            at(TODAY, 14, 5),
            "The goat followed us for two kilometres and left with half my sandwich 🐐",
        )
        .reply_to(&story, "Voice message")
        .reactions(&[("😂", 6, false)]);
        let next = message(
            113,
            THEO,
            at(TODAY, 14, 21),
            "He earned it. Next Sunday, ridge or lake? I'm bringing the stove either way ☕",
        );
        self.chat(
            PeerRecord {
                pinned: true,
                members_count: 17,
                online_count: 5,
                ..peer(
                    HIKERS,
                    InfoPeerKind::Group,
                    "Sunday Summits",
                    "17 members, 5 online",
                    1,
                )
            },
            vec![album_msg, story, goat, next],
        );
    }

    fn nora(&mut self) {
        let river = message(
            210,
            ME,
            at(TODAY, 13, 58),
            "Found it! Our last night up north ✨",
        )
        .photo(RIVER)
        .reactions(&[("❤️", 1, false)]);
        let teeth = message(
            211,
            NORA,
            at(TODAY, 14, 2),
            "I can still hear that river. And your teeth chattering 🥶",
        );
        let witness = message(
            212,
            ME,
            at(TODAY, 14, 3),
            "I was perfectly warm. I have a witness",
        );
        let cat = message(
            213,
            NORA,
            at(TODAY, 14, 6),
            "Your witness is a cat and he was asleep",
        )
        .reply_to(&witness, "I was perfectly warm. I have a witness")
        .reactions(&[("😂", 1, true)]);
        let statement = message(214, NORA, at(TODAY, 14, 9), "").media(voice(14, 29, false));
        let miso = message(
            215,
            NORA,
            at(TODAY, 14, 10),
            "That was his statement. He also says you owe him a treat 😼",
        );
        let deal = message(
            216,
            ME,
            at(TODAY, 14, 12),
            "Tell him I'll pay on Friday. In tuna 🐟",
        );
        self.chat(
            peer(NORA, InfoPeerKind::User, name_of(NORA), "online", 3),
            vec![river, teeth, witness, cat, statement, miso, deal],
        );
    }

    fn detours(&mut self) {
        let older: [(Photo, u8, &str); 8] = [
            (
                TENT_ORANGE,
                4,
                "Our house for the week. Good light, thin walls.",
            ),
            (OLD_TOWN, 13, "The square after the last café closed."),
            (
                BALLOONS,
                14,
                "Six in the morning, already loud and very happy.",
            ),
            (ROAD, 15, "Forty kilometres without a single bend."),
            (CITY, 16, "One tower, one good coat, no plan."),
            (
                WINTER_LAKE,
                17,
                "The lake that keeps its colour all winter.",
            ),
            (TENT_VIEW, 18, "Room with a view. No breakfast, though."),
            (SUNSET, 19, "Worth every one of the 1,900 steps."),
        ];
        let mut posts: Vec<HistoryMessage> = (301..)
            .zip(older)
            .map(|(id, (photo, day, text))| {
                let mut post = message(id, DETOURS, at(day, 18, 30), text).photo(photo);
                post.views = Some(41_000 + id.unsigned_abs() * 13);
                post
            })
            .collect();
        let mut packing = message(
            319,
            DETOURS,
            at(21, 18, 30),
            "Packing for the islands\n\
             • Two pairs of gloves, because one pair always goes swimming\n\
             • A headlamp with a red light\n\
             • A chair that folds smaller than you do\n\
             • Soup. More soup than you think\n\
             • Patience: the sky does not read the forecast\n\
             Photos tomorrow, if the clouds cooperate.",
        )
        .bold("Packing for the islands")
        .reactions(&[("👍", 640, false), ("😂", 233, true)]);
        packing.views = Some(44_902);
        packing.extra.replies_count = Some(87);
        posts.push(packing);
        let mut aurora = message(
            320,
            DETOURS,
            at(TODAY, 13, 30),
            "Green hour on the islands\nWe came for the fishing village and stayed on the beach until two \
             in the morning. Bring a thermos, a tripod and somebody who laughs at the cold.",
        )
        .bold("Green hour on the islands")
        .photo(AURORA)
        .reactions(&[("🔥", 1_284, true), ("❤️", 862, false), ("😍", 317, false)]);
        aurora.views = Some(48_211);
        aurora.extra.replies_count = Some(214);
        posts.push(aurora);
        self.chat(
            PeerRecord {
                bio: "Quiet places, slow roads and the weather as it really was. A new photo every evening."
                    .to_owned(),
                members_count: 61_480,
                unread_count: 1,
                ..peer(
                    DETOURS,
                    InfoPeerKind::Channel,
                    "Small Detours",
                    "61,480 subscribers",
                    4,
                )
            },
            posts,
        );
    }

    fn readers(&mut self) {
        let tram = message(
            410,
            MAYA,
            at(TODAY, 12, 31),
            "Missed my tram stop over chapter twelve 📖",
        )
        .reactions(&[("❤️", 3, false), ("😂", 2, true)]);
        let ending = message(
            411,
            JUNE,
            at(TODAY, 12, 36),
            "I guessed the ending on page 40. Ask me anything",
        );
        let noticed = message(
            412,
            ME,
            at(TODAY, 12, 38),
            "Please nobody ask her anything 😄",
        )
        .reply_to(&ending, "I guessed the ending on page 40. Ask me anything");
        let vote = message(413, MAYA, at(TODAY, 12, 45), "").media(poll(
            "What do we read in December?",
            &[
                ("Something with a dragon", 4, false),
                ("Something under 200 pages", 6, true),
                ("The big one we keep postponing", 2, false),
            ],
        ));
        let genre = message(
            414,
            JUNE,
            at(TODAY, 12, 52),
            "“Under 200 pages” is not a genre, dear",
        )
        .reactions(&[("😂", 5, true)]);
        let commute = message(
            415,
            THEO,
            at(TODAY, 12, 58),
            "Is the audiobook cheating? My commute needs to know",
        );
        let verdict = message(
            416,
            MAYA,
            at(TODAY, 13, 4),
            "Only if you fall asleep before the good part",
        )
        .reactions(&[("👍", 4, false)]);
        self.chat(
            PeerRecord {
                members_count: 14,
                online_count: 3,
                ..peer(
                    READERS,
                    InfoPeerKind::Group,
                    "The Slow Readers",
                    "14 members, 3 online",
                    2,
                )
            },
            vec![tram, ending, noticed, vote, genre, commute, verdict],
        );
    }

    fn other_chats(&mut self) {
        let family = [
            (
                KIT,
                13,
                2,
                "Is there still pie or should I stop pretending to hurry?",
            ),
            (
                MUM,
                13,
                40,
                "There is pie. There is also a sink full of dishes 🥧",
            ),
        ];
        self.chat(
            PeerRecord {
                members_count: 5,
                unread_count: 2,
                ..peer(
                    FAMILY,
                    InfoPeerKind::Group,
                    "Family",
                    "5 members, 2 online",
                    6,
                )
            },
            (501..)
                .zip(family)
                .map(|(id, (from, h, m, text))| message(id, from, at(TODAY, h, m), text))
                .collect(),
        );
        self.chat(
            peer(
                THEO,
                InfoPeerKind::User,
                name_of(THEO),
                "last seen recently",
                1,
            ),
            vec![message(
                511,
                THEO,
                at(TODAY, 12, 40),
                "Do we need both stoves?",
            )],
        );
        self.chat(
            PeerRecord {
                bio: "Feeds, folds and bake times for your sourdough.".to_owned(),
                ..peer(DOUGH_BOT, InfoPeerKind::Bot, "Dough Timer", "bot", 1)
            },
            vec![message(
                521,
                DOUGH_BOT,
                at(TODAY, 11, 30),
                "⏰ Second fold! Wet your hands first, future you says thanks",
            )],
        );
        self.chat(
            PeerRecord {
                members_count: 128_300,
                muted: true,
                unread_count: 4,
                ..peer(
                    NIGHT_SKY,
                    InfoPeerKind::Channel,
                    "Night Sky Daily",
                    "128,300 subscribers",
                    5,
                )
            },
            vec![message(
                531,
                NIGHT_SKY,
                at(TODAY, 10, 0),
                "Clear tonight: Jupiter is the bright one, and no, it is not a plane 🔭",
            )],
        );
        self.chat(
            peer(MAYA, InfoPeerKind::User, name_of(MAYA), "online", 0),
            vec![
                message(541, MAYA, at(TODAY, 9, 41), "It lives! Three new leaves 🌱").photo(PLANT),
            ],
        );
        self.chat(
            peer(INES, InfoPeerKind::User, name_of(INES), "online", 5),
            vec![
                message(
                    550,
                    INES,
                    at(21, 17, 58),
                    "Dropped everyone off. The car smells of goat",
                ),
                message(551, ME, at(21, 18, 10), "Home safe. Thanks for driving!"),
            ],
        );
        self.chat(
            peer(
                WALKERS,
                InfoPeerKind::Group,
                "Biscuit's Walkers",
                "6 members",
                3,
            ),
            vec![message(561, KIT, at(21, 17, 20), "Out of service until dinner").photo(LAZY_DOG)],
        );
        self.chat(
            peer(
                DAD,
                InfoPeerKind::User,
                name_of(DAD),
                "last seen yesterday",
                2,
            ),
            vec![message(571, DAD, at(21, 11, 5), "").media(voice(48, 5, false))],
        );
        self.chat(
            peer(
                JUNE,
                InfoPeerKind::User,
                name_of(JUNE),
                "last seen yesterday",
                3,
            ),
            vec![message(
                581,
                JUNE,
                at(20, 19, 12),
                "How do I turn the torch off? It is in my pocket and glowing",
            )],
        );
    }

    fn saved(&mut self, saved_row: PeerRecord) {
        self.chat(
            PeerRecord {
                pinned: true,
                ..saved_row
            },
            vec![message(
                601,
                ME,
                at(TODAY, 8, 20),
                "Packing: thermos, dry socks, second jumper (!)",
            )],
        );
    }
}

fn folder(id: FilterId, title: &str, icon: FolderIcon, included: &[PeerId]) -> SettingsChatFolder {
    SettingsChatFolder {
        id: id.0,
        title: title.to_owned(),
        icon,
        included_peers: included.iter().map(|p| p.0).collect(),
        ..SettingsChatFolder::default()
    }
}

impl SharedSessionHandle {
    /// The photo behind a tile of the shared media grid (`InfoBackend::shared_media_thumb`).
    /// The demo session has none and keeps its coloured tiles.
    pub(super) fn showcase_thumb(&self, peer_id: PeerId, msg_id: MsgId) -> SharedMediaThumb {
        self.state
            .lock()
            .ok()
            .and_then(|st| st.msg_media_map.get(&(peer_id, msg_id)).copied())
            .and_then(|id| self.demo_photos.showcase_photo(id))
            .map_or(SharedMediaThumb::Unavailable, |bytes| {
                SharedMediaThumb::Ready {
                    bytes: bytes.to_vec(),
                }
            })
    }
}

/// The signed-in showcase session.
pub(crate) fn showcase_session() -> MockSession {
    let mut session = MockSession::new(true);
    SettingsBackend::update_name(&mut session, "Robin", "Hale").expect("valid name");
    SettingsBackend::update_username(&mut session, "robin_hale").expect("valid username");
    SettingsBackend::update_bio(&mut session, "Walks slowly, takes pictures.").expect("valid bio");
    SettingsBackend::set_phone_hidden(&mut session, true);

    if let Ok(mut st) = session.handle.state.lock() {
        let st = &mut *st;
        let mut show = Showcase::default();
        let saved_row = st.peer(ME).cloned().expect("the demo has Saved Messages");
        show.saved(PeerRecord {
            phone: None,
            ..saved_row
        });
        show.hikers();
        show.nora();
        show.detours();
        show.readers();
        show.other_chats();

        st.peers = show.peers;
        st.histories = show.histories;
        st.msg_media_map = show.msg_media_map;
        st.media_items = show.media_items;
        session
            .handle
            .demo_photos
            .showcase
            .set(show.photos)
            .expect("a new session has no showcase photos");

        st.pinned_messages.clear();
        st.first_unread.clear();
        st.pinned_dialog_orders =
            HashMap::from([(DialogListQuery::Filter(FilterId::ALL), vec![ME, HIKERS])]);
        st.drafts = HashMap::from([(
            THEO,
            DraftMessage {
                text: "One stove is plenty, I can carry it".to_owned(),
                reply_to: None,
            },
        )]);
        st.members = HashMap::new();
        st.forum_topics = HashMap::new();
        st.topic_messages = HashMap::new();
        st.replies = HashMap::new();
        st.top_peers = vec![NORA, INES, MAYA, THEO, DAD];
        st.recent_search_peers = vec![HIKERS, NORA, DETOURS];
        st.folders = vec![
            folder(
                session_folders::PERSONAL,
                "Friends",
                FolderIcon::Private,
                &[NORA, INES, THEO, MAYA, WALKERS],
            ),
            folder(
                session_folders::WORK,
                "Family",
                FolderIcon::Home,
                &[FAMILY, DAD, JUNE],
            ),
            folder(
                session_folders::CHANNELS,
                "Channels",
                FolderIcon::Channels,
                &[DETOURS, NIGHT_SKY],
            ),
        ];
    }
    session.sync_cached_user();
    session
}

/// The profile pictures of the showcase session.
pub(crate) struct ShowcaseUserpics(HashMap<i64, Arc<UserpicImage>>);

impl ShowcaseUserpics {
    /// `settings_id` is the id the settings know the account's owner by.
    pub(crate) fn load(settings_id: u64) -> Self {
        let mut pictures = Self::pictures();
        if let Some(own) = pictures.get(&ME.0).cloned() {
            pictures.insert(settings_id.cast_signed(), own);
        }
        Self(pictures)
    }

    fn pictures() -> HashMap<i64, Arc<UserpicImage>> {
        (1..)
            .zip(USERPICS)
            .map(|(photo_id, (peer, file, [x, y, side]))| {
                let photo = image::load_from_memory(&read_photo(file))
                    .unwrap_or_else(|e| panic!("showcase photo {file}: {e}"));
                let half = side / 2;
                assert!(
                    x >= half
                        && y >= half
                        && x + half <= photo.width()
                        && y + half <= photo.height(),
                    "the profile picture of {file} leaves the photo"
                );
                let square = photo
                    .crop_imm(x - half, y - half, side, side)
                    .resize_exact(320, 320, image::imageops::FilterType::Lanczos3)
                    .to_rgba8();
                let picture = UserpicImage {
                    photo_id,
                    width: 320,
                    height: 320,
                    rgba: square.into_raw(),
                };
                (peer.0, Arc::new(picture))
            })
            .collect()
    }
}

impl UserpicImageSource for ShowcaseUserpics {
    fn userpic(&self, peer_id: i64) -> Option<Arc<UserpicImage>> {
        self.0.get(&peer_id).cloned()
    }
}

#[test]
fn showcase_chats_agree_with_their_photos_and_pictures() {
    let session = showcase_session();
    let userpics = ShowcaseUserpics::load(SettingsBackend::profile(&session).user_id);
    let now = SESSION_NOW;
    let list = DialogsBackend::dialog_slice(
        &session.handle(),
        DialogListQuery::Filter(FilterId::ALL),
        0,
        100,
    );
    assert!(list.entries.len() >= 13, "the chat list fills the window");
    for row in &list.entries {
        if row.peer_id != ME {
            assert!(
                userpics.userpic(row.peer_id.0).is_some(),
                "{} has no profile picture",
                row.title
            );
        }
        assert!(!row.last_message.is_empty(), "{} is empty", row.title);
        assert!(
            row.last_message_time <= now,
            "{} is in the future",
            row.title
        );
    }
    let st = session.handle.state.lock().expect("state");
    for messages in st.histories.values() {
        assert!(messages.is_sorted_by_key(|m| (m.id, m.date_unix)));
        for msg in messages.iter().filter(|m| !m.outgoing && !m.is_post) {
            assert!(
                !msg.sender_name.is_empty(),
                "message {} has a sender",
                msg.id.0
            );
        }
    }
    for item in &st.media_items {
        let bytes = session
            .handle
            .demo_photos
            .showcase_photo(item.id)
            .expect("photo bytes");
        let photo = image::load_from_memory(&bytes).expect("photo decodes");
        assert_eq!(
            (photo.width(), photo.height()),
            (item.width, item.height),
            "{} has the size the chat lays out",
            item.file_name
        );
    }
}
