use gpui_kit::{prelude::FluentBuilder, *};

use crate::{palette_cmd::Cmd, theme::Theme};

pub enum Entry {
    Item {
        label: String,
        key: &'static str,
        danger: bool,
        cmd: Cmd,
    },
    Sep,
}

pub fn item(label: impl Into<String>, key: &'static str, cmd: Cmd) -> Entry {
    Entry::Item {
        label: label.into(),
        key,
        danger: false,
        cmd,
    }
}

pub fn danger(label: impl Into<String>, key: &'static str, cmd: Cmd) -> Entry {
    Entry::Item {
        label: label.into(),
        key,
        danger: true,
        cmd,
    }
}

pub struct ContextMenu {
    pub at: Point<Pixels>,
    pub entries: Vec<Entry>,
    pub sel: usize,
}

impl ContextMenu {
    pub fn new(at: Point<Pixels>, entries: Vec<Entry>) -> Self {
        let sel = entries
            .iter()
            .position(|e| matches!(e, Entry::Item { .. }))
            .unwrap_or(0);
        Self { at, entries, sel }
    }

    pub fn step(&mut self, d: i32) {
        let n = self.entries.len() as i32;
        if n == 0 {
            return;
        }
        let mut i = self.sel as i32;
        for _ in 0..n {
            i = (i + d).rem_euclid(n);
            if matches!(self.entries[i as usize], Entry::Item { .. }) {
                self.sel = i as usize;
                return;
            }
        }
    }

    pub fn chosen(&self, i: usize) -> Option<Cmd> {
        match self.entries.get(i)? {
            Entry::Item { cmd, .. } => Some(cmd.clone()),
            Entry::Sep => None,
        }
    }

    pub fn render(
        &self,
        t: &Theme,
        on_pick: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
        on_out: impl Fn(&mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let mut list = div()
            .id("ctx-menu")
            .occlude()
            .min_w(px(220.))
            .p(px(4.))
            .flex()
            .flex_col()
            .bg(t.raise)
            .border_1()
            .border_color(t.line)
            .rounded(px(6.))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(t.fg)
            .font_family(t.sans)
            .on_mouse_down_out(move |_, w, cx| on_out(w, cx));
        for (i, e) in self.entries.iter().enumerate() {
            list = list.child(match e {
                Entry::Sep => div().my(px(4.)).h(px(1.)).bg(t.line).into_any_element(),
                Entry::Item {
                    label, key, danger, ..
                } => {
                    let pick = on_pick.clone();
                    div()
                        .id(ElementId::Name(SharedString::from(format!("ctx-{i}"))))
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .when(i == self.sel, |d| d.bg(t.accent_soft))
                        .hover(|d| d.bg(t.accent_soft))
                        .text_color(if *danger { t.bad } else { t.fg })
                        .on_click(move |_, w, cx| pick(i, w, cx))
                        .child(div().flex_1().child(label.clone()))
                        .children((!key.is_empty()).then(|| {
                            div()
                                .font_family(t.mono.clone())
                                .text_size(px(11.))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(t.comment)
                                .child(*key)
                        }))
                        .into_any_element()
                }
            });
        }
        deferred(
            anchored()
                .position(self.at)
                .snap_to_window_with_margin(px(8.))
                .child(list),
        )
        .with_priority(2)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ContextMenu, Entry, item};
    use crate::palette_cmd::Cmd;
    use gpui_kit::{point, px};

    #[test]
    fn setas_pulam_separador_e_dao_a_volta() {
        let mut m = ContextMenu::new(
            point(px(0.), px(0.)),
            vec![
                Entry::Sep,
                item("a", "", Cmd::Help),
                Entry::Sep,
                item("b", "", Cmd::Home),
            ],
        );
        assert_eq!(m.sel, 1);
        m.step(1);
        assert_eq!(m.sel, 3);
        assert_eq!(m.chosen(m.sel), Some(Cmd::Home));
        m.step(1);
        assert_eq!(m.sel, 1);
        m.step(-1);
        assert_eq!(m.sel, 3);
        assert_eq!(m.chosen(0), None);
    }
}
