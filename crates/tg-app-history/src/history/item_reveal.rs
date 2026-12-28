//! New messages at the end of the chat push the others up instead of being there at once
//! (`HistoryWidget::startItemRevealAnimations`, `revealItemsCallback`).

use tg_app_core::stand_in::types::MsgId;

/// `st::itemRevealDuration`
const REVEAL_MS: f64 = 150.0;

/// The messages that are being revealed.
#[derive(Debug, Default)]
pub(crate) struct RevealedItems {
    /// With the time their first frame was painted.
    items: Vec<(MsgId, Option<i64>)>,
}

impl RevealedItems {
    /// A message came at the end while that was on the screen.
    pub fn add(&mut self, id: MsgId) {
        self.items.push((id, None));
    }

    /// The message sent as `local` is `sent` now.
    pub fn replace(&mut self, local: MsgId, sent: MsgId) {
        for (id, _) in &mut self.items {
            if *id == local {
                *id = sent;
            }
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn ids(&self) -> impl Iterator<Item = MsgId> + '_ {
        self.items.iter().map(|(id, _)| *id)
    }

    /// Where the messages above and the new ones are now. `heights` has the height of those that
    /// are in the list; without `animated` they are there at once.
    pub fn step(&mut self, animated: bool, now_ms: i64, heights: &[(MsgId, i32)]) -> Reveal {
        if !animated {
            self.items.clear();
        }
        let (mut hidden, mut all) = (0.0, 0.0);
        self.items.retain_mut(|(id, started)| {
            let Some((_, height)) = heights.iter().find(|(known, _)| known == id) else {
                return false;
            };
            let passed = (now_ms - *started.get_or_insert(now_ms)) as f64 / REVEAL_MS;
            if passed >= 1.0 {
                return false;
            }
            let height = f64::from(*height);
            all += height;
            // `anim::easeOutQuint`
            hidden += height * (1.0 - passed.max(0.0)).powi(5);
            true
        });
        Reveal {
            hidden: hidden.round() as i32,
            shown: if all > 0.0 {
                (1.0 - hidden / all) as f32
            } else {
                1.0
            },
        }
    }
}

/// One frame of the reveal.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Reveal {
    /// How far the messages above still are from their place, downwards.
    pub hidden: i32,
    /// Opacity of the new messages.
    pub shown: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_there_moves_up_by_the_height_of_the_new_message() {
        let mut items = RevealedItems::default();
        items.add(MsgId(-1));
        let at = |items: &mut RevealedItems, now_ms, id| {
            items.step(true, now_ms, &[(MsgId(id), 40)]).hidden
        };
        assert_eq!(at(&mut items, 1_000, -1), 40);
        let middle = at(&mut items, 1_040, -1);
        assert!((1..40).contains(&middle), "{middle}");
        // The server's answer does not start it again.
        items.replace(MsgId(-1), MsgId(7));
        assert!(at(&mut items, 1_060, 7) < middle);
        assert_eq!(at(&mut items, 1_150, 7), 0);
        assert_eq!(items.ids().count(), 0);

        items.add(MsgId(8));
        assert_eq!(items.step(false, 2_000, &[(MsgId(8), 40)]).hidden, 0);
    }
}
