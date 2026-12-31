//! The server's app config (`help.getAppConfig`) as far as the session needs it.
//!
//! Port of `Main::AppConfig` (`main/main_app_config.cpp`): requested at start, every hour and on
//! `updateConfig`. Only `ignore_restriction_reasons` (`updateIgnoredRestrictionReasons`),
//! `premium_purchase_blocked` and `forum_upgrade_participants_min` (`EnableForumMinMembers`) are
//! read here; the wallet reads its
//! own keys (`wallet.rs`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tg_api::{APP_CONFIG_REFRESH_MS, AppConfigSync, AppConfigValue, RpcClient};
use tg_app_core::history::backend::RevokeLimits;
use tg_app_core::info::peer_gifts::GiftLimits;
use tg_app_core::settings::backend::MessagePrices;
use tg_payments::credits::PaidReactionConfig;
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

/// `premium_purchase_blocked`, `true` when missing (`Session::appConfigRefreshed`).
#[must_use]
pub fn premium_blocked(values: &BTreeMap<String, AppConfigValue>) -> bool {
    !matches!(
        values.get("premium_purchase_blocked"),
        Some(AppConfigValue::Bool(false))
    )
}

fn yes(values: &BTreeMap<String, AppConfigValue>, key: &str) -> bool {
    matches!(values.get(key), Some(AppConfigValue::Bool(true)))
}

/// `paidMessagesAvailable` and what belongs to it.
#[must_use]
pub fn message_prices(values: &BTreeMap<String, AppConfigValue>) -> MessagePrices {
    let number = |key: &str| match values.get(key) {
        Some(AppConfigValue::Number(number)) => Some(*number),
        _ => None,
    };
    let default = MessagePrices::default();
    let max = number("stars_paid_message_amount_max").map(|max| (max as i64).max(1));
    let part = number("stars_paid_message_commission_permille").map(|part| part as i32);
    let rate = number("stars_usd_withdraw_rate_x1000").map(|rate| rate / 1000.0);
    MessagePrices {
        available: yes(values, "stars_paid_messages_available"),
        free_for_all: yes(
            values,
            "new_noncontact_peers_require_premium_without_ownpremium",
        ),
        max: max.unwrap_or(default.max),
        commission_permille: part.unwrap_or(default.commission_permille),
        cents_per_star: rate.unwrap_or(default.cents_per_star),
    }
}

/// The limits of gifts (`pinnedGiftsLimit`, `stargiftConvertPeriodMax`, `giftResale…`).
#[must_use]
pub fn gift_limits(values: &BTreeMap<String, AppConfigValue>) -> GiftLimits {
    let number = |key: &str, default: i64| match values.get(key) {
        Some(AppConfigValue::Number(number)) => *number as i64,
        _ => default,
    };
    let default = GiftLimits::default();
    let pinned = number("stargifts_pinned_to_top_limit", default.pinned as i64);
    let period = number(
        "stargifts_convert_period_max",
        i64::from(default.convert_period),
    );
    GiftLimits {
        pinned: usize::try_from(pinned).unwrap_or(default.pinned),
        convert_period: i32::try_from(period).unwrap_or(default.convert_period),
        stars_min: number("stars_stargift_resale_amount_min", default.stars_min),
        stars_max: number("stars_stargift_resale_amount_max", default.stars_max),
        stars_permille: number(
            "stars_stargift_resale_commission_permille",
            default.stars_permille,
        ),
        nano_ton_min: number("ton_stargift_resale_amount_min", default.nano_ton_min),
        nano_ton_max: number("ton_stargift_resale_amount_max", default.nano_ton_max),
        nano_ton_permille: number(
            "ton_stargift_resale_commission_permille",
            default.nano_ton_permille,
        ),
    }
}

/// `stars_paid_reaction_amount_max`: the most Stars of one reaction (`kMaxPerReactionFallback`).
#[must_use]
pub fn paid_reaction_max(values: &BTreeMap<String, AppConfigValue>) -> PaidReactionConfig {
    match values.get("stars_paid_reaction_amount_max") {
        Some(AppConfigValue::Number(max)) => PaidReactionConfig::new(*max as i32),
        _ => PaidReactionConfig::default(),
    }
}

/// `topics_pinned_limit` (`Data::Forum::pinnedLimit` in `data/data_forum.cpp`).
fn topics_pinned_limit(values: &BTreeMap<String, AppConfigValue>) -> usize {
    match values.get("topics_pinned_limit") {
        Some(AppConfigValue::Number(limit)) if *limit >= 1.0 => *limit as usize,
        _ => TOPICS_PINNED_LIMIT,
    }
}

/// How many topics may be pinned while the server has not told.
pub(crate) const TOPICS_PINNED_LIMIT: usize = 5;

/// `revoke_time_limit`, `revoke_pm_time_limit` and `revoke_pm_inbox` of `help.getConfig`.
fn revoke_limits(config: &tg_tl::types::Config) -> RevokeLimits {
    RevokeLimits {
        time_limit: config.revoke_time_limit,
        private_time_limit: config.revoke_pm_time_limit,
        private_inbox: config.revoke_pm_inbox,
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

impl LiveSession {
    fn config_value(&self, key: &str) -> Option<AppConfigValue> {
        self.cache.lock().ok()?.app_config.get(key).cloned()
    }

    /// A text of the app config (`AppConfig::get<QString>`); `None` until it is there.
    pub(crate) fn config_text(&self, key: &str) -> Option<String> {
        match self.config_value(key) {
            Some(AppConfigValue::String(text)) => Some(text),
            _ => None,
        }
    }

    /// A list of texts of the app config (`AppConfig::get<std::vector<QString>>`).
    pub(crate) fn config_texts(&self, key: &str) -> Option<Vec<String>> {
        let Some(AppConfigValue::Array(list)) = self.config_value(key) else {
            return None;
        };
        list.into_iter()
            .map(|value| match value {
                AppConfigValue::String(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    /// A number of the app config, or `default`.
    pub(crate) fn config_number(&self, key: &str, default: f64) -> f64 {
        match self.config_value(key) {
            Some(AppConfigValue::Number(number)) => number,
            _ => default,
        }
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
    let cache = Arc::downgrade(&live.cache);
    let transcribes = Arc::downgrade(&live.transcribes);
    handle.spawn(async move {
        let mut updates = updates;
        let mut config = AppConfigSync::default();
        loop {
            // The caller decides when to ask, so every refresh is due.
            if let Err(err) = config.refresh(&rpc, 1, true).await {
                debug!("app config not loaded: {err}");
            }
            let limits = match rpc.invoke(&tg_tl::functions::help::GetConfig).await {
                Ok(tl_enums::Config::Config(server)) => {
                    if let Some(bridge) = bridge.upgrade() {
                        let quick = server.reactions_default.as_ref();
                        crate::compose_extras::take_default_reaction(&bridge, quick);
                    }
                    Some(revoke_limits(&server))
                }
                Err(err) => {
                    debug!("server config not loaded: {err}");
                    None
                }
            };
            if let (Some(limits), Some(cache)) = (limits, cache.upgrade())
                && let Ok(mut cache) = cache.lock()
            {
                cache.revoke_limits = limits;
            }
            let ignored = ignored_restriction_reasons(&config.values);
            let (Some(session), Some(bridge)) = (session.upgrade(), bridge.upgrade()) else {
                return;
            };
            let loaded = config.hash != 0 || !config.values.is_empty();
            if loaded {
                let mut session = session.write().await;
                session.set_topics_min_members(topics_min_members(&config.values));
                let mut changed = session.set_ignored_restriction_reasons(ignored);
                changed |= session.set_premium_blocked(premium_blocked(&config.values));
                changed |= session
                    .set_shows_edit_dates(yes(&config.values, "message_primary_edited_date"));
                drop(session);
                if let Some(cache) = cache.upgrade()
                    && let Ok(mut cache) = cache.lock()
                {
                    cache.message_prices = message_prices(&config.values);
                    cache.app_config = config.values.clone();
                    cache.gift_limits = gift_limits(&config.values);
                    cache.paid_reactions = paid_reaction_max(&config.values);
                    cache.topics_pinned_limit = topics_pinned_limit(&config.values);
                    cache.age_check = yes(&config.values, "need_age_video_verification");
                }
                if let Some(transcribes) = transcribes.upgrade()
                    && let Ok(mut state) = transcribes.lock()
                {
                    state.read_app_config(&config.values);
                }
                if changed {
                    bridge.mark_views_changed();
                    bridge.notify_ui();
                }
            }
            // An hour has gone by: the colours of names are due, too (`follow_peer_colors`).
            bridge.notify_ui();
            let asked = bridge.app_config_asked.clone();
            drop((session, bridge));

            let next = tokio::time::sleep(Duration::from_millis(APP_CONFIG_REFRESH_MS));
            tokio::pin!(next);
            loop {
                let Some(rx) = updates.as_mut() else {
                    tokio::select! {
                        () = &mut next => {}
                        () = asked.notified() => {}
                    }
                    break;
                };
                tokio::select! {
                    () = &mut next => break,
                    () = asked.notified() => break,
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
    fn reads_what_a_message_costs() {
        let values = BTreeMap::from([
            (
                "stars_paid_messages_available".to_owned(),
                AppConfigValue::Bool(true),
            ),
            (
                "stars_paid_message_amount_max".to_owned(),
                AppConfigValue::Number(500.0),
            ),
            (
                "stars_usd_withdraw_rate_x1000".to_owned(),
                AppConfigValue::Number(1500.0),
            ),
        ]);
        let prices = message_prices(&values);
        assert!(prices.available && !prices.free_for_all);
        assert_eq!((prices.max, prices.commission_permille), (500, 850));
        assert!((prices.cents_per_star - 1.5).abs() < 1e-9);
        assert_eq!(message_prices(&BTreeMap::new()), MessagePrices::default());
    }

    #[test]
    fn reads_how_many_stars_a_reaction_may_have() {
        let key = "stars_paid_reaction_amount_max".to_owned();
        let values = BTreeMap::from([(key, AppConfigValue::Number(2_500.0))]);
        assert_eq!(paid_reaction_max(&values).max_per_reaction, 2_500);
        assert_eq!(paid_reaction_max(&BTreeMap::new()).max_per_reaction, 10_000);
    }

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
    fn premium_is_sold_only_where_the_server_says_so() {
        let key = "premium_purchase_blocked".to_owned();
        let blocked = |value| premium_blocked(&BTreeMap::from([(key.clone(), value)]));
        assert!(!blocked(AppConfigValue::Bool(false)));
        assert!(blocked(AppConfigValue::Bool(true)));
        assert!(premium_blocked(&BTreeMap::new()));
    }

    #[test]
    fn reads_how_many_members_topics_need() {
        let key = "forum_upgrade_participants_min".to_owned();
        let values = BTreeMap::from([(key, AppConfigValue::Number(2.0))]);
        assert_eq!(topics_min_members(&values), 2);
        assert_eq!(topics_min_members(&BTreeMap::new()), 200);
    }
}
