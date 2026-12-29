//! Albums and scheduled media sent without waiting on the UI thread (TGB-3130).
//!
//! tdesktop creates one local item per file of an album, all with the album's `groupId`, and
//! queues every file on the `Uploader` (`ApiWrap::sendFiles`, `apiwrap.cpp:4396-4466`). Each
//! uploaded file goes through `messages.uploadMedia` (`uploadAlbumMedia`, `apiwrap.cpp:5275`)
//! into the `SendingAlbum` (`sendAlbumWithUploaded`, `apiwrap.cpp:5588`), and once every file
//! still in the album has its media, `sendAlbumIfReady` (`apiwrap.cpp:5621-5735`) sends one
//! `messages.sendMultiMedia`, or `messages.sendMedia` when a single file is left, or nothing
//! when none is. A cancelled file leaves the album and its local item is destroyed
//! (`cancelLocalItem` -> `sendAlbumWithCancelled`, `apiwrap.cpp:4525-4530`, `5603-5619`); a
//! failed `messages.sendMultiMedia` fails every item (`sendMessageFail` per item,
//! `apiwrap.cpp:5725-5730`).
//!
//! Here the album takes one place in the ordered media queue of
//! [`crate::optimistic_send::OptimisticSends::begin_media_send`] (TGB-3168): it starts after
//! the media sent before it and the media sent after it wait for its `messages.sendMultiMedia`.
//! Every file gets its pending bubble at once and its own row in the uploads bar (so each can
//! be cancelled, like tdesktop's per-item cancel); the next history drain turns the bubbles into
//! the server messages ([`crate::optimistic_send::SendResolution`]).
//!
//! One difference: when a file's upload fails, tdesktop leaves that item with a failed upload
//! and the album waits until the user deletes it (`uploadAlbumMedia`'s empty `failed`). That
//! would hold the ordered queue for ever, so the album fails as a whole instead, the way a
//! failed `messages.sendMultiMedia` fails it.
//!
//! A scheduled send (album or single file) belongs in the scheduled section, not the history:
//! it waits there ([`crate::section_sends`]) and runs in the same queue. What was not sent is named
//! after the next start.

use tg_app_core::history::pending_sends::SendPlace;

use super::*;
use crate::background_sends::SectionRequest;

/// One file of an album sent through [`LiveSession::send_album_queued`].
pub(crate) struct QueuedAlbumItem {
    /// The file and how it is sent.
    pub media: OutgoingMedia,
    /// Its own caption (else the album caption goes on the first file).
    pub caption: Option<TextWithEntities>,
    /// What its pending bubble shows.
    pub shown: HistoryMedia,
}

/// A file of the album on its way to the server.
struct ItemJob {
    media: OutgoingMedia,
    upload_id: u64,
    random_id: i64,
    cancel: CancelToken,
}

/// The files of an album until it goes to the server (`SendingAlbum`).
pub(super) struct SendingAlbum {
    items: Mutex<Option<Vec<SendingItem>>>,
}

struct SendingItem {
    local_id: DataMsgId,
    cancel: CancelToken,
    caption: TextWithEntities,
}

impl SendingAlbum {
    /// `SendingAlbum::removeItem`: takes the file `local_id` out. Its caption goes to the next
    /// file when it was the first one, which is returned with its new caption. An error when the
    /// album is on its way to the server already.
    fn remove_item(
        &self,
        local_id: DataMsgId,
    ) -> Result<Option<(DataMsgId, TextWithEntities)>, AlbumSent> {
        let mut items = self
            .items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let items = items.as_mut().ok_or(AlbumSent)?;
        let mut left = items.iter_mut().filter(|item| !item.cancel.is_cancelled());
        let Some(first) = left.next() else {
            return Ok(None);
        };
        if first.local_id != local_id {
            if let Some(item) = left.find(|item| item.local_id == local_id) {
                item.cancel.cancel();
            }
            return Ok(None);
        }
        first.cancel.cancel();
        let caption = std::mem::take(&mut first.caption);
        let Some(next) = left.next().filter(|_| !caption.text.is_empty()) else {
            return Ok(None);
        };
        if !next.caption.text.is_empty() {
            next.caption.append_char('\n');
        }
        next.caption.append(caption);
        Ok(Some((next.local_id, next.caption.clone())))
    }

    /// The caption of each file that is left, `None` for a cancelled one. From here on nothing
    /// can be taken out (`album->sent`).
    fn close(&self) -> Vec<Option<TextWithEntities>> {
        let items = self
            .items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        items
            .unwrap_or_default()
            .into_iter()
            .map(|item| (!item.cancel.is_cancelled()).then_some(item.caption))
            .collect()
    }
}

/// The album went to the server.
struct AlbumSent;

/// The parts of `messages.sendMultiMedia` / `messages.sendMedia` shared by every file.
struct AlbumRequest {
    input_peer: tl_enums::InputPeer,
    reply_to: Option<tl_enums::InputReplyTo>,
    send_as: Option<tl_enums::InputPeer>,
    silent: bool,
    clear_draft: bool,
    invert_media: bool,
    schedule_date: Option<i32>,
    effect: Option<i64>,
    /// Only for a single file.
    suggested_post: Option<tl_enums::SuggestedPost>,
}

/// What became of the album once its place in the queue came.
struct AlbumRun {
    /// Per file: its caption, `None` when it was cancelled before the album was sent.
    captions: Vec<Option<TextWithEntities>>,
    /// The server's answer (`None` when every file was cancelled), or the error.
    result: Result<Option<tl_enums::Updates>, String>,
}

/// A file's local message (none for a scheduled send).
struct LocalItem {
    local_id: DataMsgId,
    random_id: i64,
    caption: TextWithEntities,
    shown: HistoryMedia,
}

/// Takes the file `upload_id` out of what is being sent: its message goes at once, whatever the
/// other files do (`Session::cancelLocalItem`). `false` when it is not being uploaded any more.
pub(super) fn cancel_upload(live: &LiveSession, upload_id: u64) -> bool {
    let state = upload_state_for(live);
    let (peer_id, local_id, next) = {
        let mut guard = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = guard.active_uploads.get_mut(&upload_id) else {
            return false;
        };
        if entry.status.failed || entry.status.cancelled {
            // Only its row in the uploads bar is left.
            entry.status.cancelled = true;
            live.bridge_state().notify_ui();
            return true;
        }
        let local_id = entry.status.msg_id.map(to_data_msg);
        let next = match (&entry.album, local_id) {
            (Some(album), Some(local_id)) => match album.remove_item(local_id) {
                Ok(next) => next,
                Err(AlbumSent) => return false,
            },
            _ => None,
        };
        entry.cancel.cancel();
        entry.status.cancelled = true;
        (entry.status.peer_id, local_id, next)
    };
    if let Some(local_id) = local_id {
        live.take_out_cancelled(peer_id, local_id, next);
    }
    live.bridge_state().mark_views_changed();
    live.bridge_state().notify_ui();
    true
}

impl LiveSession {
    /// The message `local_id` of a cancelled file goes; `next` has the caption of the album now.
    fn take_out_cancelled(
        &self,
        peer_id: PeerId,
        local_id: DataMsgId,
        next: Option<(DataMsgId, TextWithEntities)>,
    ) {
        let in_section = next.as_ref().map(|(id, text)| (from_data_msg(*id), text));
        if self
            .section_sends
            .cancel_message(from_data_msg(local_id), in_section)
        {
            return;
        }
        let peer = to_data_peer(peer_id);
        let next = next.map(|(id, text)| (id, ui_text_to_data_text(&text)));
        self.write_session(move |s| {
            s.delete_messages(peer, &[local_id]);
            if let Some((id, text)) = next
                && let Some(mut first) = s.message(DataFullMsgId::new(peer, id)).cloned()
            {
                if let tg_data::MessageContent::Regular { text: shown, .. } = &mut first.content {
                    *shown = text;
                }
                s.edit_message(first);
            }
        });
        self.sends
            .take_local_media(DataFullMsgId::new(peer, local_id));
        self.sends.push_resolution(SendResolution {
            peer,
            local_ids: vec![local_id],
            article: false,
            reported: false,
            outcome: Err("upload cancelled".to_owned()),
            sent_ids: vec![None],
            effect_id: None,
            fallback: Vec::new(),
            cancelled: true,
        });
    }

    /// Sends an album the way tdesktop does: a pending bubble for every file at once (the
    /// first one is returned, the others come with the next history drain), the uploads and
    /// one `messages.sendMultiMedia` in the background, in order with the other media sends.
    pub(crate) fn send_album_queued(
        &self,
        peer_id: PeerId,
        mut items: Vec<QueuedAlbumItem>,
        options: SendMediaOptions,
    ) -> Result<HistoryMessage, String> {
        if items.is_empty() {
            return Err("Album must contain at least one item.".to_owned());
        }
        if options.suggest.is_some() && items.len() > 1 {
            // `messages.sendMultiMedia` has no place for it.
            return Err("An album can't be a suggested post.".to_owned());
        }
        let section = section_place(peer_id, options.thread, options.schedule_date);
        // A single file is not an album (`apiwrap.cpp:5660`).
        if items.len() == 1 && section.is_none() {
            let item = items.remove(0);
            let mut single = options;
            if let Some(caption) = item.caption {
                single.caption = caption;
            }
            return self.send_uploaded_media_queued(peer_id, item.media, single, item.shown);
        }

        let (target, reply_to) = self.media_destination(peer_id, &options)?;
        let input_peer = resolve_input_peer_sync(self, target)
            .ok_or_else(|| "Peer not found in session.".to_owned())?;
        let send_as = options
            .send_as
            .and_then(|pid| resolve_input_peer_sync(self, pid));

        // `SendingAlbum`: the album caption goes on the first file unless files have their own.
        let has_per_item_caption = items.iter().any(|i| i.caption.is_some());
        let captions: Vec<TextWithEntities> = items
            .iter_mut()
            .enumerate()
            .map(|(idx, item)| match item.caption.take() {
                Some(caption) => caption,
                None if !has_per_item_caption && idx == 0 => options.caption.clone(),
                None => TextWithEntities::default(),
            })
            .collect();
        let local_ids: Vec<DataMsgId> = items.iter().map(|_| self.sends.next_local_id()).collect();
        let cancels: Vec<CancelToken> = items.iter().map(|_| CancelToken::new()).collect();
        let sending = std::iter::zip(&local_ids, &cancels).zip(&captions);
        let sending = sending.map(|((&local_id, cancel), caption)| SendingItem {
            local_id,
            cancel: cancel.clone(),
            caption: caption.clone(),
        });
        let album = Arc::new(SendingAlbum {
            items: Mutex::new(Some(sending.collect())),
        });

        // Every file gets its own row in the uploads bar and its own cancel.
        let state = upload_state_for(self);
        let mut jobs = Vec::with_capacity(items.len());
        let mut shown = Vec::with_capacity(items.len());
        {
            let mut guard = state
                .lock()
                .map_err(|_| "upload state lock poisoned".to_owned())?;
            for ((item, &local_id), cancel) in items.into_iter().zip(&local_ids).zip(cancels) {
                let upload_id = guard.next_upload_id;
                guard.next_upload_id = guard.next_upload_id.wrapping_add(1);
                let random_id = guard.next_random_id();
                let total_bytes = item.media.total_upload_bytes();
                if total_bytes > 0 {
                    guard.active_uploads.insert(
                        upload_id,
                        TrackedMediaUpload {
                            status: MediaUploadStatus {
                                upload_id,
                                peer_id,
                                file_name: item.media.display_name(),
                                uploaded_bytes: 0,
                                total_bytes,
                                failed: false,
                                cancelled: false,
                                msg_id: Some(from_data_msg(local_id)),
                            },
                            cancel: cancel.clone(),
                            album: Some(Arc::clone(&album)),
                        },
                    );
                }
                shown.push(item.shown);
                jobs.push(ItemJob {
                    media: item.media,
                    upload_id,
                    random_id,
                    cancel,
                });
            }
        }

        let data_peer = to_data_peer(peer_id);
        let locals: Vec<LocalItem> = jobs
            .iter()
            .zip(local_ids)
            .zip(captions)
            .zip(shown)
            .map(|(((job, local_id), caption), shown)| LocalItem {
                local_id,
                random_id: job.random_id,
                caption,
                shown,
            })
            .collect();
        let request = AlbumRequest {
            input_peer,
            reply_to,
            send_as,
            silent: options.silent,
            clear_draft: options.clear_draft,
            invert_media: options.invert_media,
            schedule_date: options.schedule_date,
            effect: options.effect_id.map(|id| id as i64),
            suggested_post: options
                .suggest
                .as_ref()
                .map(crate::layer233_extras::suggest_options_to_tl),
        };
        if let Some(place) = section {
            return self.queue_section_files(
                target,
                place,
                &options,
                locals,
                (jobs, album),
                request,
            );
        }
        let returned = match self.store_album_locals(data_peer, &locals, &options) {
            Some(pending) => pending,
            None => {
                for job in &jobs {
                    finish_tracked_upload(&state, job.upload_id, Some("not stored"));
                }
                return Err("sent album was not stored in session".to_owned());
            }
        };
        self.bridge_state().notify_ui();

        let live = self.clone();
        let runtime = Arc::clone(self.runtime());
        let cfg = effective_upload_config(self);
        let bridge = Arc::clone(self.bridge_state());
        let effect_id = options.effect_id;
        let silent = options.silent;
        let upload_ids: Vec<u64> = jobs.iter().map(|job| job.upload_id).collect();
        let progress_state = Arc::clone(&state);
        let finish = move |run: AlbumRun| {
            finish_uploads(&state, &upload_ids, &run);
            live.resolve_album(data_peer, peer_id, &locals, &run, silent, effect_id);
            live.bridge_state().mark_views_changed();
            live.bridge_state().notify_ui();
        };
        // Taken here, on the caller's thread, so the queue order is the order of the sends. An album that
        // waits for its turn holds no thread: there are 512, and reading the files needs one too.
        let mut in_flight = self.sends.begin_media_send();
        self.runtime().tokio_handle().spawn(async move {
            in_flight.previous().await;
            let files = (jobs, album.as_ref());
            let run =
                upload_and_send_album(&runtime, request, files, cfg, &progress_state, &bridge);
            let run = run.await;
            let done = tokio::task::spawn_blocking(move || finish(run));
            if done.await.is_err() {
                warn!("a sent album was not put into its chat");
            }
            drop(in_flight);
        });
        Ok(returned)
    }

    /// Sends files into a topic, comments, direct messages or their scheduled messages: the pending
    /// messages wait in [`crate::section_sends`], the uploads run in line with the others.
    fn queue_section_files(
        &self,
        target: PeerId,
        place: SendPlace,
        options: &SendMediaOptions,
        locals: Vec<LocalItem>,
        (jobs, album): (Vec<ItemJob>, Arc<SendingAlbum>),
        request: AlbumRequest,
    ) -> Result<HistoryMessage, String> {
        let random_ids: Vec<i64> = locals.iter().map(|local| local.random_id).collect();
        // One bubble while it is sent, too (`ApiWrap::sendFiles`: `album->groupId`).
        let group_id = (locals.len() > 1).then(|| (locals[0].random_id as u64) | 1);
        let messages: Vec<HistoryMessage> = locals
            .into_iter()
            .map(|local| {
                let mut pending = fallback_sent_history_message(
                    self,
                    target,
                    local.local_id,
                    &local.caption,
                    Some(local.shown),
                    options.silent,
                    options.schedule_date,
                );
                pending.is_sending = true;
                pending.extra.grouped_id = group_id;
                pending
            })
            .collect();
        let runtime = Arc::clone(self.runtime());
        let cfg = effective_upload_config(self);
        let state = upload_state_for(self);
        let bridge = Arc::clone(self.bridge_state());
        // Taken here, on the caller's thread, so the queue order is the order of the sends.
        let mut in_flight = self.sends.begin_media_send();
        let turn = self.submits.turns.outside();
        let answer = async move {
            in_flight.previous().await;
            let upload_ids: Vec<u64> = jobs.iter().map(|job| job.upload_id).collect();
            let files = (jobs, album.as_ref());
            let run = upload_and_send_album(&runtime, request, files, cfg, &state, &bridge).await;
            finish_uploads(&state, &upload_ids, &run);
            drop(in_flight);
            // Without an answer every file was cancelled: the pending messages just go.
            let answer = run
                .result
                .map(|updates| updates.unwrap_or_else(nothing_new));
            take_answer(&runtime, &answer).await;
            (turn, answer)
        };
        let section = SectionRequest {
            kind: SubmitKind::Media,
            place,
            target,
            messages,
            random_ids,
            schedule_date: options.schedule_date,
            suggest: options.suggest.clone(),
        };
        self.queue_section_request(section, answer)
            .into_iter()
            .next()
            .ok_or_else(|| "Album must contain at least one item.".to_owned())
    }

    /// Sends one scheduled file in the media queue without waiting; it is shown in the scheduled section.
    pub(crate) fn send_scheduled_media_queued(
        &self,
        peer_id: PeerId,
        media: OutgoingMedia,
        options: SendMediaOptions,
        shown: HistoryMedia,
    ) -> Result<HistoryMessage, String> {
        let place = section_place(peer_id, options.thread, options.schedule_date)
            .ok_or("the message has no time")?;
        let send = self.prepare_media_send(peer_id, media, &options, CancelToken::new())?;
        let mut pending = fallback_sent_history_message(
            self,
            peer_id,
            self.sends.next_local_id(),
            &options.caption,
            Some(shown),
            options.silent,
            options.schedule_date,
        );
        pending.is_sending = true;
        show_upload_in(&send.state, send.upload_id, to_data_msg(pending.id));
        let section = SectionRequest {
            kind: SubmitKind::Media,
            place,
            target: peer_id,
            messages: vec![pending],
            random_ids: vec![send.random_id],
            schedule_date: options.schedule_date,
            suggest: options.suggest.clone(),
        };
        let runtime = Arc::clone(self.runtime());
        let mut in_flight = self.sends.begin_media_send();
        let turn = self.submits.turns.outside();
        let answer = async move {
            in_flight.previous().await;
            let outcome = send.request.await;
            let error = outcome.as_ref().err().map(String::as_str);
            finish_tracked_upload(&send.state, send.upload_id, error);
            drop(in_flight);
            let answer = match outcome {
                Err(_) if send.cancel.is_cancelled() => Ok(nothing_new()),
                outcome => outcome.map(|sent| sent.updates),
            };
            take_answer(&runtime, &answer).await;
            (turn, answer)
        };
        self.queue_section_request(section, answer)
            .into_iter()
            .next()
            .ok_or_else(|| "the file was not queued".to_owned())
    }

    /// Stores the local message of every file (one session write) and returns the first one as
    /// its pending bubble shows it.
    fn store_album_locals(
        &self,
        peer: DataPeerId,
        locals: &[LocalItem],
        options: &SendMediaOptions,
    ) -> Option<HistoryMessage> {
        let group_id = (locals.first()?.random_id as u64) | 1;
        let reply_to = options.reply_to.map(to_data_msg);
        let reply_quote = options.reply_quote.clone();
        let silent = options.silent;
        let effect_id = options.effect_id;
        let rows: Vec<(DataMsgId, i64, tg_data::TextWithEntities)> = locals
            .iter()
            .map(|l| (l.local_id, l.random_id, ui_text_to_data_text(&l.caption)))
            .collect();
        for local in locals {
            self.sends.set_local_media(
                DataFullMsgId::new(peer, local.local_id),
                local.shown.clone(),
            );
        }
        let first = DataFullMsgId::new(peer, locals[0].local_id);
        let last = rows.len() - 1;
        let stored = self.write_session(move |s| {
            let self_peer = s.self_peer_id();
            let now = now_unix_i32();
            for (i, (local_id, random_id, caption)) in rows.into_iter().enumerate() {
                let full = DataFullMsgId::new(peer, local_id);
                let mut local =
                    tg_data::Message::new_text(peer, local_id, Some(self_peer), now, caption);
                local
                    .flags
                    .insert(MessageFlags::OUTGOING | MessageFlags::BEING_SENT);
                local.flags.set(MessageFlags::SILENT, silent);
                local.grouped_id = Some(group_id);
                // The effect shows on the album's last message, as the server puts it.
                local.effect_id = (i == last)
                    .then_some(effect_id)
                    .flatten()
                    .map(tg_data::EffectId);
                local.reply_to = local_reply(s, peer, reply_to, reply_quote.as_ref());
                s.register_random_id(random_id, full);
                s.insert_message(local);
            }
            s.message(first).map(|m| message_to_history_message(s, m))
        });
        match stored {
            Some(mut pending) => {
                pending.media = Some(locals[0].shown.clone());
                Some(pending)
            }
            None => {
                for local in locals {
                    self.sends
                        .take_local_media(DataFullMsgId::new(peer, local.local_id));
                }
                None
            }
        }
    }

    /// Turns the album's local messages into what happened to them: cancelled files go without
    /// an error, sent ones become the server messages, the others are marked failed.
    fn resolve_album(
        &self,
        peer: DataPeerId,
        peer_id: PeerId,
        locals: &[LocalItem],
        run: &AlbumRun,
        silent: bool,
        effect_id: Option<u64>,
    ) {
        // Those of cancelled files went when they were cancelled ([`cancel_upload`]).
        let gone: Vec<i64> = std::iter::zip(locals, &run.captions)
            .filter_map(|(l, caption)| caption.is_none().then_some(l.random_id))
            .collect();
        if !gone.is_empty() {
            self.write_session(move |s| {
                for random_id in gone {
                    s.unregister_random_id(random_id);
                }
            });
        }
        let others: Vec<(&LocalItem, &TextWithEntities)> = std::iter::zip(locals, &run.captions)
            .filter_map(|(l, caption)| Some((l, caption.as_ref()?)))
            .collect();
        if others.is_empty() {
            return;
        }

        match &run.result {
            Ok(Some(updates)) => {
                let sent = &others;
                self.apply_updates_to_session(updates);
                let random_ids: Vec<i64> = sent.iter().map(|(l, _)| l.random_id).collect();
                let sent_ids = server_ids_by_random_id(updates, &random_ids);
                // A server message that did not replace its local one through
                // `updateMessageID` still replaces it on screen.
                let gone: Vec<(DataMsgId, i64)> = sent
                    .iter()
                    .map(|(l, _)| (l.local_id, l.random_id))
                    .collect();
                self.write_session(move |s| {
                    for (local_id, random_id) in gone {
                        s.unregister_random_id(random_id);
                        s.delete_messages(peer, &[local_id]);
                    }
                });
                let fallback = sent
                    .iter()
                    .zip(&sent_ids)
                    .map(|((l, caption), id)| {
                        self.sends
                            .take_local_media(DataFullMsgId::new(peer, l.local_id));
                        Some(fallback_sent_history_message(
                            self,
                            peer_id,
                            id.unwrap_or(DataMsgId(0)),
                            caption,
                            Some(l.shown.clone()),
                            silent,
                            None,
                        ))
                    })
                    .collect();
                self.sends.push_resolution(SendResolution {
                    peer,
                    local_ids: sent.iter().map(|(l, _)| l.local_id).collect(),
                    outcome: Ok(SendMessageOutcome {
                        messages: Vec::new(),
                        updates: vec![updates.clone()],
                    }),
                    sent_ids,
                    effect_id,
                    fallback,
                    cancelled: false,
                    article: false,
                    reported: false,
                });
            }
            // Every file was cancelled meanwhile (handled above).
            Ok(None) => {}
            Err(err) => {
                let failed: Vec<(DataMsgId, i64)> = others
                    .iter()
                    .map(|(l, _)| (l.local_id, l.random_id))
                    .collect();
                self.write_session(move |s| {
                    for (local_id, random_id) in failed {
                        s.unregister_random_id(random_id);
                        if let Some(msg) = s.message_mut(DataFullMsgId::new(peer, local_id)) {
                            msg.flags.remove(MessageFlags::BEING_SENT);
                            msg.flags.insert(MessageFlags::SENDING_FAILED);
                        }
                    }
                });
                self.sends.push_resolution(SendResolution {
                    peer,
                    local_ids: others.iter().map(|(l, _)| l.local_id).collect(),
                    outcome: Err(err.clone()),
                    sent_ids: vec![None; others.len()],
                    effect_id,
                    fallback: Vec::new(),
                    cancelled: false,
                    article: false,
                    reported: false,
                });
            }
        }
    }
}

/// The answer for files that were all cancelled.
fn nothing_new() -> tl_enums::Updates {
    tl_enums::Updates::Updates(tl_types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: now_unix_i32(),
        seq: 0,
    })
}

/// Puts the messages of `answer` into the session, as the runtime does it for its own requests: without
/// them a sent file could not be opened, saved or forwarded.
async fn take_answer(
    runtime: &tg_session::SessionRuntime<crate::ErasedRpcClient>,
    answer: &Result<tl_enums::Updates, String>,
) {
    if let Ok(updates) = answer
        && let Err(err) = runtime.apply_updates(updates.clone()).await
    {
        debug!(error = %err, "the answer to a sent file was not applied");
    }
}

/// Takes the files of an album out of the uploads bar, the ones that did not go stay there.
fn finish_uploads(state: &Mutex<UploadLiveState>, upload_ids: &[u64], run: &AlbumRun) {
    for (upload_id, caption) in upload_ids.iter().zip(&run.captions) {
        let error = match &run.result {
            _ if caption.is_none() => Some("upload cancelled"),
            Err(err) => Some(err.as_str()),
            Ok(_) => None,
        };
        finish_tracked_upload(state, *upload_id, error);
    }
}

/// Uploads the files in order (`upload.saveFilePart` + `messages.uploadMedia`), then sends what
/// is left of the album (`sendAlbumIfReady`).
async fn upload_and_send_album<C: RpcClient + Clone + 'static>(
    runtime: &tg_session::SessionRuntime<C>,
    request: AlbumRequest,
    (jobs, album): (Vec<ItemJob>, &SendingAlbum),
    cfg: LiveUploadConfig,
    state: &Arc<Mutex<UploadLiveState>>,
    bridge: &Arc<LiveBridgeState>,
) -> AlbumRun
where
    C::Error: std::fmt::Display,
{
    let rpc = runtime.rpc();
    let mut ready: Vec<Option<tl_types::InputSingleMedia>> = Vec::with_capacity(jobs.len());
    let mut failure = None;
    for job in jobs {
        if failure.is_some() || job.cancel.is_cancelled() {
            ready.push(None);
            continue;
        }
        let cancel = job.cancel.clone();
        match upload_album_item(rpc, &request.input_peer, job, cfg, state, bridge).await {
            Ok(single) => ready.push(Some(single)),
            Err(_) if cancel.is_cancelled() => ready.push(None),
            Err(err) => {
                ready.push(None);
                failure = Some(err);
            }
        }
    }
    // A file cancelled after its upload, before the album went, leaves it too.
    let captions = album.close();
    if let Some(err) = failure {
        return AlbumRun {
            captions,
            result: Err(err),
        };
    }
    let mut medias: Vec<tl_types::InputSingleMedia> = {
        let session = runtime.session().read().await;
        std::iter::zip(ready, &captions)
            .filter_map(|(media, caption)| {
                let (mut media, caption) = (media?, caption.as_ref()?);
                let entities = ui_text_to_tl_entities(caption, &session);
                media.message = caption.text.clone();
                media.entities = (!entities.is_empty()).then_some(entities);
                Some(media)
            })
            .collect()
    };
    // Once sent, the album can no longer be cancelled (`album->sent`).
    let no_cancel = CancelToken::new();
    let result = match medias.len() {
        0 => Ok(None),
        1 => {
            // `sendMediaWithRandomId` for the one file left.
            let single = medias.remove(0);
            let req = tl_fns::messages::SendMedia {
                silent: request.silent,
                background: false,
                clear_draft: request.clear_draft,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: request.invert_media,
                allow_paid_floodskip: false,
                peer: request.input_peer,
                reply_to: request.reply_to,
                media: single.media,
                message: single.message,
                random_id: single.random_id,
                reply_markup: None,
                entities: single.entities,
                schedule_date: request.schedule_date,
                schedule_repeat_period: None,
                send_as: request.send_as,
                quick_reply_shortcut: None,
                effect: request.effect,
                allow_paid_stars: None,
                suggested_post: request.suggested_post,
            };
            invoke_with_upload_retry(rpc, &req, &[], cfg, &no_cancel)
                .await
                .map(Some)
        }
        _ => {
            let req = tl_fns::messages::SendMultiMedia {
                silent: request.silent,
                background: false,
                clear_draft: request.clear_draft,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: request.invert_media,
                allow_paid_floodskip: false,
                peer: request.input_peer,
                reply_to: request.reply_to,
                multi_media: medias
                    .into_iter()
                    .map(tl_enums::InputSingleMedia::InputSingleMedia)
                    .collect(),
                schedule_date: request.schedule_date,
                send_as: request.send_as,
                quick_reply_shortcut: None,
                effect: request.effect,
                allow_paid_stars: None,
            };
            invoke_with_upload_retry(rpc, &req, &[], cfg, &no_cancel)
                .await
                .map(Some)
        }
    };
    AlbumRun { captions, result }
}

/// Uploads one file and turns it into reusable album media (`uploadAlbumMedia`).
async fn upload_album_item<C: RpcClient + Clone + 'static>(
    rpc: &C,
    input_peer: &tl_enums::InputPeer,
    job: ItemJob,
    cfg: LiveUploadConfig,
    state: &Arc<Mutex<UploadLiveState>>,
    bridge: &Arc<LiveBridgeState>,
) -> Result<tl_types::InputSingleMedia, String>
where
    C::Error: std::fmt::Display,
{
    let ItemJob {
        media,
        upload_id,
        random_id,
        cancel,
    } = job;
    let spoiler = media.is_spoiler();
    let prepared = upload_outgoing_media_async(rpc, input_peer, media, cfg, &cancel, |step| {
        show_upload_step(state, upload_id, &step, bridge);
    })
    .await
    .map_err(|e| e.to_string())?;
    let upload_req = tl_fns::messages::UploadMedia {
        business_connection_id: None,
        peer: input_peer.clone(),
        media: prepared.input_media,
    };
    let refs: Vec<&UploadedFileResult> = prepared.uploaded_files.iter().collect();
    let uploaded = invoke_with_upload_retry(rpc, &upload_req, &refs, cfg, &cancel).await?;
    Ok(tl_types::InputSingleMedia {
        media: uploaded_message_media_to_input_media(uploaded, spoiler)?,
        random_id,
        message: String::new(),
        entities: None,
    })
}

/// Server id of each file: the `updateMessageID` of its random id; without any
/// `updateMessageID`, the new messages in order.
fn server_ids_by_random_id(
    updates: &tl_enums::Updates,
    random_ids: &[i64],
) -> Vec<Option<DataMsgId>> {
    let mut by_random: HashMap<i64, DataMsgId> = HashMap::new();
    let mut visit = |update: &tl_enums::Update| {
        if let tl_enums::Update::MessageID(m) = update {
            by_random.insert(m.random_id, DataMsgId(i64::from(m.id)));
        }
    };
    match updates {
        tl_enums::Updates::Updates(u) => u.updates.iter().for_each(&mut visit),
        tl_enums::Updates::Combined(c) => c.updates.iter().for_each(&mut visit),
        tl_enums::Updates::UpdateShort(s) => visit(&s.update),
        tl_enums::Updates::UpdateShortSentMessage(s) => {
            if let [only] = random_ids {
                by_random.insert(*only, DataMsgId(i64::from(s.id)));
            }
        }
        _ => {}
    }
    let in_order = crate::session::extract_message_ids_from_updates(updates);
    random_ids
        .iter()
        .enumerate()
        .map(|(i, random_id)| {
            by_random.get(random_id).copied().or_else(|| {
                by_random
                    .is_empty()
                    .then(|| in_order.get(i).copied())
                    .flatten()
            })
        })
        .collect()
}
