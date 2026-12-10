use egui::{Id, Ui, WidgetText};
use egui_dock::{widgets::tab_viewer::OnCloseResponse, TabViewer};

use crate::ui::tool::DockableEditorTool;

pub struct EditorToolTabViewer;

impl TabViewer for EditorToolTabViewer {
    type Tab = Box<dyn DockableEditorTool>;

    fn id(&mut self, tab: &mut Self::Tab) -> Id {
        // egui_dock 0.23 requires a per-tab Id, and titles are not unique on
        // their own: several level editors can be open at once. The level
        // number separates those; it is only a widget Id (not persisted layout
        // state), so two instances of a tool without one simply share it.
        Id::unique((tab.title().text(), tab.level_number()))
    }

    fn title(&mut self, tab: &mut Self::Tab) -> WidgetText {
        tab.title()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Self::Tab) {
        tab.update(ui);
    }

    fn on_close(&mut self, tab: &mut Self::Tab) -> OnCloseResponse {
        // Prevent closing if there are unsaved changes
        if tab.has_unsaved_changes() {
            log::info!("Cannot close {}: unsaved changes", tab.title().text());
            tab.on_close_attempt_blocked();
            return OnCloseResponse::Ignore;
        }
        tab.on_closed();
        log::info!("Closed {}", tab.title().text());
        OnCloseResponse::Close
    }

    fn scroll_bars(&self, _tab: &Self::Tab) -> [bool; 2] {
        [false, false]
    }
}
