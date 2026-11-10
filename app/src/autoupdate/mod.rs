use warpui::{Entity, ModelContext, SingletonEntity};

pub struct AutoupdateState;

impl AutoupdateState {
    pub fn maybe_daily_check_for_update(&mut self, _ctx: &mut ModelContext<Self>) {}
}

impl Entity for AutoupdateState {
    type Event = ();
}

impl SingletonEntity for AutoupdateState {}
