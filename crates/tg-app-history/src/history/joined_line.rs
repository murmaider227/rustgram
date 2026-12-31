//! The line "{who} added you to this channel" among the messages. The server has no such message:
//! its place follows from its date, wherever the loaded part of the chat has it.
//!
//! Port of `History::checkLocalMessages`, `insertJoinedMessage` and `insertMessageToBlocks`
//! (`history/history.cpp`).

use super::*;

impl HistoryInnerWidget {
    /// Shows `line` where its date belongs, or takes it away. Call it every frame with what the
    /// session knows; nothing happens while the line is in its place.
    pub fn place_joined_line(&mut self, line: Option<HistoryMessage>, peer_kind: PeerKind) {
        if self.is_loading_peer() || self.first_page_missing() {
            return;
        }
        let shown = self
            .messages
            .iter()
            .position(|m| m.id == MsgId::JOINED_LINE);
        let wanted = line.and_then(|line| Some((self.joined_line_index(line.date_unix)?, line)));
        match (shown, &wanted) {
            (None, None) => return,
            (Some(at), Some((index, line))) if at == *index && self.messages[at] == *line => return,
            _ => {}
        }
        let is_at_bottom = !self.scrolled_up && self.list.loaded_at_bottom;
        let anchor = self.surviving_anchor(|id| id != MsgId::JOINED_LINE);
        if shown.is_some() {
            self.remove_messages(&[MsgId::JOINED_LINE], peer_kind);
        }
        if let Some((index, line)) = wanted {
            self.forget_layout_above(index);
            if let Some(next) = self.messages.get(index) {
                self.layout_cache.remove(&next.id);
            }
            self.insert_at(index, line, matches!(peer_kind, PeerKind::Group));
            self.update_date_and_unread_heights();
        }
        if is_at_bottom {
            self.pending_scroll_to_bottom = true;
        } else {
            self.restore_scroll_state(anchor);
        }
    }

    /// Where a line of `date` stands among the other messages; `None` when that part of the chat is
    /// not loaded.
    fn joined_line_index(&self, date: i32) -> Option<usize> {
        let others: Vec<i32> = self
            .messages
            .iter()
            .filter(|m| m.id != MsgId::JOINED_LINE)
            .map(|m| m.date_unix)
            .collect();
        let after_first = self.list.loaded_at_top || *others.first()? <= date;
        let before_last = self.list.loaded_at_bottom || *others.last()? > date;
        // After the last message that is not newer.
        let last = others.iter().rposition(|&other| other <= date);
        (after_first && before_last).then(|| last.map_or(0, |last| last + 1))
    }
}
