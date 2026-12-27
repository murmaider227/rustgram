//! The server's app config (`help.getAppConfig`) as far as the session needs it.
//!
//! Port of `Main::AppConfig` (`main/main_app_config.cpp`): requested at start, every hour and on
//! `updateConfig`. Only `ignore_restriction_reasons` (`updateIgnoredRestrictionReasons`) and
//! `forum_upgrade_participants_min` (`EnableForumMinMembers`) are read here; the wallet reads its
//! own keys (`wallet.rs`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tg_api::{APP_CONFIG_REFRESH_MS, AppConfigSync, AppConfigValue, RpcClient};
use tg_tl::enums as tl_enums;
use tokio::sync::broadcast::error::RecvError;
use tracing::debug;

use crate::session::LiveSession;

/// `ignore_restriction_reasons`: an array of reason codes, empty when missing.
#[must_use]
pub fn ignored_restriction_reasons(values: &BTreeMap<String, AppConfigValue>) -> Vec<String> {
    match values.get("ignore_restriction_reasons") {
        Some(AppConfigValue::Array(list)) => list
            .iter()
            .filter_map(|value| match value {
                AppConfigValue::String(reason) => Some(reason.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `forum_upgrade_participants_min`, 200 when missing.
#[must_use]
pub fn topics_min_members(values: &BTreeMap<String, AppConfigValue>) -> i32 {
    match values.get("forum_upgrade_participants_min") {
        Some(AppConfigValue::Number(members)) => *members as i32,
        _ => 200,
    }
}

fn is_config_update(updates: &tl_enums::Updates) -> bool {
    let has = |list: &[tl_enums::Update]| {
        list.iter()
            .any(|update| matches!(update, tl_enums::Update::Config))
    };
    match updates {
        tl_enums::Updates::Updates(u) => has(&u.updates),
        tl_enums::Updates::Combined(u) => has(&u.updates),
        tl_enums::Updates::UpdateShort(u) => matches!(u.update, tl_enums::Update::Config),
        _ => false,
    }
}

/// Keeps the app config of `live` current until its session is closed.
pub fn start(live: &LiveSession) {
    let handle = live.runtime().tokio_handle();
    let updates = {
        let _guard = handle.enter();
        live.runtime().rpc().subscribe_updates()
    };
    let rpc = live.runtime().rpc().clone();
    let session = Arc::downgrade(live.runtime().session());
    let bridge = Arc::downgrade(live.bridge_state());
    handle.spawn(async move {
        let mut updates = updates;
        let mut config = AppConfigSync::default();
        loop {
            // The caller decides when to ask, so every refresh is due.
            if let Err(err) = config.refresh(&rpc, 1, true).await {
                debug!("app config not loaded: {err}");
            }
            let ignored = ignored_restriction_reasons(&config.values);
            let (Some(session), Some(bridge)) = (session.upgrade(), bridge.upgrade()) else {
                return;
            };
            let loaded = config.hash != 0 || !config.values.is_empty();
            if loaded {
                let mut session = session.write().await;
                session.set_topics_min_members(topics_min_members(&config.values));
                let changed = session.set_ignored_restriction_reasons(ignored);
                drop(session);
                if changed {
                    bridge.mark_views_changed();
                    bridge.notify_ui();
                }
            }
            drop((session, bridge));

            let next = tokio::time::sleep(Duration::from_millis(APP_CONFIG_REFRESH_MS));
            tokio::pin!(next);
            loop {
                let Some(rx) = updates.as_mut() else {
                    next.as_mut().await;
                    break;
                };
                tokio::select! {
                    () = &mut next => break,
                    received = rx.recv() => match received {
                        Ok(batch) if is_config_update(&batch) => break,
                        Ok(_) | Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    },
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ignored_reasons() {
        let list = |items: Vec<AppConfigValue>| {
            BTreeMap::from([(
                "ignore_restriction_reasons".to_owned(),
                AppConfigValue::Array(items),
            )])
        };
        let values = list(vec![
            AppConfigValue::String("terms".to_owned()),
            AppConfigValue::Number(1.0),
            AppConfigValue::String("sensitive".to_owned()),
        ]);
        assert_eq!(ignored_restriction_reasons(&values), ["terms", "sensitive"]);
        assert!(ignored_restriction_reasons(&BTreeMap::new()).is_empty());
    }

    #[test]
    fn reads_how_many_members_topics_need() {
        let key = "forum_upgrade_participants_min".to_owned();
        let values = BTreeMap::from([(key, AppConfigValue::Number(2.0))]);
        assert_eq!(topics_min_members(&values), 2);
        assert_eq!(topics_min_members(&BTreeMap::new()), 200);
    }
}
