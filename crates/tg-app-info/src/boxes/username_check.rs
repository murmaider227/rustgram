//! Asks whether a name is free while someone types it (`UsernameEditor::check`,
//! `EditPeerTypeBox` `checkUsernameAvailability`): the window does not wait, and one question is on
//! its way at a time, so only the last name of someone who types fast is asked for.

use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::later::Loading;
use tg_app_core::info::values::{UsernameAvailability, validate_username_syntax};
use tg_app_core::stand_in::types::PeerId;

/// The question of one field. A copy of the field has nothing asked.
#[derive(Debug, Clone, Default)]
pub struct UsernameCheck {
    /// The name the last question was about.
    asked: Option<String>,
    loading: Loading<UsernameAvailability>,
}

impl UsernameCheck {
    /// `name` was typed: what is known about it at once. [`UsernameAvailability::Empty`], which
    /// shows nothing, while the server is asked.
    pub fn ask(
        &mut self,
        name: &str,
        peer: Option<PeerId>,
        backend: &dyn InfoBackend,
    ) -> UsernameAvailability {
        let syntax = validate_username_syntax(name);
        if syntax != UsernameAvailability::Available {
            // An answer to the name before is not wanted.
            self.asked = None;
            return syntax;
        }
        self.answer(name, peer, backend)
            .unwrap_or(UsernameAvailability::Empty)
    }

    /// The answer to the last question, when it is about `name`; asks when it was about another
    /// name.
    pub fn answer(
        &mut self,
        name: &str,
        peer: Option<PeerId>,
        backend: &dyn InfoBackend,
    ) -> Option<UsernameAvailability> {
        if let Some(answer) = self.loading.take(backend)
            && self.asked.as_deref() == Some(name)
        {
            return Some(answer);
        }
        if self.loading.is_waiting()
            || self.asked.as_deref() == Some(name)
            || validate_username_syntax(name) != UsernameAvailability::Available
        {
            return None;
        }
        self.asked = Some(name.to_owned());
        let asked = name.to_owned();
        self.loading
            .start(backend, move |backend| backend.check_username(&asked, peer));
        self.loading.take(backend)
    }
}
