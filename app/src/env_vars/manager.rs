use warpui::{Entity, ModelContext, SingletonEntity};

pub struct EnvVarCollectionManager;

impl EnvVarCollectionManager {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self
    }

    pub fn reset(&mut self) {}
}

impl Entity for EnvVarCollectionManager {
    type Event = ();
}

impl SingletonEntity for EnvVarCollectionManager {}
