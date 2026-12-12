//! The stack of open menus: the window menu plus cascading submenus built
//! from the configured menu definitions.

use std::rc::Rc;

use super::{Action, Button, Editor};
use crate::canvas::{Canvas, Rect};
use crate::command;
use crate::font::Font;
use crate::menu::{Item, Menu, Open};
use crate::menus::{Entry, Submenu};

const WINDOW_MENU: &str = "Zap.Window";

struct Level {
    open: Open,
    name: String,
    parent_item: Option<usize>,
}

/// Menus currently on screen, the window menu first.
#[derive(Default)]
pub(super) struct Popups {
    levels: Vec<Level>,
}

impl Popups {
    pub(super) fn is_open(&self) -> bool {
        !self.levels.is_empty()
    }

    pub(super) fn close(&mut self) {
        self.levels.clear();
    }

    pub(super) fn draw(&self, canvas: &mut Canvas, font: &Font) {
        self.levels.iter().for_each(|l| l.open.draw(canvas, font));
    }

    fn hit(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        self.levels
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, l)| l.open.hit(x, y).map(|item| (i, item)))
    }

    fn covers(&self, x: i32, y: i32) -> bool {
        self.levels.iter().any(|l| l.open.frame.contains(x, y))
    }

    fn state(&self) -> Vec<(Option<usize>, Option<usize>)> {
        self.levels
            .iter()
            .map(|l| (l.parent_item, l.open.highlight))
            .collect()
    }
}

impl Editor {
    pub(super) fn open_window_menu(&mut self, x: i32, y: i32) -> Action {
        let Some(menu) = self.build_menu(WINDOW_MENU) else {
            return Action::None;
        };
        let open = Open::new(menu, x, y, self.bounds(), &self.config.font);
        self.popups.levels = vec![Level {
            open,
            name: WINDOW_MENU.into(),
            parent_item: None,
        }];
        Action::Redraw
    }

    pub(super) fn menu_press(&mut self, x: i32, y: i32, button: Button) -> Action {
        let Some((level, item)) = self.popups.hit(x, y) else {
            if self.popups.covers(x, y) {
                return Action::None;
            }
            self.popups.close();
            return match button {
                Button::Menu => self.open_window_menu(x, y),
                _ => Action::Redraw,
            };
        };
        let shown = &self.popups.levels[level].open.menu.items[item];
        let (shaded, has_submenu) = (shown.shaded, shown.submenu);
        let config = Rc::clone(&self.config);
        let Some(entry) = self.entry(&config, level, item) else {
            return Action::None;
        };
        if shaded {
            return Action::None;
        }
        match entry.command.as_deref().map(command::parse) {
            Some(Ok(calls)) => {
                let action = self.run(&calls);
                if button == Button::Adjust {
                    self.refresh_menus();
                } else {
                    self.popups.close();
                }
                Action::Redraw.and(action)
            }
            _ if has_submenu => self.open_submenu(level, item),
            _ => Action::None,
        }
    }

    pub(super) fn menu_motion(&mut self, x: i32, y: i32) -> Action {
        let before = self.popups.state();
        if let Some((level, item)) = self.popups.hit(x, y) {
            self.popups.levels[level].open.highlight = Some(item);
            let opened_here = self
                .popups
                .levels
                .get(level + 1)
                .is_some_and(|l| l.parent_item == Some(item));
            if !opened_here {
                self.popups.levels.truncate(level + 1);
            }
            let open = &self.popups.levels[level].open;
            if open.menu.items[item].submenu && open.in_arrow(item, x) && !opened_here {
                self.open_submenu(level, item);
            }
        }
        if self.popups.state() == before {
            Action::None
        } else {
            Action::Redraw
        }
    }

    fn open_submenu(&mut self, level: usize, item: usize) -> Action {
        let config = Rc::clone(&self.config);
        let Some(Submenu::Menu(name)) = self
            .entry(&config, level, item)
            .and_then(|e| e.submenu.as_ref())
        else {
            return Action::None;
        };
        let Some(menu) = self.build_menu(name) else {
            return Action::None;
        };
        let parent = &self.popups.levels[level].open;
        let (x, y) = (parent.frame.right(), parent.items[item].y);
        let open = Open::at(menu, x, y, self.bounds(), &self.config.font);
        self.popups.levels.truncate(level + 1);
        self.popups.levels.push(Level {
            open,
            name: name.clone(),
            parent_item: Some(item),
        });
        Action::Redraw
    }

    fn refresh_menus(&mut self) {
        let rebuilt: Vec<Option<Menu>> = self
            .popups
            .levels
            .iter()
            .map(|l| self.build_menu(&l.name))
            .collect();
        let (bounds, font) = (self.bounds(), &self.config.font);
        for (level, menu) in self.popups.levels.iter_mut().zip(rebuilt) {
            if let Some(menu) = menu {
                let highlight = level.open.highlight;
                level.open = Open::at(menu, level.open.frame.x, level.open.frame.y, bounds, font);
                level.open.highlight = highlight;
            }
        }
    }

    fn entry<'c>(
        &self,
        config: &'c crate::config::Config,
        level: usize,
        item: usize,
    ) -> Option<&'c Entry> {
        config
            .menus
            .get(&self.popups.levels[level].name)?
            .entries
            .get(item)
    }

    fn build_menu(&self, name: &str) -> Option<Menu> {
        let def = self.config.menus.get(name)?;
        let items = def.entries.iter().map(|e| self.menu_item(e)).collect();
        Some(Menu {
            title: def.title.clone(),
            items,
        })
    }

    fn menu_item(&self, e: &Entry) -> Item {
        let calls = e.command.as_deref().map(command::parse);
        let defined = |name: &str| self.config.menus.get(name).is_some();
        let shaded = match (&calls, &e.submenu) {
            (Some(Ok(calls)), _) => !calls.iter().all(|c| super::commands::known(&c.name)),
            (Some(Err(_)), _) => true,
            (None, Some(Submenu::Menu(name))) => !defined(name),
            (None, _) => true,
        };
        Item {
            label: e.label.clone(),
            submenu: matches!(&e.submenu, Some(Submenu::Menu(name)) if defined(name)),
            separator_after: e.separator_after,
            ticked: matches!(&calls, Some(Ok(calls)) if self.ticked(calls)),
            shaded,
            shortcut: match &calls {
                Some(Ok(calls)) => self.config.keys.key_for(calls).map(|s| s.label()),
                _ => None,
            },
        }
    }

    /// What the highlighted entry of the innermost menu does, shown in the
    /// bottom line like RISC OS interactive help.
    pub(super) fn hover_help(&self) -> Option<String> {
        let level = self
            .popups
            .levels
            .iter()
            .rposition(|l| l.open.highlight.is_some())?;
        let item = self.popups.levels[level].open.highlight?;
        let entry = self.entry(&self.config, level, item)?;
        let help = match (entry.command.as_deref().map(command::parse), &entry.submenu) {
            (Some(Ok(calls)), _) => {
                let first = calls.first().and_then(|c| super::commands::find(&c.name));
                first.map_or_else(
                    || "Not available in this version".to_string(),
                    |c| c.help.to_string(),
                )
            }
            (_, Some(Submenu::Menu(name))) => format!("Move right to open the {name} menu"),
            _ => "Not available in this version".to_string(),
        };
        Some(help)
    }

    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.layout.w, self.layout.h)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Input, test_editor};
    use super::*;
    use crate::keymap::{Key, Stroke};

    fn centre(ed: &Editor, level: usize, label: &str) -> (i32, i32) {
        let open = &ed.popups.levels[level].open;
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
        (ed.popups.levels[level].open.items[0].right() - 3, y)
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
            assert_eq!(ed.popups.levels.len(), want, "hover at {at:?}");
        }
        assert_eq!(ed.popups.levels[1].open.menu.title, "Display");
    }

    #[test]
    fn select_runs_command_and_closes() {
        let mut ed = test_editor("one\ntwo\n", 5);
        open_misc_delete(&mut ed);
        assert_eq!(
            ed.popups.levels.len(),
            3,
            "clicking a submenu entry opens it"
        );
        click(&mut ed, 2, "Delete line", Button::Select);
        assert_eq!(ed.text(), b"one\n");
        assert!(!ed.popups.is_open());
    }

    #[test]
    fn adjust_keeps_menus_and_updates_ticks() {
        let mut ed = test_editor("", 0);
        press(&mut ed, (200, 150), Button::Menu);
        hover_arrow(&mut ed, 0, "Edit");
        let overwrite = |ed: &Editor| ed.popups.levels[1].open.menu.items[0].ticked;
        assert!(!overwrite(&ed));
        click(&mut ed, 1, "Overwrite", Button::Adjust);
        assert_eq!(
            (ed.popups.levels.len(), overwrite(&ed), ed.overwrite),
            (2, true, true)
        );
    }

    #[test]
    fn bundled_menus_have_no_shaded_entries() {
        let ed = test_editor("", 0);
        for name in ed.config.menus.names() {
            let menu = ed.build_menu(name).expect("menu builds");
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
        let menu = ed.build_menu(WINDOW_MENU).expect("menu builds");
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
            let items = &ed.popups.levels[1].open.menu.items;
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
        assert_eq!(ed.popups.levels.len(), 1);
        assert!(ed.popups.levels[0].open.frame.x < 20);
    }
}
