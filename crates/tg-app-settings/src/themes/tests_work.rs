//! The theme studio while the server is slow, refuses or does not answer.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use egui::Vec2;
use egui_kittest::{Harness, kittest::Queryable};
use tg_app_core::history::backend::ListState;
use tg_theme::{CloudTheme, CloudThemeSettings, CloudThemeType, Color, EmbeddedType, WallPaper};

use super::backend::*;
use super::work::{Part, Task};
use super::{AppThemesHost, BackgroundConfig, ThemesStudio, ThemesTab};

const PEER: i64 = 77;
/// The number a photo gets at the server.
const UPLOADED: u64 = 900;
const REFUSAL: &str = "RPC error 400: CHAT_ADMIN_REQUIRED";

/// A server that answers when it is let, and notes what it was asked.
#[derive(Default)]
struct Server {
    held: Mutex<bool>,
    freed: Condvar,
    refuses: Mutex<bool>,
    asked: Mutex<Vec<String>>,
    /// The theme the chats have.
    token: Mutex<String>,
}

impl Server {
    fn new() -> Arc<Self> {
        Arc::default()
    }

    fn hold(&self, held: bool) {
        *self.held.lock().expect("held") = held;
        self.freed.notify_all();
    }

    fn refuse(&self, refuses: bool) {
        *self.refuses.lock().expect("refuses") = refuses;
    }

    fn count(&self, name: &str) -> usize {
        let asked = self.asked.lock().expect("asked");
        asked.iter().filter(|a| a.starts_with(name)).count()
    }

    /// Waits for the answer; an earlier one never overtakes it.
    fn answer(&self, name: impl Into<String>) -> Result<(), String> {
        self.asked.lock().expect("asked").push(name.into());
        let mut held = self.held.lock().expect("held");
        while *held {
            held = self.freed.wait(held).expect("held");
        }
        if *self.refuses.lock().expect("refuses") {
            return Err(REFUSAL.to_owned());
        }
        Ok(())
    }
}

fn theme(id: u64, title: &str) -> CloudThemeRecord {
    let settings = CloudThemeSettings {
        paper: None,
        accent_color: Color::rgb(0xe0, 0x5a, 0x2b),
        outgoing_accent_color: None,
        outgoing_messages_colors: vec![Color::rgb(0xff, 0xe5, 0xd0)],
    };
    CloudThemeRecord {
        theme: CloudTheme {
            id,
            access_hash: 1,
            slug: format!("{}_theme", title.to_lowercase()),
            title: title.to_owned(),
            emoticon: "🏠".to_owned(),
            settings: [(CloudThemeType::Light, settings)].into(),
            ..CloudTheme::default()
        },
        ..CloudThemeRecord::default()
    }
}

fn wallpaper(slug: &str) -> CloudWallPaperRecord {
    let mut wallpaper = WallPaper::new(500).with_background_colors(vec![Color::rgb(9, 8, 7)]);
    wallpaper.slug = slug.to_owned();
    CloudWallPaperRecord {
        wallpaper,
        motion: false,
        is_no_file: true,
        document: None,
    }
}

impl ThemesBackend for Server {
    fn get_themes(&self, _: i64) -> Result<CloudThemesResult, String> {
        self.answer("getThemes")?;
        Ok(CloudThemesResult::Themes {
            hash: 1,
            themes: vec![theme(1, "Aurora"), theme(2, "Birch")],
        })
    }
    fn get_chat_themes(&self, _: i64) -> Result<CloudThemesResult, String> {
        self.answer("getChatThemes")?;
        Ok(CloudThemesResult::Themes {
            hash: 1,
            themes: vec![theme(3, "Home"), {
                let mut sea = theme(4, "Sea");
                sea.theme.emoticon = "🌊".to_owned();
                sea
            }],
        })
    }
    fn upload_theme(
        &self,
        _: &str,
        _: &[u8],
        _: Option<&[u8]>,
    ) -> Result<CloudDocumentRef, String> {
        unreachable!("create_theme uploads")
    }
    fn create_theme(&self, req: &CloudThemeCreateRequest) -> Result<CloudThemeRecord, String> {
        self.answer(format!("createTheme {}", req.title))?;
        Ok(theme(9, &req.title))
    }
    fn update_theme(&self, req: &CloudThemeUpdateRequest) -> Result<CloudThemeRecord, String> {
        self.answer(format!("updateTheme {}", req.theme_id))?;
        Ok(theme(9, "Updated"))
    }
    fn install_theme(&self, req: &CloudThemeInstallRequest) -> Result<(), String> {
        self.answer(format!("installTheme {:?}", req.theme_id.map(|id| id.0)))
    }
    fn download_theme_bytes(&self, _: &CloudDocumentRef) -> Result<Vec<u8>, String> {
        self.answer("theme file")?;
        Ok(b"no theme".to_vec())
    }
    fn set_chat_theme(&self, peer_id: i64, choice: &ChatThemeChoice) -> Result<(), String> {
        self.answer(format!("setChatTheme {peer_id} {choice:?}"))
    }
    fn get_wallpapers(&self, _: i64) -> Result<CloudWallPapersResult, String> {
        self.answer("getWallPapers")?;
        Ok(CloudWallPapersResult::NotModified)
    }
    fn get_multi_wallpapers(
        &self,
        _: &[WallPaperLookup],
    ) -> Result<Vec<CloudWallPaperRecord>, String> {
        self.answer("getMultiWallPapers")?;
        Ok(vec![wallpaper("linked")])
    }
    fn save_wallpaper(&self, record: &CloudWallPaperRecord, unsave: bool) -> Result<(), String> {
        self.answer(format!("saveWallPaper {unsave} {}", record.wallpaper.id))
    }
    fn install_wallpaper(&self, record: &CloudWallPaperRecord) -> Result<(), String> {
        self.answer(format!("installWallPaper {}", record.wallpaper.id))
    }
    fn upload_wallpaper(
        &self,
        _: &[u8],
        _: &str,
        _: bool,
        record: &CloudWallPaperRecord,
    ) -> Result<CloudWallPaperRecord, String> {
        self.answer("uploadWallPaper")?;
        let mut uploaded = record.clone();
        uploaded.wallpaper.id = UPLOADED;
        uploaded.wallpaper.access_hash = 5;
        uploaded.document = Some(CloudDocumentRef::default());
        Ok(uploaded)
    }
    fn set_chat_wallpaper(
        &self,
        peer_id: i64,
        record: Option<&CloudWallPaperRecord>,
        for_both: bool,
        revert: bool,
        _: Option<i32>,
    ) -> Result<(), String> {
        let id = record.map(|record| record.wallpaper.id);
        self.answer(format!(
            "setChatWallPaper {peer_id} {revert} {for_both} {id:?}"
        ))
    }
    fn chat_look(&self, _: i64) -> ChatLook {
        ChatLook {
            theme_token: self.token.lock().expect("token").clone(),
            wallpaper: None,
        }
    }
    fn download_wallpaper_bytes(&self, _: &CloudDocumentRef) -> Result<Vec<u8>, String> {
        self.answer("wallpaper file")?;
        Ok(Vec::new())
    }
    fn save_theme(&self, id: u64, _: u64, unsave: bool) -> Result<(), String> {
        self.answer(format!("saveTheme {id} {unsave}"))
    }
    fn set_share_theme(&self, peer_id: i64, _: &ShareThemeChoice) -> Result<(), String> {
        self.answer(format!("setShareTheme {peer_id}"))
    }
}

struct Window {
    harness: Harness<'static>,
    server: Arc<Server>,
}

impl Window {
    /// The studio, open on a tab.
    fn open(server: Arc<Server>, tab: ThemesTab) -> Self {
        let harness = Harness::builder()
            .with_size(Vec2::new(1100.0, 1700.0))
            .with_accessibility_check(false)
            .build_ui(|ui| {
                AppThemesHost::update_and_render(
                    ui.ctx(),
                    egui::Color32::from_black_alpha(80),
                    egui::Color32::GRAY,
                );
            });
        AppThemesHost::set_backend(&harness.ctx, Arc::clone(&server) as Arc<dyn ThemesBackend>);
        AppThemesHost::open_for_peer(&harness.ctx, PEER, "Ann", tab);
        let mut window = Self { harness, server };
        // The first frame of an area is only measured.
        window.harness.step();
        window.harness.step();
        window
    }

    fn studio<R>(&self, f: impl FnOnce(&mut ThemesStudio) -> R) -> R {
        AppThemesHost::with_studio(&self.harness.ctx, f).expect("studio")
    }

    /// Draws until `done`; the window goes on drawing whatever the server does.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
            self.harness.step();
        }
    }

    fn until_quiet(&mut self) {
        self.until("every answer is taken", |window| {
            window.studio(|studio| studio.work.is_quiet())
        });
        self.harness.step();
        self.harness.step();
    }

    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.harness.step();
        self.harness.step();
    }

    fn told(&self) -> Option<String> {
        self.studio(|studio| studio.toast.clone().map(|(text, _)| text))
    }

    fn close(&mut self) {
        AppThemesHost::close(&self.harness.ctx);
        self.harness.step();
    }
}

#[test]
fn the_studio_opens_before_its_lists_come_and_asks_again_for_those_that_failed() {
    let server = Server::new();
    server.hold(true);
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until("the list is asked for", |w| {
        w.server.count("getThemes") == 1
    });
    let loading = tg_lang::tr::lng_profile_loading();
    assert!(window.harness.query_by_label(&loading).is_some());
    server.refuse(true);
    server.hold(false);
    window.until_quiet();
    window.harness.step();
    let failed = crate::settings::strings::READ_FAILED;
    assert!(window.harness.query_by_label(failed).is_some());
    assert_eq!(server.count("getThemes"), 1, "not at once");

    server.refuse(false);
    window.until("it is asked for again", |w| {
        w.server.count("getThemes") == 2
    });
    window.until("and shown", |w| w.studio(|s| s.cloud_themes().len() == 2));
    window.harness.step();
    assert!(window.harness.query_by_label(failed).is_none());
    assert!(window.harness.query_by_label("Aurora").is_some());
}

#[test]
fn a_refused_chat_theme_is_taken_back_and_told_even_after_the_studio_was_closed() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::ChatThemes);
    window.until_quiet();
    let select = |window: &mut Window, token: &str| {
        window.studio(|studio| assert!(studio.chat_theme_picker.select_token(token)));
        window.harness.step();
    };
    let shown = |window: &Window| {
        window.studio(|studio| studio.chat_theme_picker.applied_choice(PEER).cloned())
    };
    select(&mut window, "🏠");
    window.click(&tg_lang::tr::lng_chat_theme_apply());
    window.until_quiet();
    let home = Some(ChatThemeChoice::Emoticon("🏠".to_owned()));
    assert_eq!(shown(&window), home, "{:?}", server.asked.lock());

    // Two more changes, both refused: the chat is back at what the server has.
    server.hold(true);
    server.refuse(true);
    select(&mut window, "🌊");
    window.click(&tg_lang::tr::lng_chat_theme_apply());
    select(&mut window, "");
    window.click(&tg_lang::tr::lng_chat_theme_apply());
    assert_eq!(shown(&window), None, "shown at once");
    window.close();
    server.hold(false);
    window.until_quiet();
    assert_eq!(shown(&window), home);
    assert!(window.studio(|studio| studio.chat_background.has_peer_override(PEER)));
    let told = window.told().expect("a note");
    assert!(!told.contains("RPC error"), "{told}");
    window.harness.step();
    window.harness.step();
    assert!(
        window.harness.query_by_label(&told).is_some(),
        "over the window"
    );
}

#[test]
fn the_share_theme_is_sent_once_and_its_choice_stays_when_it_is_refused() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::ChatThemes);
    window.until_quiet();
    server.hold(true);
    server.refuse(true);
    window.studio(|studio| studio.share_theme_picker.toggle_emoji("✨"));
    window.harness.step();
    window.click("Apply Share Theme");
    window.click("Apply Share Theme");
    window.until("it is sent", |w| w.server.count("setShareTheme 77") == 1);
    window.harness.step();
    server.hold(false);
    window.until_quiet();
    assert_eq!(server.count("setShareTheme"), 1);
    window.studio(|studio| {
        assert_eq!(studio.share_theme_picker.selected_emojis(), ["✨"]);
        assert!(studio.share_theme_picker.has_unapplied_change());
        assert!(studio.share_theme_picker.saving.is_none());
    });
    assert!(window.told().is_some());

    server.refuse(false);
    window.click("Apply Share Theme");
    window.until_quiet();
    window.studio(|studio| assert!(!studio.share_theme_picker.has_unapplied_change()));
}

#[test]
fn a_theme_is_published_once_and_the_form_keeps_what_was_typed() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Editor);
    window.until_quiet();
    window.studio(|studio| {
        studio
            .editor
            .open_cloud_save_dialog(&studio.theme_manager, 1);
        studio.editor.cloud_save.title = "Mine".to_owned();
        studio.editor.cloud_save.slug = "mine_theme".to_owned();
    });
    window.harness.step();
    server.hold(true);
    server.refuse(true);
    let press = |window: &mut Window, label: &str| {
        let role = egui::Role::Button;
        let button = window.harness.get_all_by_role_and_label(role, label);
        button.last().expect("the button of the form").click();
        window.harness.step();
        window.harness.step();
    };
    press(&mut window, "Save Cloud Theme");
    press(&mut window, "Save Cloud Theme");
    window.until("it is sent", |w| w.server.count("createTheme Mine") == 1);
    server.hold(false);
    window.until_quiet();
    assert_eq!(server.count("createTheme"), 1);
    window.studio(|studio| {
        let form = &studio.editor.cloud_save;
        assert!(form.open && form.saving.is_none());
        assert_eq!(form.title, "Mine");
        let error = form.status_message.as_deref().expect("an error");
        assert!(!error.contains("RPC error"), "{error}");
    });

    // The form is closed and the server agrees: the theme is there, and the next save changes it.
    server.refuse(false);
    server.hold(true);
    press(&mut window, "Save Cloud Theme");
    window.studio(|studio| studio.editor.cloud_save.open = false);
    server.hold(false);
    window.until_quiet();
    window.studio(|studio| {
        assert_eq!(studio.cloud_themes()[0].theme.title, "Mine");
        studio
            .editor
            .open_cloud_save_dialog(&studio.theme_manager, 1);
    });
    window.harness.step();
    press(&mut window, "Update Cloud Theme");
    window.until_quiet();
    assert_eq!(server.count("updateTheme"), 1);
    assert_eq!(server.count("createTheme"), 2);
}

#[test]
fn a_theme_that_comes_late_does_not_replace_a_newer_choice() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until_quiet();
    let _ = AppThemesHost::take_app_theme_change(&window.harness.ctx);
    let ctx = window.harness.ctx.clone();
    server.hold(true);
    let mut slow = theme(1, "Aurora");
    slow.document = Some(CloudDocumentRef::default());
    window.studio(|studio| {
        studio.start_cloud_theme(&ctx, slow, false);
        assert_eq!(studio.work.theme_on_its_way(), Some(1));
        studio.start_embedded_theme(&ctx, EmbeddedType::Night);
    });
    let night = window.studio(|studio| studio.theme_manager.palette().window_bg);
    server.hold(false);
    window.until_quiet();
    let shown = window.studio(|studio| studio.theme_manager.palette().window_bg);
    assert_eq!(shown, night);
    assert!(window.told().is_none(), "nothing was asked of it any more");
}

#[test]
fn a_wallpaper_of_a_link_waits_and_does_not_replace_a_newer_choice() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Backgrounds);
    window.until_quiet();
    let open = |window: &Window| {
        let ctx = &window.harness.ctx;
        AppThemesHost::open_background_deep_link(ctx, "linked", false, false, false, None, None);
    };
    let slug = |window: &Window| {
        window.studio(|studio| studio.bg_picker.preview.config.wallpaper.slug.clone())
    };
    server.hold(true);
    open(&window);
    window.harness.step();
    window.harness.step();
    assert!(window.studio(|studio| studio.bg_picker.preview.waits_for_picture));
    window.studio(|studio| {
        let mut chosen = BackgroundConfig::classic_meadow();
        chosen.wallpaper.slug = "chosen".to_owned();
        studio.bg_picker.preview.set_config(chosen);
    });
    server.hold(false);
    window.until_quiet();
    assert_eq!(slug(&window), "chosen");
    open(&window);
    window.until("the wallpaper of the link", |w| slug(w) == "linked");
}

#[test]
fn a_saved_theme_is_asked_for_once_and_its_button_changes_when_it_is_saved() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    let is_saved = |w: &Window| w.studio(|studio| studio.saved_cloud_theme_ids.contains(&1));
    assert!(is_saved(&window));
    server.hold(true);
    window.studio(|studio| {
        studio.start_keep_theme(&ctx, &theme(1, "Aurora"), true);
        studio.start_keep_theme(&ctx, &theme(1, "Aurora"), true);
        assert!(studio.work.is_busy(Task::KeepTheme(1)));
    });
    server.refuse(true);
    server.hold(false);
    window.until_quiet();
    assert_eq!(server.count("saveTheme"), 1);
    assert!(is_saved(&window));
    server.refuse(false);
    window.studio(|studio| studio.start_keep_theme(&ctx, &theme(1, "Aurora"), true));
    window.until_quiet();
    assert!(!is_saved(&window));
}

#[test]
fn another_account_gets_no_answer_of_the_last_one_but_what_was_saved_is_sent() {
    let first = Server::new();
    first.hold(true);
    let mut window = Window::open(Arc::clone(&first), ThemesTab::ChatThemes);
    let ctx = window.harness.ctx.clone();
    window.studio(|studio| {
        let choice = ChatThemeChoice::Emoticon("🏠".to_owned());
        for peer in [PEER, 78] {
            let change = (peer, choice.clone());
            studio.start_chat_theme(&ctx, change, (None, None), String::new());
        }
    });
    let second = Server::new();
    second.hold(true);
    AppThemesHost::clear_backend(&ctx);
    AppThemesHost::set_backend(&ctx, Arc::clone(&second) as Arc<dyn ThemesBackend>);
    first.refuse(true);
    first.hold(false);
    window.until("both changes reached the first account", |_| {
        first.count("setChatTheme") == 2
    });
    for _ in 0..20 {
        window.harness.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(window.told().is_none(), "the refusal is of another account");
    window.studio(|studio| {
        assert!(studio.cloud_themes().is_empty());
        assert_eq!(studio.work.state(Part::Themes), ListState::Loading);
    });
    assert_eq!(second.count("setChatTheme"), 0);
    second.hold(false);
}

/// The cards that show before the list came are of this program. One of them that was clicked is
/// not in the list: nothing is sent for it, and least of all "no theme" for both people.
#[test]
fn a_theme_that_is_not_in_the_list_is_not_applied() {
    let server = Server::new();
    server.hold(true);
    let mut window = Window::open(Arc::clone(&server), ThemesTab::ChatThemes);
    let selected = |window: &Window| {
        window.studio(|studio| studio.chat_theme_picker.selected_token().to_owned())
    };
    window.studio(|studio| {
        let token = studio.chat_theme_picker.themes()[0].token.clone();
        assert!(studio.chat_theme_picker.select_token(&token));
    });
    window.harness.step();
    let apply = tg_lang::tr::lng_chat_theme_apply();
    window.click(&apply);
    server.hold(false);
    window.until_quiet();
    assert_eq!(selected(&window), "", "the theme the chat has");
    window.click(&apply);
    window.until_quiet();
    assert_eq!(server.count("setChatTheme"), 0);
}

#[test]
fn a_theme_that_is_published_does_not_take_the_editor_from_another_one() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    let save = |window: &Window, title: &str| {
        window.studio(|studio| {
            studio
                .editor
                .open_cloud_save_dialog(&studio.theme_manager, 1);
            studio.editor.cloud_save.title = title.to_owned();
            studio.editor.cloud_save.slug = "mine_theme".to_owned();
            studio.start_cloud_save(&ctx);
        });
    };
    server.hold(true);
    save(&window, "Mine");
    window.until("it is sent", |w| w.server.count("createTheme Mine") == 1);
    // Another theme is installed while the first is on its way.
    let mut birch = theme(2, "Birch");
    birch.theme.created_by = 1;
    let loaded = super::link::load_cloud_theme(server.as_ref(), &birch, false).expect("a theme");
    window.studio(|studio| studio.put_cloud_theme(&birch, loaded).expect("shown"));
    let _ = AppThemesHost::take_app_theme_change(&ctx);
    server.hold(false);
    window.until_quiet();
    window.studio(|studio| studio.active_tab = ThemesTab::Editor);
    window.harness.step();
    window.harness.step();
    assert!(
        !matches!(
            AppThemesHost::take_app_theme_change(&ctx),
            Some(super::StudioThemeChange::Keep(_))
        ),
        "the published theme does not take the window back"
    );
    save(&window, "Birch");
    window.until_quiet();
    assert_eq!(server.count("updateTheme 2"), 1, "{:?}", server.asked);
    assert_eq!(server.count("updateTheme 9"), 0);
}

/// A theme and a wallpaper for one chat, and only the theme is refused.
#[test]
fn a_refused_theme_goes_back_also_when_a_wallpaper_was_saved_after_it() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::ChatThemes);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    server.refuse(true);
    window.studio(|studio| {
        assert!(studio.chat_theme_picker.select_token("🏠"));
        let before = studio.look(PEER);
        let choice = studio
            .chat_theme_picker
            .apply_selected_choice(&mut studio.chat_background, false);
        studio.start_chat_theme(&ctx, (PEER, choice), before, String::new());
    });
    // The answers are taken by the next frames, after both changes.
    while server.count("setChatTheme") == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(50));
    server.refuse(false);
    window.studio(|studio| {
        let before = studio.look(PEER);
        let config = BackgroundConfig::night_aurora();
        studio.chat_background.set_peer(PEER, config.clone());
        studio.bg_picker.preview.set_config(config);
        let scope = super::background_picker::BackgroundApplyScope::SingleChat {
            peer_id: PEER,
            for_both: false,
        };
        studio.start_background(&ctx, scope, before, String::new());
    });
    window.until_quiet();
    window.studio(|studio| {
        assert_eq!(studio.chat_theme_picker.applied_choice(PEER), None);
        assert!(studio.chat_background.has_peer_override(PEER));
    });
}

#[test]
fn a_photo_is_uploaded_once_and_then_goes_by_its_name_at_the_server() {
    use super::background_picker::BackgroundApplyScope as Scope;
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Backgrounds);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    window.studio(|studio| {
        let mut photo = BackgroundConfig::classic_meadow();
        photo.wallpaper = WallPaper::new(tg_theme::CUSTOM_BACKGROUND_ID);
        photo.custom_image = Some(Arc::new(image::RgbaImage::new(8, 8)));
        studio.bg_picker.preview.set_config(photo);
        studio.start_wallpaper_save(&ctx);
    });
    window.until_quiet();
    let one = Scope::SingleChat {
        peer_id: PEER,
        for_both: false,
    };
    for scope in [Scope::AllChats, one] {
        window.studio(|studio| {
            studio.start_background(&ctx, scope, (None, None), String::new());
        });
        window.until_quiet();
    }
    assert_eq!(server.count("uploadWallPaper"), 1);
    for request in [
        "saveWallPaper false 900",
        "installWallPaper 900",
        "setChatWallPaper 77 false false Some(900)",
    ] {
        assert_eq!(server.count(request), 1, "{request}: {:?}", server.asked);
    }
}

#[test]
fn a_chat_wallpaper_is_taken_away_and_not_reverted() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Backgrounds);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    window.studio(|studio| {
        studio.start_wallpaper_reset(&ctx, PEER, (None, None), String::new());
    });
    window.until_quiet();
    assert_eq!(server.count("setChatWallPaper 77 false false None"), 1);
}

#[test]
fn set_for_both_is_meant_for_one_chat() {
    let server = Server::new();
    let window = Window::open(server, ThemesTab::Backgrounds);
    window.studio(|studio| studio.bg_picker.preview.apply_for_both = true);
    let is_both = || window.studio(|studio| studio.bg_picker.preview.apply_for_both);
    let open = |peer| {
        AppThemesHost::open_for_peer(&window.harness.ctx, peer, "Ann", ThemesTab::Backgrounds);
    };
    open(PEER);
    assert!(is_both());
    open(78);
    assert!(!is_both());
}

#[test]
fn nothing_of_the_last_account_stays_in_the_studio() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::ChatThemes);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    window.studio(|studio| {
        assert!(studio.chat_theme_picker.select_token("🏠"));
        studio
            .chat_theme_picker
            .apply_selected_choice(&mut studio.chat_background, false);
        let mut own = wallpaper("private");
        own.wallpaper.access_hash = 5;
        studio.bg_picker.merge_cloud_wallpapers(&[own]);
    });
    let next = Server::new() as Arc<dyn ThemesBackend>;
    AppThemesHost::set_backend_for_session(&ctx, 2, next);
    window.studio(|studio| {
        assert_eq!(studio.chat_theme_picker.applied_choice(PEER), None);
        assert_eq!(studio.chat_theme_picker.peer_id, 0);
        assert!(!studio.chat_background.has_peer_override(PEER));
        assert_eq!(studio.bg_picker.preview.target_peer, None);
        let mut items = studio.bg_picker.items().iter();
        assert!(items.all(|item| item.cloud_record.is_none()));
    });
}

#[test]
fn the_studio_shows_the_theme_a_chat_got_on_another_device() {
    let server = Server::new();
    *server.token.lock().expect("token") = "🌊".to_owned();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::ChatThemes);
    window.until_quiet();
    window.studio(|studio| {
        assert_eq!(studio.chat_theme_picker.applied_token(PEER), Some("🌊"));
        assert_eq!(studio.chat_theme_picker.selected_token(), "🌊");
        assert!(studio.chat_theme_picker.select_token(""));
    });
    window.harness.step();
    window.click(&tg_lang::tr::lng_chat_theme_apply());
    window.until_quiet();
    assert_eq!(server.count("setChatTheme 77 Empty"), 1);
}

/// "Refresh Cloud", then "Remove": the list from before the change does not bring the theme back.
#[test]
fn a_list_from_before_a_change_is_asked_for_again() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until_quiet();
    let asked = server.count("getThemes");
    window.studio(|studio| {
        studio.work.renew(Part::Themes);
    });
    server.hold(true);
    window.until("the list is asked for", |w| {
        w.server.count("getThemes") == asked + 1
    });
    window.studio(|studio| studio.work.changed(Part::Themes));
    server.hold(false);
    window.until_quiet();
    window.until("it is asked for again", |w| {
        w.server.count("getThemes") == asked + 2
    });
}

/// Success after a failure in the same moment: the failure stays readable.
#[test]
fn a_success_does_not_hide_a_failure() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    server.refuse(true);
    window.studio(|studio| studio.start_keep_theme(&ctx, &theme(1, "Aurora"), true));
    window.until_quiet();
    let failure = window.told().expect("a note");
    server.refuse(false);
    window.studio(|studio| studio.start_keep_theme(&ctx, &theme(2, "Birch"), true));
    window.until_quiet();
    assert_eq!(window.told(), Some(failure));
}

#[test]
fn the_theme_of_somebody_else_is_published_as_a_new_one() {
    let server = Server::new();
    let mut window = Window::open(Arc::clone(&server), ThemesTab::Previews);
    window.until_quiet();
    let ctx = window.harness.ctx.clone();
    window.studio(|studio| studio.start_cloud_theme(&ctx, theme(2, "Birch"), true));
    window.until_quiet();
    window.studio(|studio| studio.start_cloud_save(&ctx));
    window.until_quiet();
    assert_eq!(server.count("updateTheme"), 0);
    assert_eq!(server.count("createTheme Birch"), 1);
}
