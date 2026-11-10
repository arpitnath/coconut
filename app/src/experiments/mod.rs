use warpui::AppContext;

pub trait Experiment: Sized {
    fn get_group(_ctx: &mut AppContext) -> Option<Self> {
        None
    }
}

#[allow(dead_code)]
pub enum AuthFlowInstructions {
    Control,
    Experiment,
}

impl Experiment for AuthFlowInstructions {}
