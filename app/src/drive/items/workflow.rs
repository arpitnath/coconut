use warpui::Element;
use warpui::elements::MouseStateHandle;

use super::{WarpDriveItem, WarpDriveItemId};
use crate::appearance::Appearance;
use crate::cloud_object::CloudObjectMetadata;
use crate::drive::{CloudObjectTypeAndId, DriveObjectType};
use crate::workflows::CloudWorkflow;

#[derive(Clone)]
pub struct WarpDriveWorkflow {
    id: CloudObjectTypeAndId,
    workflow: CloudWorkflow,
}

impl WarpDriveWorkflow {
    pub fn new(id: CloudObjectTypeAndId, workflow: CloudWorkflow) -> Self {
        Self { id, workflow }
    }
}

impl WarpDriveItem for WarpDriveWorkflow {
    fn display_name(&self) -> Option<String> {
        if self.workflow.model().data.name().is_empty() {
            None
        } else {
            Some(self.workflow.model().data.name().to_owned())
        }
    }

    fn metadata(&self) -> Option<&CloudObjectMetadata> {
        Some(&self.workflow.metadata)
    }

    fn object_type(&self) -> Option<DriveObjectType> {
        if self.workflow.model().data.is_agent_mode_workflow() {
            Some(DriveObjectType::AgentModeWorkflow)
        } else {
            Some(DriveObjectType::Workflow)
        }
    }

    fn warp_drive_id(&self) -> WarpDriveItemId {
        WarpDriveItemId::Object(self.id)
    }

    fn sync_status_icon(
        &self,
        sync_queue_is_dequeueing: bool,
        hover_state: MouseStateHandle,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        self.workflow.metadata.pending_changes_statuses.render_icon(
            sync_queue_is_dequeueing,
            hover_state,
            appearance,
        )
    }

    fn clone_box(&self) -> Box<dyn WarpDriveItem> {
        Box::new(self.clone())
    }
}
