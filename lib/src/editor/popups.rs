// SPDX-License-Identifier: GPL-3.0-only
//! The window menu: wimp's cascading menus, with this editor answering
//! what entries look like ([`MenuHost`]) and running what they do.

use std::rc::Rc;

use wimp::canvas::Rect;
use wimp::command::Call;
use wimp::popups::{MenuContext, MenuEvent, MenuHost, Popups};

use super::{Action, Button, Editor};
use crate::config::Config;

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
    pub(super) fn open_window_menu(&mut self, x: i32, y: i32) -> Action {
        self.with_menus(|popups, ctx| popups.open(WINDOW_MENU, x, y, ctx))
    }

    pub(super) fn menu_press(&mut self, x: i32, y: i32, button: Button) -> Action {
        self.with_menus(|popups, ctx| popups.press(x, y, button, ctx))
    }

    pub(super) fn menu_motion(&mut self, x: i32, y: i32) -> Action {
        self.with_menus(|popups, ctx| popups.motion(x, y, ctx))
    }

    /// What the highlighted entry of the innermost menu does, shown in the
    /// bottom line like RISC OS interactive help.
    pub(super) fn hover_help(&self) -> Option<String> {
        let config = Rc::clone(&self.config);
        self.popups.hover_help(&self.menu_context(&config))
    }

    /// Runs the popups with a menu context, then the commands they chose.
    fn with_menus(&mut self, act: impl FnOnce(&mut Popups, &MenuContext) -> MenuEvent) -> Action {
        let mut popups = std::mem::take(&mut self.popups);
        let config = Rc::clone(&self.config);
        let event = act(&mut popups, &self.menu_context(&config));
        let action = match event {
            MenuEvent::None => Action::None,
            MenuEvent::Redraw => Action::Redraw,
            MenuEvent::Run { calls, keep_open } => {
                let action = Action::Redraw.and(self.run(&calls));
                if keep_open {
                    popups.refresh(&self.menu_context(&config));
                }
                action
            }
        };
        self.popups = popups;
        action
    }

    fn menu_context<'a>(&'a self, config: &'a Config) -> MenuContext<'a> {
        MenuContext {
            menus: &config.menus,
            host: self,
            font: &config.font,
            bounds: Rect::new(0, 0, self.layout.w, self.layout.h),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Input, test_editor};
    use super::*;
    use crate::keymap::{Key, Stroke};
    use wimp::menu::{Menu, Open};

    fn open_at(ed: &Editor, i: usize) -> &Open {
        ed.popups.shown().nth(i).expect("menu level is open")
    }

    fn levels(ed: &Editor) -> usize {
        ed.popups.shown().len()
    }

    fn build(ed: &Editor, name: &str) -> Option<Menu> {
        let config = Rc::clone(&ed.config);
        wimp::popups::build(&ed.menu_context(&config), name)
    }

    fn centre(ed: &Editor, level: usize, label: &str) -> (i32, i32) {
        let open = open_at(ed, level);
        let i = open
            .menu
            .items
            .iter()
            .position(|it| it.label == label)
            .expect("entry exists");
        let r = open.items[i];
        (r.x + 10, r.y + r.h / 2)
    }

    fn arrow(ed: &Editor, level: usize, label: &str) -> (i32, i32) {
        let (_, y) = centre(ed, level, label);
        (open_at(ed, level).items[0].right() - 3, y)
    }

    fn press(ed: &mut Editor, (x, y): (i32, i32), button: Button) -> Action {
        ed.handle(Input::Press { x, y, button })
    }

    fn hover(ed: &mut Editor, (x, y): (i32, i32)) -> Action {
        ed.handle(Input::Motion { x, y })
    }

    fn click(ed: &mut Editor, level: usize, label: &str, button: Button) -> Action {
        let at = centre(ed, level, label);
        press(ed, at, button)
    }

    fn hover_arrow(ed: &mut Editor, level: usize, label: &str) -> Action {
        let at = arrow(ed, level, label);
        hover(ed, at)
    }

    fn open_misc_delete(ed: &mut Editor) {
        press(ed, (200, 150), Button::Menu);
        hover_arrow(ed, 0, "Misc");
        click(ed, 1, "Delete", Button::Select);
    }

    #[test]
    fn hovering_arrow_cascades() {
        let mut ed = test_editor("", 0);
        press(&mut ed, (200, 150), Button::Menu);
        let cases = [
            (centre(&ed, 0, "Misc"), 1),
            (arrow(&ed, 0, "Misc"), 2),
            (centre(&ed, 0, "Edit"), 1),
            (arrow(&ed, 0, "Display"), 2),
        ];
        for (at, want) in cases {
            hover(&mut ed, at);
            assert_eq!(levels(&ed), want, "hover at {at:?}");
        }
        assert_eq!(open_at(&ed, 1).menu.title, "Display");
    }

    #[test]
    fn select_runs_command_and_closes() {
        let mut ed = test_editor("one\ntwo\n", 5);
        open_misc_delete(&mut ed);
        assert_eq!(levels(&ed), 3, "clicking a submenu entry opens it");
        click(&mut ed, 2, "Delete line", Button::Select);
        assert_eq!(ed.text(), b"one\n");
        assert!(!ed.popups.is_open());
    }

    #[test]
    fn adjust_keeps_menus_and_updates_ticks() {
        let mut ed = test_editor("", 0);
        press(&mut ed, (200, 150), Button::Menu);
        hover_arrow(&mut ed, 0, "Edit");
        let overwrite = |ed: &Editor| open_at(ed, 1).menu.items[0].ticked;
        assert!(!overwrite(&ed));
        click(&mut ed, 1, "Overwrite", Button::Adjust);
        assert_eq!((levels(&ed), overwrite(&ed), ed.overwrite), (2, true, true));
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
        press(&mut ed, (200, 150), Button::Menu);
        hover_arrow(&mut ed, 0, "File...");
        let shortcut = |ed: &Editor, label: &str| {
            let items = &open_at(ed, 1).menu.items;
            items
                .iter()
                .find(|i| i.label == label)
                .and_then(|i| i.shortcut.clone())
        };
        assert_eq!(shortcut(&ed, "Save as..."), Some("F3".into()));
        assert_eq!(shortcut(&ed, "Save"), Some("^F3".into()));
        let at = centre(&ed, 1, "Goto...");
        hover(&mut ed, at);
        assert_eq!(
            ed.hover_help().as_deref(),
            Some("Go to a line (hex modes: an address like &1F00)")
        );
    }

    #[test]
    fn escape_and_outside_click_close() {
        let mut ed = test_editor("", 0);
        let cases = [
            Input::Key(Stroke::plain(Key::Escape)),
            Input::Press {
                x: 5,
                y: 400,
                button: Button::Select,
            },
        ];
        for close in cases {
            press(&mut ed, (200, 150), Button::Menu);
            ed.handle(close);
            assert!(!ed.popups.is_open(), "{close:?}");
        }
    }

    #[test]
    fn menu_click_outside_reopens_at_pointer() {
        let mut ed = test_editor("", 0);
        press(&mut ed, (200, 150), Button::Menu);
        press(&mut ed, (20, 300), Button::Menu);
        assert_eq!(levels(&ed), 1);
        assert!(open_at(&ed, 0).frame.x < 20);
    }
}
