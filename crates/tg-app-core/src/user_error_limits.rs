//! The Premium limit boxes a failed request opens (`boxes/premium_limits_box.cpp`, TGB-2978):
//! title, the limit sentences with their bold counts, and the buttons of `SimpleLimitBox`
//! ("Increase Limit" + "Cancel" for a free account, "OK" for a Premium one).

use tg_lang::tr;
use tg_payments::premium::PremiumLimits;
use tg_ui::text::RichText;

/// Which limit box a failure opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitBoxKind {
    /// `ChannelsLimitBox` (`premium_limits_box.cpp:544-628`): `CHANNELS_TOO_MUCH`.
    Channels,
    /// `FilterChatsLimitBox` (`premium_limits_box.cpp:695-738`): `FILTER_INCLUDE_TOO_MUCH`.
    FilterChats,
    /// `ShareableFiltersLimitBox` (`premium_limits_box.cpp:826-868`): `CHATLISTS_TOO_MUCH`.
    ShareableFilters,
    /// `FilterLinksLimitBox` (`premium_limits_box.cpp:740-783`): `INVITES_TOO_MUCH`.
    FilterLinks,
    /// `SimplePinsLimitBox`: no more chats can be pinned.
    Pins(PinsLimit),
}

/// Where chats are pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinsPlace {
    /// `PinsLimitBox`.
    Main,
    /// `FolderPinsLimitBox`.
    Archive,
    /// `FilterPinsLimitBox`.
    ChatFolder,
}

/// How many chats can be pinned (`Data::PremiumLimits`), and how many are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinsLimit {
    /// Where.
    pub place: PinsPlace,
    /// For an account without Premium.
    pub ordinary: usize,
    /// For one with it.
    pub premium: usize,
    /// How many are taken.
    pub taken: usize,
}

impl PinsLimit {
    /// The limits of `place` out of the app config (`appConfigLimit`).
    #[must_use]
    pub fn new(place: PinsPlace, taken: usize, config: impl Fn(&str, i32) -> i32) -> Self {
        let (ordinary, premium) = match place {
            PinsPlace::Main => (
                config("dialogs_pinned_limit_default", 5),
                config("dialogs_pinned_limit_premium", 10),
            ),
            PinsPlace::Archive => (
                config("dialogs_folder_pinned_limit_default", 100),
                config("dialogs_folder_pinned_limit_premium", 200),
            ),
            PinsPlace::ChatFolder => (
                config("dialog_filters_chats_limit_default", 100),
                config("dialog_filters_chats_limit_premium", 200),
            ),
        };
        let count = |limit| usize::try_from(limit).unwrap_or(0);
        Self {
            place,
            ordinary: count(ordinary),
            premium: count(premium),
            taken,
        }
    }

    /// The box when `more` do not fit any more.
    #[must_use]
    pub fn refusal(self, more: usize, is_premium: bool) -> Option<LimitBoxKind> {
        let limit = if is_premium {
            self.premium
        } else {
            self.ordinary
        };
        (more > 0 && self.taken + more > limit).then_some(LimitBoxKind::Pins(self))
    }
}

/// `InfographicDescriptor`: the picture over the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitPicture {
    /// The number in the bubble.
    pub current: i32,
    /// The number at the right of the line; `None`: Premium is not sold, there is no line.
    pub premium: Option<i32>,
    /// The icon in the bubble.
    pub icon: LimitIcon,
}

/// The icon of a [`LimitPicture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitIcon {
    /// `premiumIconGroups`.
    Groups,
    /// `premiumIconChats`.
    Chats,
    /// `premiumIconFolders`.
    Folders,
    /// `premiumIconPins`.
    Pins,
}

/// What a limit box shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitBoxContent {
    /// Box title.
    pub title: String,
    /// Box text, with the bold counts of `tr::rich`.
    pub text: RichText,
    /// `LimitsPremiumRef(refAddition)` for the "Increase Limit" button; `None` for a Premium
    /// account, which gets a single "OK".
    pub increase_ref: Option<String>,
    /// The bubble and the line over the text.
    pub picture: LimitPicture,
}

/// `Data::PremiumLimits` value for an app-config key: the override, else tdesktop's default.
fn limit(limits: &PremiumLimits, key: &str, fallback: i32) -> i32 {
    limits.overrides.get(key).copied().unwrap_or(fallback)
}

/// A `tr::rich` phrase as rich text: `**bold**` markers become bold spans.
#[must_use]
pub fn rich_from_marked(marked: &str) -> RichText {
    let mut rich = RichText::new();
    for (i, part) in marked.split("**").enumerate() {
        rich = if i % 2 == 1 {
            rich.push_bold(part)
        } else {
            rich.push_plain(part)
        };
    }
    rich
}

/// The title, text and buttons of `kind` for a free (`is_premium == false`) or Premium
/// account. Without `premium_possible` (`session->premiumPossible()`: Premium is not sold) nothing
/// is said of it and nothing offered.
#[must_use]
pub fn limit_box_content(
    kind: LimitBoxKind,
    is_premium: bool,
    premium_possible: bool,
) -> LimitBoxContent {
    let offered = !is_premium && premium_possible;
    let limits = PremiumLimits::new(is_premium);
    let (title, first, second, ref_addition, icon, (current, premium)) = match kind {
        LimitBoxKind::Channels => {
            let current = if is_premium {
                limit(&limits, "channels_limit_premium", 1000)
            } else {
                limit(&limits, "channels_limit_default", 500)
            };
            let premium = limit(&limits, "channels_limit_premium", 1000);
            (
                tr::lng_channels_limit_title(),
                tr::lng_channels_limit1(current),
                // The channels box always has a second sentence.
                Some(if offered {
                    tr::lng_channels_limit2(premium)
                } else {
                    tr::lng_channels_limit2_final()
                }),
                "channels",
                LimitIcon::Groups,
                (current, premium),
            )
        }
        LimitBoxKind::FilterChats => {
            let premium = limit(&limits, "dialog_filters_chats_limit_premium", 200);
            let current = if is_premium {
                premium
            } else {
                limit(&limits, "dialog_filters_chats_limit_default", 100)
            };
            (
                tr::lng_filter_chats_limit_title(),
                tr::lng_filter_chats_limit1(current),
                offered.then(|| tr::lng_filter_chats_limit2(premium)),
                "dialog_filters_chats",
                LimitIcon::Chats,
                (current, premium),
            )
        }
        LimitBoxKind::ShareableFilters => {
            let premium = limit(&limits, "chatlists_joined_limit_premium", 20);
            let current = if is_premium {
                premium
            } else {
                limit(&limits, "chatlists_joined_limit_default", 2)
            };
            (
                tr::lng_filter_shared_limit_title(),
                tr::lng_filter_shared_limit1(current),
                offered.then(|| tr::lng_filter_shared_limit2(premium)),
                "chatlists_joined",
                LimitIcon::Folders,
                (current, premium),
            )
        }
        LimitBoxKind::FilterLinks => {
            let premium = limit(&limits, "chatlist_invites_limit_premium", 20);
            let current = if is_premium {
                premium
            } else {
                limit(&limits, "chatlist_invites_limit_default", 3)
            };
            (
                tr::lng_filter_links_limit_title(),
                tr::lng_filter_links_limit1(current),
                offered.then(|| tr::lng_filter_links_limit2(premium)),
                "chatlist_invites",
                LimitIcon::Chats,
                (current, premium),
            )
        }
        LimitBoxKind::Pins(pins) => {
            let count = |count: usize| i32::try_from(count).unwrap_or(i32::MAX);
            let premium = count(pins.premium);
            let current = if is_premium {
                premium
            } else {
                count(pins.ordinary)
            };
            let taken = pins.taken.max(pins.ordinary).min(pins.premium);
            (
                tr::lng_filter_pin_limit_title(),
                tr::lng_filter_pin_limit1(current),
                offered.then(|| tr::lng_filter_pin_limit2(premium)),
                match pins.place {
                    PinsPlace::Main => "dialog_pinned",
                    PinsPlace::Archive => "dialogs_folder_pinned",
                    PinsPlace::ChatFolder => "dialog_filters_pinned",
                },
                LimitIcon::Pins,
                (count(taken), premium),
            )
        }
    };
    let marked = match second {
        Some(second) => format!("{first} {second}"),
        None => first,
    };
    LimitBoxContent {
        title,
        text: rich_from_marked(&marked),
        increase_ref: offered.then(|| format!("double_limits__{ref_addition}")),
        picture: LimitPicture {
            current,
            premium: premium_possible.then_some(premium),
            icon,
        },
    }
}
