use super::SettingsSection;

/// A sidebar navigation item.
pub enum SettingsNavItem {
    /// A top-level page that is rendered directly in the sidebar.
    Page(SettingsSection),
}
