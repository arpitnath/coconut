use std::collections::HashMap;
use std::sync::Arc;

use futures_util::stream::AbortHandle;
use markdown_parser::markdown_parser::parse_markdown_to_raw_text;
use warp_errors::report_error;
use warpui::r#async::SpawnedFutureHandle;
use warpui::{Entity, ModelContext, ModelHandle, SingletonEntity, WindowId};

use super::CloudNotebook;
use crate::cloud_object::model::persistence::{CloudModel, CloudModelEvent};
use crate::server::cloud_objects::update_manager::{
    ObjectOperation, OperationSuccessType, UpdateManager, UpdateManagerEvent,
};
use crate::server::ids::SyncId;
use crate::workspace::PaneViewLocator;

/// A singleton model caching the raw, unformatted text of synced notebooks, which is needed for
/// notebook search.
pub struct NotebookManager {
    raw_text_by_hashed_id: HashMap<String, NotebookRawTextStatus>,
}

#[derive(Debug)]
pub enum NotebookRawTextStatus {
    NotParsed,
    ParseInFlight(AbortHandle),
    // We store this as an arc so it can be used in fuzzy searches
    // without cloning the notebook's entire parsed contents.
    Parsed(Arc<str>),
    ParseError,
}

/// Identifies a synced notebook.
#[derive(Debug, Clone)]
pub enum NotebookSource {
    Existing(SyncId),
}

impl NotebookManager {
    /// Create a new [`NotebookManager`] singleton.
    pub fn new(cached_notebooks: Vec<CloudNotebook>, ctx: &mut ModelContext<Self>) -> Self {
        ctx.subscribe_to_model(
            &UpdateManager::handle(ctx),
            Self::handle_update_manager_event,
        );

        ctx.subscribe_to_model(&CloudModel::handle(ctx), Self::handle_cloud_model_event);

        let mut raw_text_by_hashed_id: HashMap<String, NotebookRawTextStatus> = HashMap::new();
        cached_notebooks.into_iter().for_each(|notebook| {
            let hashed_id = notebook.id.uid();
            let handle = Self::spawn_raw_text_parse_for_notebook(notebook, ctx);
            raw_text_by_hashed_id.insert(
                hashed_id,
                NotebookRawTextStatus::ParseInFlight(handle.abort_handle()),
            );
        });

        Self {
            raw_text_by_hashed_id,
        }
    }

    fn spawn_raw_text_parse_for_notebook(
        notebook: CloudNotebook,
        ctx: &mut ModelContext<Self>,
    ) -> SpawnedFutureHandle {
        let hashed_id = notebook.id.uid();
        ctx.spawn(
            async move { parse_markdown_to_raw_text(&notebook.model().data) },
            move |manager, response, _ctx| match response {
                Ok(parsed_text) => {
                    manager.raw_text_by_hashed_id.insert(
                        hashed_id,
                        NotebookRawTextStatus::Parsed(Arc::from(parsed_text)),
                    );
                }
                Err(err) => {
                    manager
                        .raw_text_by_hashed_id
                        .insert(hashed_id, NotebookRawTextStatus::ParseError);
                    report_error!(err.context("Cached Notebook raw text failed to parse"));
                }
            },
        )
    }

    /// Create a mock [`NotebookManager`] for use in tests.
    #[cfg(test)]
    pub fn mock(ctx: &mut ModelContext<Self>) -> Self {
        Self::new(Vec::new(), ctx)
    }

    /// Synced notebooks are never open in a pane.
    pub fn find_pane(&self, _source: &NotebookSource) -> Option<(WindowId, PaneViewLocator)> {
        None
    }

    fn handle_cloud_model_event(
        &mut self,
        _: ModelHandle<CloudModel>,
        event: &CloudModelEvent,
        ctx: &mut ModelContext<Self>,
    ) {
        if let CloudModelEvent::ObjectUpdated { type_and_id, .. } = event
            && let Some(notebook_id) = type_and_id.as_notebook_id()
        {
            self.update_raw_text_for_notebook(notebook_id, ctx);
        }
    }

    /// Returns the raw text of a given notebook id - if it exists in the cache.
    pub fn notebook_raw_text(&self, notebook_id: SyncId) -> Option<&str> {
        match self
            .raw_text_by_hashed_id
            .get(&notebook_id.uid())
            .unwrap_or(&NotebookRawTextStatus::NotParsed)
        {
            NotebookRawTextStatus::Parsed(text) => Some(text),
            _ => None,
        }
    }

    /// Spawns an async thread to compute the notebook's raw text, adds this
    /// result to the cache ones the operation has been completed.
    fn update_raw_text_for_notebook(&mut self, notebook_id: SyncId, ctx: &mut ModelContext<Self>) {
        log::debug!("Updating raw text cache for {}", notebook_id.uid());
        let Some(notebook) = CloudModel::handle(ctx).read(ctx, |model, _| {
            Some(model.get_notebook(&notebook_id)?.clone())
        }) else {
            return;
        };

        if let Some(NotebookRawTextStatus::ParseInFlight(abort_handle)) =
            self.raw_text_by_hashed_id.get(&notebook_id.uid())
        {
            // If there's already a parse in flight, abort it
            abort_handle.abort();
        }

        let handle = Self::spawn_raw_text_parse_for_notebook(notebook, ctx);

        self.raw_text_by_hashed_id.insert(
            notebook_id.uid(),
            NotebookRawTextStatus::ParseInFlight(handle.abort_handle()),
        );
    }

    fn handle_update_manager_event(
        &mut self,
        _: ModelHandle<UpdateManager>,
        event: &UpdateManagerEvent,
        ctx: &mut ModelContext<Self>,
    ) {
        let UpdateManagerEvent::ObjectOperationComplete { result } = event else {
            return;
        };

        if !matches!(&result.success_type, OperationSuccessType::Success) {
            return;
        }
        if let ObjectOperation::Create { .. } = result.operation {
            let server_id = result.server_id.expect("Expect server id on success");
            let Some(server_id) = CloudModel::as_ref(ctx)
                .get_notebook_by_uid(&server_id.uid())
                .and_then(|notebook| notebook.id.into_server())
            else {
                return;
            };
            let Some(client_id) = result.client_id else {
                return;
            };

            if let Some(parse_status) = self.raw_text_by_hashed_id.remove(&client_id.to_string()) {
                self.raw_text_by_hashed_id
                    .insert(server_id.uid(), parse_status);
            }
        }
    }

    /// Reset the notebook manager state for logout.
    pub fn reset(&mut self) {
        for (_, status) in self.raw_text_by_hashed_id.drain() {
            if let NotebookRawTextStatus::ParseInFlight(handle) = status {
                handle.abort();
            }
        }
    }
}

impl Entity for NotebookManager {
    type Event = ();
}

impl SingletonEntity for NotebookManager {}
