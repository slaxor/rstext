// SPDX-License-Identifier: GPL-3.0-only
//! The window menu: wimp's cascading menus, run by its frontend, with
//! this editor answering what entries look like ([`MenuHost`]).

use wimp::canvas::Rect;
use wimp::command::Call;
use wimp::popups::{MenuContext, MenuHost};

use super::{Action, Editor};

const WINDOW_MENU: &str = "Zap.Window";

impl MenuHost for Editor {
    fn known(&self, calls: &[Call]) -> bool {
        calls.iter().all(|c| super::commands::known(&c.name))
    }

    fn ticked(&self, calls: &[Call]) -> bool {
        Editor::ticked(self, calls)
    }

    fn shortcut(&self, calls: &[Call]) -> Option<String> {
        self.config.keys.key_for(calls).map(|s| s.label())
    }

    fn help(&self, calls: &[Call]) -> Option<String> {
        let first = calls.first().and_then(|c| super::commands::find(&c.name))?;
        Some(first.help.to_string())
    }
}

impl Editor {
    pub(super) fn open_window_menu(&mut self) -> Action {
        Action::Menu(WINDOW_MENU.into())
    }

    /// What the highlighted entry of the innermost menu does, shown in the
    /// bottom line like RISC OS interactive help.
    pub(super) fn hover_help(&self) -> Option<String> {
        self.menu_help.clone()
    }

    pub(super) fn menu_context(&self) -> MenuContext<'_> {
        MenuContext {
            menus: &self.config.menus,
            host: self,
            font: &self.config.font,
            bounds: Rect::new(0, 0, self.layout.w, self.layout.h),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::super::{Button, Input, test_editor};
    use super::*;
    use wimp::app::View;
    use wimp::menu::{Menu, Open};
    use wimp::popups::{MenuEvent, Popups};

    /// The frontend's side of the menus, as it runs them for an editor.
    struct Frontend {
        popups: Popups,
    }

    impl Frontend {
        /// The Menu button at (200, 150), and the menu it asks for.
        fn open(ed: &mut Editor) -> Frontend {
            let asked = ed.handle(Input::Press {
                x: 200,
                y: 150,
                button: Button::Menu,
            });
            assert_eq!(asked, Action::Menu(WINDOW_MENU.into()));
            let mut popups = Popups::default();
            popups.open(WINDOW_MENU, 200, 150, &ed.menu_context());
            Frontend { popups }
        }

        fn open_at(&self, i: usize) -> &Open {
            self.popups.shown().nth(i).expect("menu level is open")
        }

        fn levels(&self) -> usize {
            self.popups.shown().len()
        }

        fn centre(&self, level: usize, label: &str) -> (i32, i32) {
            let open = self.open_at(level);
            let i = open
                .menu
                .items
                .iter()
                .position(|it| it.label == label)
                .expect("entry exists");
            let r = open.items[i];
            (r.x + 10, r.y + r.h / 2)
        }

        fn arrow(&self, level: usize, label: &str) -> (i32, i32) {
            let (_, y) = self.centre(level, label);
            (self.open_at(level).items[0].right() - 3, y)
        }

        fn hover(&mut self, ed: &mut Editor, (x, y): (i32, i32)) {
            let event = self.popups.motion(x, y, &ed.menu_context());
            self.after(ed, event);
        }

        fn hover_arrow(&mut self, ed: &mut Editor, level: usize, label: &str) {
            let at = self.arrow(level, label);
            self.hover(ed, at);
        }

        fn press(&mut self, ed: &mut Editor, (x, y): (i32, i32), button: Button) {
            let event = self.popups.press(x, y, button, &ed.menu_context());
            self.after(ed, event);
        }

        fn click(&mut self, ed: &mut Editor, level: usize, label: &str, button: Button) {
            let at = self.centre(level, label);
            self.press(ed, at, button);
        }

        /// Runs what was chosen and shows the help, as the frontend does.
        fn after(&mut self, ed: &mut Editor, event: MenuEvent) {
            if let MenuEvent::Run { calls, keep_open } = event {
                ed.menu_chosen(&calls);
                if keep_open {
                    self.popups.refresh(&ed.menu_context());
                }
            }
            let help = self.popups.hover_help(&ed.menu_context());
            ed.menu_help(help);
        }
    }

    fn build(ed: &Editor, name: &str) -> Option<Menu> {
        wimp::popups::build(&ed.menu_context(), name)
    }

    #[test]
    fn hovering_arrow_cascades() {
        let mut ed = test_editor("", 0);
        let mut menus = Frontend::open(&mut ed);
        let cases = [
            (menus.centre(0, "Misc"), 1),
            (menus.arrow(0, "Misc"), 2),
            (menus.centre(0, "Edit"), 1),
            (menus.arrow(0, "Display"), 2),
        ];
        for (at, want) in cases {
            menus.hover(&mut ed, at);
            assert_eq!(menus.levels(), want, "hover at {at:?}");
        }
        assert_eq!(menus.open_at(1).menu.title, "Display");
    }

    #[test]
    fn select_runs_command_and_closes() {
        let mut ed = test_editor("one\ntwo\n", 5);
        let mut menus = Frontend::open(&mut ed);
        menus.hover_arrow(&mut ed, 0, "Misc");
        menus.click(&mut ed, 1, "Delete", Button::Select);
        assert_eq!(menus.levels(), 3, "clicking a submenu entry opens it");
        menus.click(&mut ed, 2, "Delete line", Button::Select);
        assert_eq!(ed.text(), b"one\n");
        assert!(!menus.popups.is_open());
    }

    #[test]
    fn adjust_keeps_menus_and_updates_ticks() {
        let mut ed = test_editor("", 0);
        let mut menus = Frontend::open(&mut ed);
        menus.hover_arrow(&mut ed, 0, "Edit");
        let overwrite = |menus: &Frontend| menus.open_at(1).menu.items[0].ticked;
        assert!(!overwrite(&menus));
        menus.click(&mut ed, 1, "Overwrite", Button::Adjust);
        assert_eq!(
            (menus.levels(), overwrite(&menus), ed.overwrite),
            (2, true, true)
        );
    }

    #[test]
    fn bundled_menus_have_no_shaded_entries() {
        let ed = test_editor("", 0);
        for name in ed.config.menus.names() {
            let menu = build(&ed, name).expect("menu builds");
            let shaded: Vec<&str> = menu
                .items
                .iter()
                .filter(|i| i.shaded)
                .map(|i| i.label.as_str())
                .collect();
            assert!(shaded.is_empty(), "{name}: {shaded:?}");
        }
    }

    #[test]
    fn unknown_commands_and_dynamic_menus_are_shaded() {
        let src = ".Zap.Window \"Zap\"\n\t\"Mode\" > MODELIST\n\t\"Spell\" SPELL\n\t\"Undo\" FASTUNDO\n\t\"Lost\" > .Nowhere\n";
        let config = crate::config::Config::from_sources(crate::config::DEFAULT_KEYS, src)
            .expect("config parses");
        let ed = Editor::new(Vec::new(), None, Rc::new(config));
        let menu = build(&ed, WINDOW_MENU).expect("menu builds");
        let got: Vec<(&str, bool)> = menu
            .items
            .iter()
            .map(|i| (i.label.as_str(), i.shaded))
            .collect();
        assert_eq!(
            got,
            [
                ("Mode", true),
                ("Spell", true),
                ("Undo", false),
                ("Lost", true)
            ]
        );
    }

    #[test]
    fn entries_show_shortcuts_and_hover_help() {
        let mut ed = test_editor("", 0);
        let mut menus = Frontend::open(&mut ed);
        menus.hover_arrow(&mut ed, 0, "File...");
        let shortcut = |menus: &Frontend, label: &str| {
            let items = &menus.open_at(1).menu.items;
            items
                .iter()
                .find(|i| i.label == label)
                .and_then(|i| i.shortcut.clone())
        };
        assert_eq!(shortcut(&menus, "Save as..."), Some("F3".into()));
        assert_eq!(shortcut(&menus, "Save"), Some("^F3".into()));
        let at = menus.centre(1, "Goto...");
        menus.hover(&mut ed, at);
        assert_eq!(
            ed.hover_help().as_deref(),
            Some("Go to a line (hex modes: an address like &1F00)")
        );
        ed.menu_help(None);
        assert_eq!(ed.hover_help(), None, "closed menus show no help");
    }

    #[test]
    fn menu_click_outside_reopens_at_pointer() {
        let mut ed = test_editor("", 0);
        let mut menus = Frontend::open(&mut ed);
        menus.press(&mut ed, (20, 300), Button::Menu);
        assert_eq!(menus.levels(), 1);
        assert!(menus.open_at(0).frame.x < 20);
    }
}
