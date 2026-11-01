use warpui::{Entity, ModelContext, SingletonEntity};

pub struct WorkflowManager;

impl WorkflowManager {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self
    }

    pub fn reset(&mut self) {}
}

impl Entity for WorkflowManager {
    type Event = ();
}

impl SingletonEntity for WorkflowManager {}
