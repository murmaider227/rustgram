//! Whether a message's web page media is drawn as a link preview block.
//!
//! Port origin: `CreateMedia` (`history/history_item.cpp`), which creates no media for
//! `webPageEmpty`, and `HistoryView::WebPage::countOptimalSize`
//! (`history/view/media/history_view_web_page.cpp`), which gives a pending page an empty size.
//! The site name and title lines follow `WebPageData::displayedSiteName` (`data/data_web_page.cpp`)
//! and the `title` / `author` choice in `WebPage::countOptimalSize`.

use std::borrow::Cow;

use tg_app_core::history::sections_model::{
    LinkPage, LinkPreviewData, PageFacts, PreviewPhoto, SizeToSend,
};
use tg_data::{DocumentKind, MediaWebPageFlags, Session, WebPageData};

/// Site-name line of the preview block (`WebPageData::displayedSiteName`): the page's own site
/// name, "Chat Wallpaper" for a wallpaper page, or empty, in which case no site-name line is drawn.
#[must_use]
pub fn displayed_site_name(page: &WebPageData) -> String {
    if page
        .document
        .as_ref()
        .is_some_and(|doc| doc.kind == DocumentKind::WallPaper)
    {
        return tg_lang::tr::lng_media_chat_background();
    }
    page.site_name.clone().unwrap_or_default()
}

/// Title line of the preview block: the page title, else its author, else empty (no title line).
#[must_use]
pub fn displayed_title(page: &WebPageData) -> String {
    page.title
        .as_deref()
        .filter(|t| !t.is_empty())
        .or(page.author.as_deref())
        .map(tg_text::single_line)
        .unwrap_or_default()
}

/// `true` when tdesktop draws a preview block for `page`.
///
/// A pending page (the server is still preparing it, `WebPageData::pendingTill`) draws nothing
/// until `updateWebPage` replaces it. A page with no id and no url is `webPageEmpty` as older
/// stored messages kept it: no media at all.
#[must_use]
pub fn web_page_is_drawn(page: &WebPageData) -> bool {
    if page.is_pending() {
        return false;
    }
    page.id.0 != 0 || !page.url.is_empty()
}

/// The block of the page, below the text.
#[must_use]
pub fn card(page: &WebPageData) -> LinkPreviewData {
    LinkPreviewData {
        url: page.url.clone(),
        site_name: displayed_site_name(page),
        title: displayed_title(page),
        description: page.description.clone().unwrap_or_default(),
        large_media: !shows_small_photo(page),
        above_text: false,
        photo: preview_photo(page),
        button: button_text(page),
        facts: page_facts(page),
        thumb_rgb: Some(crate::convert::avatar_rgb_for_color_index(
            (page.id.0 % 7) as u8,
        )),
    }
}

/// The page of a link that is typed.
#[must_use]
pub fn link_page(page: &WebPageData) -> LinkPage {
    let (bar_title, bar_text) = bar_lines(page);
    let is_video = page
        .document
        .as_ref()
        .is_some_and(|document| document.kind == DocumentKind::Video);
    LinkPage {
        shown: card(page),
        bar_title,
        bar_text,
        can_resize: has_large_media(page),
        is_video,
    }
}

/// `WebPageData::hasLargeMedia` after `applyChanges`: the server says that the picture can be
/// large, it is one picture, and there is a text to put it beside.
fn has_large_media(page: &WebPageData) -> bool {
    let is_picture = page.photo.is_some()
        && page
            .document
            .as_ref()
            .is_none_or(|document| document.kind == DocumentKind::Video);
    let is_there = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.is_empty());
    let texts = [&page.site_name, &page.title, &page.description];
    is_picture
        && page.flags.contains(MediaWebPageFlags::HAS_LARGE_MEDIA)
        && texts.into_iter().filter(|text| is_there(text)).count() >= 2
}

/// The two lines above the field (`TitleAndDescriptionFromWebPage`, `ProcessWebPageData`).
fn bar_lines(page: &WebPageData) -> (String, String) {
    fn text(text: &Option<String>) -> Option<&str> {
        text.as_deref().filter(|text| !text.is_empty())
    }
    let file = page.document.as_ref().map(|document| &*document.file_name);
    let file_or_url = file.filter(|name| !name.is_empty()).unwrap_or(&page.url);
    let author = text(&page.author);
    let author_or_file = author.unwrap_or(file_or_url);
    let description = text(&page.description);
    let (title, below) = match (text(&page.site_name), text(&page.title), description) {
        (Some(site), Some(title), _) => (site, title),
        (Some(site), None, text) => (site, text.unwrap_or(author_or_file)),
        (None, Some(title), text) => (title, text.unwrap_or(author_or_file)),
        (None, None, Some(text)) => (text, author_or_file),
        (None, None, None) => (author.unwrap_or_default(), file_or_url),
    };
    let title = if !title.is_empty() {
        tg_text::single_line(title)
    } else if page.document.is_some() {
        tg_lang::tr::lng_attach_file()
    } else if page.photo.is_some() {
        tg_lang::tr::lng_attach_photo()
    } else {
        String::new()
    };
    (title, tg_text::single_line(below))
}

/// The page as the session knows it by now, shown as the message with `page` says.
#[must_use]
pub fn newest<'a>(session: &Session, page: &'a WebPageData) -> Cow<'a, WebPageData> {
    let known = page.is_pending().then(|| session.web_page(page.id));
    match known.flatten().filter(|known| !known.is_pending()) {
        Some(known) => Cow::Owned(WebPageData {
            flags: known.flags | page.flags,
            ..known.clone()
        }),
        None => Cow::Borrowed(page),
    }
}

/// `WebPage::asArticle`: the picture is the small one at the right. The sender's choice counts for
/// a page that has a large one, else `WebPageData::computeDefaultSmallMedia`.
#[must_use]
pub fn shows_small_photo(page: &WebPageData) -> bool {
    if page.flags.contains(MediaWebPageFlags::HAS_LARGE_MEDIA) {
        if page.flags.contains(MediaWebPageFlags::FORCE_LARGE_MEDIA) {
            return false;
        }
        if page.flags.contains(MediaWebPageFlags::FORCE_SMALL_MEDIA) {
            return page.photo.is_some();
        }
    }
    let site = page.site_name.as_deref().unwrap_or_default();
    let bare = site.is_empty()
        && displayed_title(page).is_empty()
        && page.description.as_deref().unwrap_or_default().is_empty();
    if bare || page.document.is_some() || page.photo.is_none() {
        return false;
    }
    match page.kind.as_str() {
        "photo" | "document" | "video" | "gif" | "telegram_story" => false,
        "profile" => true,
        kind => {
            let article_with_iv =
                !kind.starts_with("telegram_") && page.flags.contains(MediaWebPageFlags::HAS_IV);
            !(article_with_iv || site == "Twitter" || site == "Facebook")
        }
    }
}

/// The picture of the block: the page's photo, or the one of its video.
#[must_use]
pub fn preview_photo(page: &WebPageData) -> Option<PreviewPhoto> {
    if let Some(photo) = &page.photo {
        let largest = photo
            .sizes
            .iter()
            .max_by_key(|size| i64::from(size.width) * i64::from(size.height));
        return Some(PreviewPhoto {
            width: largest.map_or(800, |size| size.width.max(1)),
            height: largest.map_or(600, |size| size.height.max(1)),
            stripped_thumb: photo.stripped_thumb.clone(),
            video_secs: page
                .document
                .as_ref()
                .filter(|doc| doc.kind == DocumentKind::Video)
                .map(|doc| doc.duration.unwrap_or(0.0).max(0.0).round() as u32),
        });
    }
    let document = page.document.as_ref()?;
    if !matches!(document.kind, DocumentKind::Video | DocumentKind::Gif) {
        return None;
    }
    Some(PreviewPhoto {
        width: document.width.unwrap_or(640).max(1),
        height: document.height.unwrap_or(360).max(1),
        stripped_thumb: document.stripped_thumb.clone(),
        video_secs: (document.kind == DocumentKind::Video)
            .then(|| document.duration.unwrap_or(0.0).max(0.0).round() as u32),
    })
}

/// What a click has to know (`WebPage::countOptimalSize`, `DurationForTimestampLinks`).
#[must_use]
pub fn page_facts(page: &WebPageData) -> PageFacts {
    PageFacts {
        size: SizeToSend::AsShown,
        opens_inside: page.flags.contains(MediaWebPageFlags::HAS_IV)
            || page.kind == "telegram_botapp",
        video_secs: (page.kind == "video").then_some(page.duration),
    }
}

/// The button under the block (`HasButton`, `PageToPhrase`).
#[must_use]
pub fn button_text(page: &WebPageData) -> Option<String> {
    use tg_lang::tr;
    let has_media = page.photo.is_some() || page.document.is_some();
    let text = match page.kind.as_str() {
        "telegram_message" => tr::lng_view_button_message(),
        // `IgnoreIv` is for a message only: every other page with an Instant View has its button.
        _ if page.flags.contains(MediaWebPageFlags::HAS_IV) => tr::lng_view_button_iv(),
        "telegram_megagroup" | "telegram_chat" => tr::lng_view_button_group(),
        "telegram_channel" => tr::lng_view_button_channel(),
        "telegram_channel_request" | "telegram_megagroup_request" | "telegram_chat_request" => {
            tr::lng_view_button_request_join()
        }
        "telegram_channel_boost" | "telegram_group_boost" => tr::lng_view_button_boost(),
        "telegram_giftcode" => tr::lng_view_button_giftcode(),
        "telegram_voicechat" => tr::lng_view_button_voice_chat(),
        "telegram_livestream" => tr::lng_view_button_voice_chat_channel(),
        "telegram_call" => tr::lng_view_button_call(),
        "telegram_user" => tr::lng_view_button_user(),
        "telegram_botapp" => tr::lng_view_button_bot_app(),
        "telegram_stickerset" => tr::lng_view_button_stickerset(),
        "telegram_aicomposetone" => tr::lng_view_button_style(),
        "telegram_story_album" => tr::lng_view_button_storyalbum(),
        "telegram_collection" => tr::lng_view_button_collection(),
        "telegram_newbot" => tr::lng_view_button_newbot(),
        "telegram_botinvite" => tr::lng_view_button_botinvite(),
        "telegram_story" if has_media => tr::lng_view_button_story(),
        "telegram_background" if page.document.is_some() => tr::lng_view_button_background(),
        "telegram_theme" if page.document.is_some() => tr::lng_view_button_theme(),
        _ => return None,
    };
    Some(text.to_uppercase())
}

#[cfg(test)]
mod tests {
    use tg_data::{
        Message, MessageContent, MessageMedia, MsgId, PeerId, Session, TextWithEntities, UserId,
        WebPageData, WebPageId,
    };

    use super::web_page_is_drawn;
    use crate::convert::message_to_history_message;

    fn link_message(page: WebPageData) -> Message {
        let peer = PeerId::from_user(UserId(7));
        let mut msg = Message::new_text(
            peer,
            MsgId(10),
            Some(peer),
            1_700_000_000,
            TextWithEntities::plain("https://t.me/c/1234567890/42"),
        );
        if let MessageContent::Regular { media, .. } = &mut msg.content {
            *media = MessageMedia::WebPage(Box::new(page));
        }
        msg
    }

    fn real_page() -> WebPageData {
        WebPageData {
            id: WebPageId(900),
            url: "https://example.org/post".to_owned(),
            display_url: "example.org/post".to_owned(),
            kind: "article".to_owned(),
            site_name: Some("Example".to_owned()),
            title: Some("Title".to_owned()),
            ..WebPageData::default()
        }
    }

    #[test]
    fn empty_and_pending_pages_are_not_drawn() {
        assert!(!web_page_is_drawn(&WebPageData::default()));
        let pending = WebPageData {
            id: WebPageId(555),
            url: "https://t.me/c/1234567890/42".to_owned(),
            kind: WebPageData::KIND_PENDING.to_owned(),
            ..WebPageData::default()
        };
        assert!(!web_page_is_drawn(&pending));
        assert!(web_page_is_drawn(&real_page()));
    }

    #[test]
    fn a_message_with_an_empty_or_pending_page_gets_no_link_preview() {
        let session = Session::new(UserId(1));
        let empty = message_to_history_message(&session, &link_message(WebPageData::default()));
        assert!(empty.extra.link_preview.is_none());

        let pending = WebPageData {
            id: WebPageId(555),
            url: "https://t.me/c/1234567890/42".to_owned(),
            kind: WebPageData::KIND_PENDING.to_owned(),
            ..WebPageData::default()
        };
        let pending = message_to_history_message(&session, &link_message(pending));
        assert!(pending.extra.link_preview.is_none());

        let real = message_to_history_message(&session, &link_message(real_page()));
        assert!(real.extra.link_preview.is_some());
    }

    /// TGB-2960: a page without a site name or title gets no invented "Link" / display URL / URL
    /// text; the title falls back to the author only, as `WebPage::countOptimalSize` does.
    #[test]
    fn missing_site_name_and_title_stay_empty() {
        let session = Session::new(UserId(1));
        let bare = WebPageData {
            site_name: None,
            title: None,
            description: Some("Body".to_owned()),
            ..real_page()
        };
        let lp = message_to_history_message(&session, &link_message(bare))
            .extra
            .link_preview
            .expect("real page is drawn");
        assert_eq!(lp.site_name, "");
        assert_eq!(lp.title, "");
        assert_eq!(lp.description, "Body");

        let authored = WebPageData {
            title: Some(String::new()),
            author: Some("Page\nAuthor".to_owned()),
            ..real_page()
        };
        let lp = message_to_history_message(&session, &link_message(authored))
            .extra
            .link_preview
            .expect("real page is drawn");
        assert_eq!(lp.site_name, "Example");
        assert_eq!(lp.title, "Page Author");
    }

    #[test]
    fn a_video_page_tells_its_length_and_an_instant_view_opens_inside() {
        use super::page_facts;
        let page = |kind: &str| WebPageData {
            kind: kind.to_owned(),
            duration: 300,
            ..real_page()
        };
        assert_eq!(page_facts(&page("video")).video_secs, Some(300));
        assert_eq!(page_facts(&page("article")).video_secs, None);
        assert!(!page_facts(&page("article")).opens_inside);
        assert!(page_facts(&page("telegram_botapp")).opens_inside);
        let mut with_iv = page("article");
        with_iv.flags = tg_data::MediaWebPageFlags::HAS_IV;
        assert!(page_facts(&with_iv).opens_inside);
    }

    #[test]
    fn the_server_says_how_large_the_picture_is_and_what_the_button_does() {
        use super::{button_text, shows_small_photo};
        use tg_data::MediaWebPageFlags as Flags;
        let page = |kind: &str, flags| WebPageData {
            kind: kind.to_owned(),
            photo: Some(tg_data::PhotoData::default()),
            flags,
            ..real_page()
        };
        assert!(shows_small_photo(&page("article", Flags::empty())));
        assert!(!shows_small_photo(&page("article", Flags::HAS_IV)));
        assert!(!shows_small_photo(&page("photo", Flags::empty())));
        assert!(!shows_small_photo(&page("video", Flags::empty())));
        assert!(shows_small_photo(&page("profile", Flags::empty())));
        let large = Flags::HAS_LARGE_MEDIA;
        assert!(!shows_small_photo(&page(
            "article",
            large | Flags::FORCE_LARGE_MEDIA
        )));
        let small = large | Flags::FORCE_SMALL_MEDIA | Flags::HAS_IV;
        assert!(shows_small_photo(&page("article", small)));
        // Without a large one the choice of the sender says nothing.
        assert!(shows_small_photo(&page(
            "article",
            Flags::FORCE_LARGE_MEDIA
        )));

        let button = |kind: &str, flags| button_text(&page(kind, flags));
        assert_eq!(button("article", Flags::empty()), None);
        assert_eq!(
            button("article", Flags::HAS_IV).as_deref(),
            Some("INSTANT VIEW")
        );
        assert_eq!(
            button("telegram_channel", Flags::empty()).as_deref(),
            Some("VIEW CHANNEL")
        );
        assert_ne!(
            button("telegram_message", Flags::HAS_IV),
            button("article", Flags::HAS_IV)
        );
    }
}
