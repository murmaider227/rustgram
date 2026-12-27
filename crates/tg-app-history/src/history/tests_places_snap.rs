//! Pictures of topics, comments and saved chats with real media, written to `PLACES_SNAP_DIR`.
//! Without it the test only paints the same frames.

use egui::Vec2;

use super::tests_places::{
    PLACES, Place, contents, open_with, scheduled_contents, settle, store_with,
};

#[test]
fn places_snapshot() {
    let dir = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from);
    for place in PLACES.into_iter().chain([Place::Scheduled]) {
        for (name, size, night) in [
            ("day", Vec2::new(720.0, 860.0), false),
            ("night", Vec2::new(420.0, 760.0), true),
        ] {
            let messages = if place == Place::Scheduled {
                scheduled_contents()
            } else {
                contents()
            };
            let store = store_with(place, messages);
            let mut harness = open_with(place, store, size, night, dir.is_some());
            settle(&mut harness);
            if let Some(dir) = &dir {
                std::fs::create_dir_all(dir).expect("create snap dir");
                let picture = harness.render().expect("render");
                let file = format!("{place:?}_{name}.png").to_lowercase();
                picture.save(dir.join(file)).expect("save snapshot");
            }
        }
    }
}
