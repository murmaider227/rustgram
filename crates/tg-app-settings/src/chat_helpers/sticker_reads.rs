//! What the sticker panel reads of the sticker lists, kept between frames: building the sections
//! and looking through all keywords is work for one frame, not for each
//! (`StickersListWidget::refreshStickers`, `refreshSearchRows` run on changes).

use std::sync::Arc;

use tg_chat::stickers::{StickerPanelSection, StickerTabIcon};
use tg_chat::{DocumentId, StickerSetId};

use super::backend::ChatHelpersBackend;
use super::stickers_list_widget::merge_search_hits;

/// The lists are read again after this long: the backend also starts their refresh then.
const MAX_AGE_SECS: f64 = 1.0;

/// Stickers and sets that were found.
type Found = (Vec<DocumentId>, Vec<StickerPanelSection>);

/// What the found stickers depend on.
#[derive(Debug, PartialEq, Eq)]
struct SearchKey {
    query: String,
    remote: Vec<DocumentId>,
    sets: Vec<StickerSetId>,
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct StickerReads {
    /// Version of the lists and when they were read.
    read: Option<(u64, f64)>,
    pub(super) my: Arc<Vec<StickerPanelSection>>,
    pub(super) featured: Arc<Vec<StickerPanelSection>>,
    icons: Option<Arc<Vec<StickerTabIcon>>>,
    found: Option<(SearchKey, Arc<Found>)>,
    #[cfg(test)]
    pub(super) reads: usize,
}

impl StickerReads {
    /// The lists changed through the panel.
    pub(super) fn forget(&mut self) {
        self.read = None;
    }

    /// Reads the lists when they are not those of the backend any more.
    pub(super) fn refresh(&mut self, backend: &dyn ChatHelpersBackend, time: f64) {
        let version = backend.stickers_version();
        let fresh = self
            .read
            .is_some_and(|(of, at)| of == version && (0.0..MAX_AGE_SECS).contains(&(time - at)));
        if fresh {
            return;
        }
        self.read = Some((version, time));
        self.my = Arc::new(backend.sticker_sections());
        self.featured = Arc::new(backend.featured_sticker_sections());
        self.icons = None;
        self.found = None;
        #[cfg(test)]
        {
            self.reads += 1;
        }
    }

    /// The sets of the footer.
    pub(super) fn icons(&mut self, backend: &dyn ChatHelpersBackend) -> Arc<Vec<StickerTabIcon>> {
        let read = || Arc::new(backend.sticker_tab_icons(&self.my, 24));
        Arc::clone(self.icons.get_or_insert_with(read))
    }

    /// What fits `query` here, with what the server found.
    pub(super) fn found(
        &mut self,
        backend: &dyn ChatHelpersBackend,
        query: &str,
        remote: &[DocumentId],
        sets: &[StickerSetId],
    ) -> Arc<Found> {
        if let Some((key, found)) = &self.found
            && key.query == query
            && key.remote == remote
            && key.sets == sets
        {
            return Arc::clone(found);
        }
        let stickers = merge_search_hits(backend.search_stickers(query), remote);
        let found_sets = sets
            .iter()
            .filter_map(|&id| backend.sticker_set_section(id));
        let found = Arc::new((stickers, found_sets.collect()));
        let key = SearchKey {
            query: query.to_owned(),
            remote: remote.to_vec(),
            sets: sets.to_vec(),
        };
        self.found = Some((key, Arc::clone(&found)));
        found
    }
}
