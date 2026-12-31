//! What a poll of the server becomes in the bubble.

use tg_app_core::history::backend::{HistoryMedia, PollAttachment};
use tg_data::{
    DocumentData, DocumentId, DocumentKind, Message, MessageContent, MessageMedia, MsgId, PeerId,
    PeerUpdateFlags, PhotoData, PhotoId, PhotoSize, PollAnswer, PollData, PollMedia, PollResults,
    Session, TextWithEntities, User, UserId,
};

use crate::convert::{message_to_history_message, page_picture_item};

const PICTURE: u64 = 950;

fn session() -> Session {
    let mut session = Session::new(UserId(100));
    for (id, name) in [(1, "Ivo"), (2, "Lena"), (3, "Tomas"), (4, "Vera")] {
        let mut user = User::new(UserId(id), true);
        user.set_name(name, "", name, "");
        session.upsert_user(user, PeerUpdateFlags::empty());
    }
    session
}

fn message(change: impl FnOnce(&mut PollData)) -> Message {
    let voter = |id| PeerId::from_user(UserId(id));
    let photo = PhotoData {
        id: PhotoId(PICTURE),
        dc_id: 2,
        sizes: vec![PhotoSize {
            kind: "x".to_owned(),
            width: 1280,
            height: 960,
            size: 96_000,
        }],
        ..PhotoData::default()
    };
    let mut poll = PollData {
        question: TextWithEntities::plain("Which day?"),
        answers: vec![PollAnswer {
            text: TextWithEntities::plain("Saturday"),
            option: vec![0],
        }],
        public_voters: true,
        close_date: Some(1_795_400_000),
        hides_results: true,
        results: PollResults {
            // The first one is not known here.
            recent_voters: vec![voter(77), voter(1), voter(2), voter(3), voter(4)],
            ..PollResults::default()
        },
        attached_media: Some(Box::new(PollMedia {
            photo: Some(photo),
            ..PollMedia::default()
        })),
        ..PollData::default()
    };
    change(&mut poll);
    let peer = PeerId::from_user(UserId(1));
    let text = TextWithEntities::plain(String::new());
    let mut message = Message::new_text(peer, MsgId(5), Some(peer), 1_795_340_000, text.clone());
    message.content = MessageContent::Regular {
        text,
        media: MessageMedia::Poll(Box::new(poll)),
    };
    message
}

fn shown(message: &Message) -> PollAttachment {
    match message_to_history_message(&session(), message).media {
        Some(HistoryMedia::Poll(poll)) => poll,
        other => panic!("not a poll: {other:?}"),
    }
}

#[test]
fn the_bubble_gets_the_last_voters_the_end_and_the_picture() {
    let poll = shown(&message(|_| {}));
    let names: Vec<_> = poll.recent_voters.iter().map(|(_, name)| name).collect();
    assert_eq!(names, ["Ivo", "Lena", "Tomas"]);
    assert_eq!(poll.closes_at, Some(1_795_400_000));
    assert!(poll.hides_results);
    let photo = poll.media.as_deref();
    assert!(
        matches!(photo, Some(HistoryMedia::Photo(p)) if (p.width, p.height) == (1280, 960)),
        "{photo:?}"
    );
}

#[test]
fn who_made_the_poll_sees_its_results() {
    assert!(!shown(&message(|poll| poll.creator = true)).hides_results);
}

#[test]
fn the_picture_of_a_poll_opens_alone_in_the_viewer() {
    let mut session = session();
    let message = message(|_| {});
    let item = page_picture_item(&session, &message).expect("the picture");
    assert_eq!(item.id.0, PICTURE);
    let id = message.full_id();
    session.insert_message(message);
    assert_eq!(session.messages_with_media(PICTURE), [id]);
}

/// A song and a place stand above the question too, and the message has their file.
#[test]
fn a_file_and_a_place_stand_above_the_question() {
    let song = DocumentData {
        id: DocumentId(41),
        kind: DocumentKind::Audio,
        file_name: "song.mp3".to_owned(),
        mime_type: "audio/mpeg".to_owned(),
        size: 5,
        ..DocumentData::default()
    };
    let with_song = message(|poll| {
        let above = PollMedia {
            document: Some(song.clone()),
            ..PollMedia::default()
        };
        poll.attached_media = Some(Box::new(above));
    });
    assert_eq!(with_song.file().map(|file| file.id), Some(DocumentId(41)));
    let above = shown(&with_song).media;
    let Some(HistoryMedia::Document(document)) = above.as_deref() else {
        panic!("{above:?}");
    };
    assert_eq!(document.file_name, "song.mp3");

    let place = MessageMedia::Location(tg_data::GeoPoint {
        lat: 50.0,
        lon: 30.0,
        ..Default::default()
    });
    let with_place = message(|poll| {
        poll.attached_media = PollMedia::from_media(&place).map(Box::new);
    });
    let above = shown(&with_place).media;
    assert!(
        matches!(above.as_deref(), Some(HistoryMedia::Location(_))),
        "{above:?}"
    );
}
