use std::{path::PathBuf, sync::Arc};

use gpui_kit::{prelude::FluentBuilder, *};

use crate::{
    feature::{self, Orphan},
    form::{button, checkbox},
    sidebar::tilde,
    theme::Theme,
};

pub enum Event {
    /// fechou o diálogo; a busca ou a exclusão em curso continua
    Close,
    /// a busca terminou com algo para rever
    Ready,
    Done(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Searching,
    Measuring,
    Ready,
    Deleting,
}

/// Compara o disco com as features; roda na busca e de novo antes de apagar.
pub type Scan = Arc<dyn Fn() -> Result<Vec<Orphan>, String> + Send + Sync>;

/// "Limpeza": o que está no disco e nenhuma feature reconhece, para apagar com confirmação.
pub struct Cleanup {
    items: Vec<(Orphan, bool)>,
    phase: Phase,
    scan: Scan,
    focus: FocusHandle,
    theme: Theme,
}

impl EventEmitter<Event> for Cleanup {}

impl Cleanup {
    pub fn new(scan: Scan, theme: Theme, cx: &mut Context<Self>) -> Self {
        let search = scan.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { search() })
                .await;
            let found = match found {
                Ok(f) if !f.is_empty() => f,
                r => {
                    let msg = match r {
                        Err(e) => format!("Limpeza: a busca falhou ({e})"),
                        _ => "Limpeza: nada sobrando".into(),
                    };
                    let _ = this.update(cx, |_, cx| cx.emit(Event::Done(msg)));
                    return;
                }
            };
            let paths: Vec<PathBuf> = found
                .iter()
                .filter_map(|o| match o {
                    Orphan::Worktree { path, .. } => Some(path.clone()),
                    _ => None,
                })
                .collect();
            let _ = this.update(cx, |this, cx| {
                this.items = found
                    .into_iter()
                    .map(|o| {
                        let s = o.safe();
                        (o, s)
                    })
                    .collect();
                this.phase = Phase::Measuring;
                cx.notify();
            });
            for group in paths.chunks(feature::SCAN_JOBS) {
                let sizes = futures::future::join_all(group.iter().map(|p| {
                    let p = p.clone();
                    cx.background_executor().spawn(async move {
                        let n = feature::dir_size(&p);
                        (p, n)
                    })
                }))
                .await;
                let measuring = this.update(cx, |this, cx| {
                    for (o, _) in &mut this.items {
                        if let Orphan::Worktree { path, size, .. } = o
                            && let Some((_, n)) = sizes.iter().find(|(p, _)| p == path)
                        {
                            *size = Some(*n);
                        }
                    }
                    cx.notify();
                    this.phase == Phase::Measuring
                });
                if !measuring.unwrap_or(false) {
                    return;
                }
            }
            // ordena só no fim, para a lista não pular enquanto o usuário marca
            let _ = this.update(cx, |this, cx| {
                if this.phase != Phase::Measuring {
                    return;
                }
                this.items
                    .sort_by_key(|(o, _)| std::cmp::Reverse(size_of(o)));
                this.phase = Phase::Ready;
                cx.emit(Event::Ready);
                cx.notify();
            });
        })
        .detach();
        Self {
            items: Vec::new(),
            phase: Phase::Searching,
            scan,
            focus: cx.focus_handle(),
            theme,
        }
    }

    pub fn show(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = theme;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn working(&self) -> bool {
        self.phase != Phase::Ready
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// O texto do botão da lateral.
    pub fn status(&self) -> String {
        match self.phase {
            Phase::Searching | Phase::Measuring => "Limpeza · procurando…".into(),
            Phase::Ready => format!("Limpeza · {} para rever", self.items.len()),
            Phase::Deleting => "Limpeza · apagando…".into(),
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Searching | Phase::Deleting) {
            return;
        }
        let chosen: Vec<Orphan> = self
            .items
            .iter()
            .filter(|(_, on)| *on)
            .map(|(o, _)| o.clone())
            .collect();
        if chosen.is_empty() {
            return cx.emit(Event::Close);
        }
        self.phase = Phase::Deleting;
        cx.emit(Event::Close);
        cx.notify();
        let scan = self.scan.clone();
        cx.spawn(async move |this, cx| {
            let msg = cx
                .background_executor()
                .spawn(async move {
                    match scan() {
                        Ok(now) => remove_all(chosen, &now),
                        Err(e) => format!("Limpeza: nada apagado, não deu para reconferir ({e})"),
                    }
                })
                .await;
            let _ = this.update(cx, |_, cx| cx.emit(Event::Done(msg)));
        })
        .detach();
    }
}

/// Apaga só o que continua igual em `now`: a lista pode ter ficado horas esperando.
fn remove_all(chosen: Vec<Orphan>, now: &[Orphan]) -> String {
    let total = chosen.len();
    let keep: Vec<Orphan> = chosen
        .into_iter()
        .map(|mut o| {
            if let Orphan::Worktree { size, .. } = &mut o {
                *size = None;
            }
            o
        })
        .filter(|o| now.contains(o))
        .collect();
    let skipped = total - keep.len();
    let errors: Vec<String> = keep.iter().filter_map(|o| o.remove().err()).collect();
    let n = keep.len() - errors.len();
    let s = if n == 1 { "" } else { "s" };
    let mut msg = format!(
        "Limpeza: {n} ite{} apagado{s}",
        if n == 1 { "m" } else { "ns" }
    );
    if skipped > 0 {
        msg.push_str(&format!(" · {skipped} fora: mudou desde a busca"));
    }
    if let Some(e) = errors.first() {
        msg.push_str(&format!(" · {} com falha ({e})", errors.len()));
    }
    msg
}

fn size_of(o: &Orphan) -> u64 {
    match o {
        Orphan::Worktree { size, .. } => size.unwrap_or(0),
        _ => 0,
    }
}

impl Render for Cleanup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .max_h(px(340.))
            .id("cl-list")
            .overflow_y_scroll();
        let chosen = || self.items.iter().filter(|(_, on)| *on);
        let count = chosen().count();
        let total: u64 = chosen().map(|(o, _)| size_of(o)).sum();
        if self.phase == Phase::Searching {
            list = list.child(
                div()
                    .text_color(t.muted)
                    .child("Procurando… pode fechar: a busca continua e avisa no fim."),
            );
        }
        for (i, (o, on)) in self.items.iter().enumerate() {
            let (name, why) = o.label();
            list = list.child(
                div()
                    .id(i)
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(it) = this.items.get_mut(i) {
                            it.1 = !it.1;
                        }
                        cx.notify();
                    }))
                    .child(checkbox(&t, *on))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_family(t.mono.clone())
                                    .text_size(px(13.))
                                    .child(tilde(&name)),
                            )
                            .child(div().text_size(px(13.)).text_color(t.muted).child(why)),
                    ),
            );
        }
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() {
                "escape" => cx.emit(Event::Close),
                "enter" => this.apply(cx),
                _ => {}
            }))
            .w(px(480.))
            .max_w_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .bg(t.raise)
            .border_1()
            .border_color(t.line)
            .rounded(px(8.))
            .shadow_lg()
            .text_color(t.fg)
            .font_family(t.sans)
            .text_size(px(14.))
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Limpeza"))
            .child(div().text_color(t.muted).child(
                "O que está no disco e nenhuma feature reconhece. Branch local e worktree com mudanças vêm desmarcadas; apagar uma worktree mantém a branch. Worktree aberta fora do Maestro (outro terminal ou editor) não é detectada.",
            ))
            .child(list)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(button(&t, "cl-no", "Fechar", false).on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))))
                    .when(count > 0, |d| {
                        d.child(
                            button(&t, "cl-ok", &if self.phase == Phase::Deleting {
                                    "Apagando…".to_string()
                                } else if total > 0 {
                                    format!("Apagar {count} · {}", feature::fmt_size(total))
                                } else {
                                    format!("Apagar {count}")
                                }, false)
                                .text_color(rgb(0xff5555))
                                .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Orphan, feature, remove_all};
    use std::{path::PathBuf, process::Command};

    #[test]
    fn o_que_mudou_desde_a_busca_nao_e_apagado() {
        let root = std::env::temp_dir().join(format!("maestro-cl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "x"]);
        for n in ["limpa", "mudou", "aberta"] {
            let p = root.join(n);
            git(&["worktree", "add", "-q", "-b", n, &p.to_string_lossy()]);
        }
        let scan = |in_use: &[PathBuf]| -> Vec<Orphan> {
            feature::orphans(&[], std::slice::from_ref(&repo), in_use)
                .into_iter()
                .filter(|o| matches!(o, Orphan::Worktree { repo: r, .. } if *r == repo))
                .collect()
        };
        let mut chosen = scan(&[]);
        assert_eq!(chosen.len(), 3);
        for o in &mut chosen {
            if let Orphan::Worktree { size, .. } = o {
                *size = Some(1);
            }
        }
        std::fs::write(root.join("mudou/novo.txt"), "trabalho").unwrap();
        let msg = remove_all(chosen, &scan(&[root.join("aberta")]));
        assert!(!root.join("limpa").exists());
        assert!(root.join("mudou/novo.txt").exists());
        assert!(root.join("aberta").exists());
        assert!(
            msg.contains("1 item apagado") && msg.contains("2 "),
            "{msg}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
