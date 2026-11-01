use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Hash, PartialEq, std::cmp::Eq, Serialize, Deserialize)]
pub enum WelcomeTipFeature {
    Workflows,
    CommandPalette,
    SplitPane,
    ThemePicker,
    HistorySearch,
    AiCommandSearch,
}
