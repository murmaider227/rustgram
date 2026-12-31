//! A poll of the session as the bubble shows it (`HistoryView::Poll::updateTexts`).

use tg_app_core::history::backend::{HistoryMedia, PollAttachment, PollOption};
use tg_data::{PollData, Session};

use crate::convert::from_data_peer;

/// How many of the last voters are shown (`kShowRecentVotersCount`).
const RECENT_VOTERS: usize = 3;

/// What `poll` shows. `media` is what stands above the question, as media of a bubble.
pub(crate) fn poll_attachment(
    session: &Session,
    poll: &PollData,
    media: Option<HistoryMedia>,
) -> PollAttachment {
    let options = poll
        .answers
        .iter()
        .map(|answer| {
            let mut results = poll.results.results.iter();
            let tally = results.find(|result| result.option == answer.option);
            PollOption {
                text: answer.text.text.clone(),
                votes: tally.map_or(0, |t| t.voters.max(0) as u32),
                chosen: tally.is_some_and(|t| t.chosen),
                correct: tally.is_some_and(|t| t.correct),
            }
        })
        .collect();
    let recent_voters = poll
        .results
        .recent_voters
        .iter()
        .filter_map(|&id| {
            let name = session.peer(id)?.name().to_owned();
            Some((from_data_peer(id), name))
        })
        .take(RECENT_VOTERS)
        .collect();
    PollAttachment {
        question: poll.question.text.clone(),
        is_quiz: poll.quiz,
        is_anonymous: !poll.public_voters,
        multiple_choice: poll.multiple_choice,
        closed: poll.closed,
        options,
        total_voters: poll.results.total_voters.unwrap_or(0).max(0) as u32,
        explanation: poll.results.solution.as_ref().map(|s| s.text.clone()),
        sending: (0..poll.answers.len())
            .filter(|&at| poll.sending.contains(&poll.answers[at].option))
            .collect(),
        recent_voters,
        closes_at: poll.close_date.filter(|&at| at > 0).map(i64::from),
        hides_results: poll.hides_results && !poll.creator,
        media: media
            .filter(|media| {
                matches!(
                    media,
                    HistoryMedia::Photo(_)
                        | HistoryMedia::Video(_)
                        | HistoryMedia::Sticker(_)
                        | HistoryMedia::Document(_)
                        | HistoryMedia::Location(_)
                )
            })
            .map(Box::new),
    }
}
