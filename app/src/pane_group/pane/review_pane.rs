use std::path::PathBuf;

use warpui::{AppContext, ModelHandle, View, ViewContext, ViewHandle};

use super::view::PaneView;
use super::{DetachType, PaneConfiguration, PaneContent, PaneGroup, PaneId};
use crate::app_state::LeafContents;
use crate::pane_group::BackingView;
use crate::pane_group::focus_state::PaneFocusHandle;
use crate::reviews::PrRef;
use crate::reviews::view::ReviewView;

pub struct ReviewPane {
    view: ViewHandle<PaneView<ReviewView>>,
    pane_configuration: ModelHandle<PaneConfiguration>,
}

impl ReviewPane {
    /// `db` is the review project's trail database.
    pub fn new<V: View>(pr: PrRef, db: PathBuf, ctx: &mut ViewContext<V>) -> Self {
        let review = ctx.add_typed_action_view(|ctx| ReviewView::new(pr, db, ctx));
        let pane_configuration = review.as_ref(ctx).pane_configuration();
        let view = ctx.add_typed_action_view(|ctx| {
            let pane_id = PaneId::from_review_pane_ctx(ctx);
            PaneView::new(pane_id, review, (), pane_configuration.clone(), ctx)
        });
        Self {
            view,
            pane_configuration,
        }
    }

    pub fn review_view(&self, app: &AppContext) -> ViewHandle<ReviewView> {
        self.view.as_ref(app).child(app)
    }
}

impl PaneContent for ReviewPane {
    fn id(&self) -> PaneId {
        PaneId::from_review_pane_view(&self.view)
    }

    fn attach(
        &self,
        _group: &PaneGroup,
        focus_handle: PaneFocusHandle,
        ctx: &mut ViewContext<PaneGroup>,
    ) {
        self.view
            .update(ctx, |view, ctx| view.set_focus_handle(focus_handle, ctx));
        let child = self.view.as_ref(ctx).child(ctx);
        let pane_id = self.id();
        ctx.subscribe_to_view(&child, move |pane_group, _, event, ctx| {
            pane_group.handle_pane_event(pane_id, event, ctx);
        });
    }

    fn detach(&self, _group: &PaneGroup, _detach_type: DetachType, ctx: &mut ViewContext<PaneGroup>) {
        let child = self.view.as_ref(ctx).child(ctx);
        ctx.unsubscribe_to_view(&child);
    }

    fn snapshot(&self, _ctx: &AppContext) -> LeafContents {
        LeafContents::Review
    }

    fn has_application_focus(&self, ctx: &mut ViewContext<PaneGroup>) -> bool {
        self.view.is_self_or_child_focused(ctx)
    }

    fn focus(&self, ctx: &mut ViewContext<PaneGroup>) {
        self.view
            .as_ref(ctx)
            .child(ctx)
            .update(ctx, BackingView::focus_contents)
    }

    fn pane_configuration(&self) -> ModelHandle<PaneConfiguration> {
        self.pane_configuration.clone()
    }

    fn is_pane_being_dragged(&self, ctx: &AppContext) -> bool {
        self.view.as_ref(ctx).is_being_dragged()
    }
}
