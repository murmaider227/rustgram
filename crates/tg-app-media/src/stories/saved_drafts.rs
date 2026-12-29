//! Story drafts over a restart.
//!
//! Port of `Data::StoryDrafts` (`data/data_story_drafts.cpp`): `index.json` and the photos and
//! videos next to it in `tdata/story_drafts/<user id>/`. The keys are those of Telegram Desktop;
//! what only this composer has (audience, exceptions, areas) is under keys of its own.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tg_data::{FullStoryId, PeerId, TimeId};
use tg_stories::StoryPrivacy;
use tg_text::{TextTag, TextWithEntities};
use tg_tl::enums as tl_enums;
use tg_tl::types as tl_types;
use tg_tl::{Deserializable, Serializable};

use super::compose::UnsentEdit;
use crate::stories::backend::{
    StoryDraft, StoryMediaAreasInput, StoryPrivacyInput, StoryUploadMedia,
};

/// `kLifeSeconds`.
const LIFE_SECS: TimeId = 7 * 86_400;
/// `kMaxDrafts`.
const MAX_DRAFTS: usize = 50;
/// `kMaxIndexSize`.
const MAX_INDEX_SIZE: u64 = 16 * 1024 * 1024;

const AUDIENCE_FILE: &str = "audience.json";
/// Changes of stories that were not saved. Telegram Desktop does not know this file.
const EDITS_FILE: &str = "edits.json";

/// The folder with the story drafts of one account.
#[derive(Debug, Clone)]
pub(super) struct DraftsFolder(PathBuf);

impl DraftsFolder {
    /// The folder of `user` under the working folder.
    pub(super) fn new(working_dir: &Path, user: PeerId) -> Self {
        let user = user.to_user().map_or(0, |user| user.0);
        let drafts = working_dir.join("tdata").join("story_drafts");
        Self(drafts.join(user.to_string()))
    }

    /// The saved drafts. Their photos and videos stay on disk until [`Self::media`].
    pub(super) fn load(&self) -> Vec<StoryDraft> {
        let index = self.0.join("index.json");
        if !std::fs::metadata(&index).is_ok_and(|meta| meta.len() <= MAX_INDEX_SIZE) {
            return Vec::new();
        }
        let bytes = std::fs::read(&index).unwrap_or_default();
        let index: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let drafts = index["drafts"].as_array().into_iter().flatten();
        drafts
            .filter_map(|draft| self.parse(draft))
            .take(MAX_DRAFTS)
            .collect()
    }

    /// Writes the photo or video of a draft.
    pub(super) fn save_media(&self, draft: &StoryDraft) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let Some(media) = &draft.media else {
            return Ok(());
        };
        let (bytes, thumb) = match media {
            StoryUploadMedia::Photo { bytes, .. } => (bytes, None),
            StoryUploadMedia::Video {
                bytes, thumb_bytes, ..
            } => (bytes, thumb_bytes.as_ref()),
        };
        if let Some(thumb) = thumb {
            replace(&self.0.join(thumb_name(draft.id)), thumb)?;
        }
        replace(&self.0.join(media_name(draft.id, media)), bytes)
    }

    /// Reads the photo or video of a draft from [`Self::load`].
    pub(super) fn media(&self, draft: &StoryDraft) -> io::Result<Option<StoryUploadMedia>> {
        let Some(mut media) = draft.media.clone() else {
            return Ok(None);
        };
        let content = std::fs::read(self.0.join(media_name(draft.id, &media)))?;
        match &mut media {
            StoryUploadMedia::Photo { bytes, .. } => *bytes = content,
            StoryUploadMedia::Video {
                bytes, thumb_bytes, ..
            } => {
                *bytes = content;
                *thumb_bytes = std::fs::read(self.0.join(thumb_name(draft.id))).ok();
            }
        }
        Ok(Some(media))
    }

    /// Writes the list.
    pub(super) fn write(&self, drafts: &[StoryDraft]) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let drafts: Vec<Value> = drafts.iter().map(serialize).collect();
        let index = json!({ "drafts": drafts }).to_string();
        replace(&self.0.join("index.json"), index.as_bytes())
    }

    /// The changes of stories that were not saved, by story.
    pub(super) fn load_edits(&self, now: TimeId) -> HashMap<FullStoryId, UnsentEdit> {
        let path = self.0.join(EDITS_FILE);
        if !std::fs::metadata(&path).is_ok_and(|meta| meta.len() <= MAX_INDEX_SIZE) {
            return HashMap::new();
        }
        let bytes = std::fs::read(&path).unwrap_or_default();
        let list: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let list = list["edits"].as_array().into_iter().flatten();
        let edits = list.filter_map(|edit| {
            let story = i32::try_from(edit["story"].as_i64()?).ok()?;
            let (was, now) = (self.parse(&edit["was"])?, self.parse(&edit["now"])?);
            let story = FullStoryId::new(now.peer_id, story);
            let upload = None;
            Some((story, UnsentEdit { was, now, upload }))
        });
        let mut edits: HashMap<_, _> = edits.collect();
        for (_, edit) in edits.extract_if(|_, edit| is_old(&edit.now, now)) {
            self.remove_files(&edit.now);
        }
        edits
    }

    /// Writes the changes that wait.
    pub(super) fn write_edits(&self, edits: &HashMap<FullStoryId, UnsentEdit>) -> io::Result<()> {
        let path = self.0.join(EDITS_FILE);
        if edits.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(&self.0)?;
        let list = edits.iter().map(|(story, edit)| {
            let was = StoryDraft {
                id: edit.now.id,
                ..edit.was.clone()
            };
            json!({ "story": story.story, "was": serialize(&was), "now": serialize(&edit.now) })
        });
        let text = json!({ "edits": list.collect::<Vec<_>>() }).to_string();
        replace(&path, text.as_bytes())
    }

    /// The audience of the last story (`RestoreStoryPrivacy`).
    pub(super) fn load_audience(&self) -> Option<StoryPrivacyInput> {
        let bytes = match std::fs::read(self.0.join(AUDIENCE_FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(_) => Vec::new(),
        };
        let value = serde_json::from_slice(&bytes).ok();
        Some(
            value
                .as_ref()
                .and_then(parse_audience)
                .unwrap_or_else(for_nobody),
        )
    }

    /// Keeps the audience of a story for the next one (`SaveStoryPrivacy`).
    pub(super) fn write_audience(&self, audience: &StoryPrivacyInput) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let mut value = json!({});
        serialize_audience(audience, &mut value);
        replace(&self.0.join(AUDIENCE_FILE), value.to_string().as_bytes())
    }

    /// Removes the files of a draft (`StoryDrafts::removeFiles`).
    pub(super) fn remove_files(&self, draft: &StoryDraft) {
        if let Some(media) = &draft.media {
            let _ = std::fs::remove_file(self.0.join(media_name(draft.id, media)));
            let _ = std::fs::remove_file(self.0.join(thumb_name(draft.id)));
        }
    }

    /// Removes the photo or video that `new` does not use any more.
    pub(super) fn remove_replaced(&self, old: &StoryDraft, new: &StoryDraft) {
        let name = |draft: &StoryDraft| {
            let media = draft.media.as_ref();
            media.map(|media| media_name(draft.id, media))
        };
        if let Some(old) = name(old)
            && name(new).as_ref() != Some(&old)
        {
            let _ = std::fs::remove_file(self.0.join(old));
        }
    }

    /// Removes all of it.
    pub(super) fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }

    fn parse(&self, value: &Value) -> Option<StoryDraft> {
        let id: u64 = value["id"].as_str()?.parse().ok()?;
        if id == 0 {
            return None;
        }
        let int = |key: &str| {
            let number = value[key].as_i64().unwrap_or_default();
            i32::try_from(number).unwrap_or_default()
        };
        let flag = |key: &str| value[key].as_bool().unwrap_or_default();
        let on_disk = value["media"].as_str().unwrap_or_default();
        let media = if on_disk.is_empty() {
            None
        } else {
            let file_name = value["name"].as_str().unwrap_or(on_disk).to_owned();
            let media = if flag("video") {
                StoryUploadMedia::Video {
                    bytes: Vec::new(),
                    file_name,
                    width: int("width"),
                    height: int("height"),
                    duration_secs: value["duration"].as_f64().unwrap_or_default() / 1000.0,
                    has_audio: value["sound"].as_bool().unwrap_or(true),
                    thumb_bytes: None,
                }
            } else {
                StoryUploadMedia::Photo {
                    bytes: Vec::new(),
                    file_name,
                }
            };
            if !self.0.join(media_name(id, &media)).is_file() {
                return None;
            }
            Some(media)
        };
        Some(StoryDraft {
            id,
            peer_id: PeerId::from_raw(value["peer"].as_str()?.parse().ok()?),
            created_at: int("date"),
            media,
            caption: parse_caption(&value["caption"]),
            // A draft of Telegram Desktop has no audience. One that cannot be read is for nobody, and
            // not for everybody.
            privacy: match parse_audience(value) {
                Some(audience) => audience,
                None if value["privacy"].is_null() => StoryPrivacyInput::default(),
                None => for_nobody(),
            },
            period: int("period"),
            pinned: flag("pinned"),
            noforwards: flag("noforwards"),
            areas: parse_areas(&value["areas"]),
        })
    }
}

fn is_old(draft: &StoryDraft, now: TimeId) -> bool {
    draft.created_at != 0 && draft.created_at.saturating_add(LIFE_SECS) < now
}

/// Leaves out the drafts that are too old or too many (`removeExpired`); returns them.
pub(super) fn take_expired(drafts: &mut Vec<StoryDraft>, now: TimeId) -> Vec<StoryDraft> {
    let mut gone = drafts.split_off(drafts.len().min(MAX_DRAFTS));
    gone.extend(drafts.extract_if(.., |draft| is_old(draft, now)));
    gone
}

/// Lets go of the bytes that are on disk now.
pub(super) fn forget_bytes(draft: &mut StoryDraft) {
    match &mut draft.media {
        Some(StoryUploadMedia::Photo { bytes, .. }) => *bytes = Vec::new(),
        Some(StoryUploadMedia::Video {
            bytes, thumb_bytes, ..
        }) => {
            *bytes = Vec::new();
            *thumb_bytes = None;
        }
        None => {}
    }
}

fn thumb_name(id: u64) -> String {
    format!("{id}_thumb.jpg")
}

/// The name of the file is made of the id: nothing of a chosen name but its known ending.
fn media_name(id: u64, media: &StoryUploadMedia) -> String {
    let ext = Path::new(media.file_name()).extension();
    let ext = ext.and_then(|ext| ext.to_str()).unwrap_or_default();
    let ext = ext.to_ascii_lowercase();
    let known: &[&str] = if media.is_video() {
        &["mp4", "mov", "m4v", "webm"]
    } else {
        &["jpg", "jpeg", "png", "webp", "bmp"]
    };
    let ext = known.iter().find(|known| **known == ext);
    format!("{id}.{}", ext.unwrap_or(&known[0]))
}

/// Writes next to the file first, so a stop half way leaves the old one (`ReplaceFile`).
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let written = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

fn serialize(draft: &StoryDraft) -> Value {
    let mut value = json!({
        "id": draft.id.to_string(),
        "date": draft.created_at,
        "peer": draft.peer_id.raw().to_string(),
        "video": false,
        "caption": serialize_caption(&draft.caption),
        "period": draft.period,
        "pinned": draft.pinned,
        "noforwards": draft.noforwards,
        "areas": serialize_areas(&draft.areas),
    });
    serialize_audience(&draft.privacy, &mut value);
    if let Some(media) = &draft.media {
        value["media"] = json!(media_name(draft.id, media));
        value["name"] = json!(media.file_name());
    }
    if let Some(StoryUploadMedia::Video {
        width,
        height,
        duration_secs,
        has_audio,
        ..
    }) = &draft.media
    {
        value["video"] = json!(true);
        value["width"] = json!(width);
        value["height"] = json!(height);
        value["duration"] = json!((duration_secs * 1000.0).round() as i64);
        value["sound"] = json!(has_audio);
    }
    value
}

fn serialize_audience(audience: &StoryPrivacyInput, value: &mut Value) {
    let peers = |list: &[PeerId]| -> Vec<String> {
        list.iter().map(|peer| peer.raw().to_string()).collect()
    };
    value["privacy"] = json!(match audience.privacy {
        StoryPrivacy::Public => "everyone",
        StoryPrivacy::Contacts => "contacts",
        StoryPrivacy::CloseFriends => "close_friends",
        StoryPrivacy::SelectedContacts | StoryPrivacy::Other => "selected",
    });
    value["allow"] = json!(peers(&audience.allow_peers));
    value["disallow"] = json!(peers(&audience.disallow_peers));
}

/// Chosen people, and none of them yet: nobody sees it before they are chosen.
fn for_nobody() -> StoryPrivacyInput {
    StoryPrivacyInput {
        privacy: StoryPrivacy::SelectedContacts,
        ..StoryPrivacyInput::default()
    }
}

/// `None` when it does not say who: nobody is left out of a list in silence.
fn parse_audience(value: &Value) -> Option<StoryPrivacyInput> {
    let peers = |key: &str| -> Option<Vec<PeerId>> {
        let peers = value[key].as_array()?.iter();
        peers
            .map(|peer| Some(PeerId::from_raw(peer.as_str()?.parse().ok()?)))
            .collect()
    };
    Some(StoryPrivacyInput {
        privacy: match value["privacy"].as_str()? {
            "everyone" => StoryPrivacy::Public,
            "contacts" => StoryPrivacy::Contacts,
            "close_friends" => StoryPrivacy::CloseFriends,
            "selected" => StoryPrivacy::SelectedContacts,
            _ => return None,
        },
        allow_peers: peers("allow")?,
        disallow_peers: peers("disallow")?,
    })
}

fn serialize_caption(caption: &TextWithEntities) -> Value {
    let tags = tg_text::convert_entities_to_text_tags(&caption.entities);
    let tags = tags
        .iter()
        .map(|tag| json!({ "offset": tag.offset, "length": tag.length, "id": tag.id }));
    json!({ "text": caption.text, "tags": tags.collect::<Vec<_>>() })
}

fn parse_caption(value: &Value) -> TextWithEntities {
    let text = value["text"].as_str().unwrap_or_default().to_owned();
    let len = i64::try_from(text.encode_utf16().count()).unwrap_or(i64::MAX);
    let tags = value["tags"].as_array().into_iter().flatten();
    let tags: Vec<TextTag> = tags
        .filter_map(|tag| {
            let (offset, length) = (tag["offset"].as_i64()?, tag["length"].as_i64()?);
            let inside = offset >= 0 && length > 0 && offset.checked_add(length)? <= len;
            inside.then_some(TextTag::new(
                i32::try_from(offset).ok()?,
                i32::try_from(length).ok()?,
                tag["id"].as_str()?,
            ))
        })
        .collect();
    TextWithEntities {
        text,
        entities: tg_text::convert_text_tags_to_entities(&tags),
    }
}

/// The areas as the API writes them, in hex.
fn serialize_areas(areas: &StoryMediaAreasInput) -> Vec<String> {
    let mut list = tg_stories::media_areas_to_tl(&tg_stories::StoryMediaAreasInput {
        reactions: areas.suggested_reactions.clone(),
        urls: areas.url_areas.clone(),
        locations: areas.locations.clone(),
        weather: areas.weather_areas.clone(),
        channel_posts: Vec::new(),
    });
    list.extend(areas.channel_posts.iter().filter_map(|post| {
        let channel = post.item_id.peer.to_channel()?;
        let post = tl_types::MediaAreaChannelPost {
            coordinates: tg_stories::story_area_to_tl(post.area),
            channel_id: i64::try_from(channel.0).ok()?,
            msg_id: i32::try_from(post.item_id.msg.0).ok()?,
        };
        Some(tl_enums::MediaArea::ChannelPost(post))
    }));
    let hex = |area: &tl_enums::MediaArea| {
        let bytes = area.to_bytes();
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    };
    list.iter().map(hex).collect()
}

fn parse_areas(value: &Value) -> StoryMediaAreasInput {
    let areas = value.as_array().into_iter().flatten();
    let areas: Vec<tl_enums::MediaArea> = areas
        .filter_map(|area| {
            let bytes: Option<Vec<u8>> = area
                .as_str()?
                .as_bytes()
                .chunks(2)
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                .collect();
            tl_enums::MediaArea::from_bytes(&bytes?).ok()
        })
        .collect();
    let parsed = tg_stories::parse_media_areas(&areas, &BTreeMap::new());
    StoryMediaAreasInput {
        locations: parsed.locations,
        suggested_reactions: parsed.suggested_reactions,
        channel_posts: parsed.channel_posts,
        url_areas: parsed.url_areas,
        weather_areas: parsed.weather_areas,
    }
}
