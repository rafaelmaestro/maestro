//! O modo Agentes (Alt+9): quem precisa de você, quem está cuidando sozinho, e o detalhe de cada um.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use gpui_kit::{prelude::FluentBuilder, *};
use serde_json::json;

use crate::{
    agents::{self, Event as Ev, Inst, Kind, Limits, Owner, Pose, State, Status},
    form::{FieldEvent, TextField, button},
    herdr::Herdr,
    mergeavel::Mergeavel,
    mrs::Row,
    nitzsche::Nitzsche,
    sidebar::{AttItem, Go},
    theme::Theme,
};

pub enum Event {
    Toast(String),
    /// o pane do agente abriu no terminal: o shell volta para Features para ele aparecer
    ShowTerminal,
    /// o estado mudou: a Fila e o contador da barra releem
    Changed,
    /// (chave da instância, pergunta ou pronto, título do aviso, texto)
    Notify(String, bool, String, String),
    /// "Ver relatório" do Nitzsche: (`path!iid`, relatório, sha revisada, custo)
    Report(String, crate::mrs::Report, String, f64),
}

/// O PNG de uma pose, decodificado uma vez por processo.
pub fn image_of(bytes: &'static [u8]) -> Arc<Image> {
    static CACHE: OnceLock<Mutex<HashMap<usize, Arc<Image>>>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(bytes.as_ptr() as usize)
        .or_insert_with(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
        .clone()
}

/// O título sem o "Draft:" do GitLab; o draft vira etiqueta.
fn title_of(t: &str) -> (bool, &str) {
    let l = t.trim_start();
    match l.get(..6) {
        Some(p) if p.eq_ignore_ascii_case("draft:") => (true, l[6..].trim_start()),
        _ => (false, t),
    }
}

pub fn money(v: f64) -> String {
    format!("US$ {v:.2}").replace('.', ",")
}

pub fn pose_color(t: &Theme, p: Pose) -> Hsla {
    match p {
        Pose::Work => t.cyan,
        Pose::Ask => t.orange,
        Pose::Sleep => t.comment,
        Pose::Ready => t.ok,
        Pose::Stuck => rgb(0xff5555).into(),
    }
}

/// O retrato com o anel do estado (o anel é borda: não faz parte da imagem).
pub fn portrait(t: &Theme, bytes: &'static [u8], p: Pose, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .border_2()
        .border_color(pose_color(t, p))
        .overflow_hidden()
        .child(img(image_of(bytes)).size(px(size)))
}

pub struct AgentsView {
    mergeavel: Arc<Mergeavel>,
    nitzsche: Arc<Nitzsche>,
    kinds: Vec<Arc<dyn Kind>>,
    state: Arc<Mutex<State>>,
    snap: State,
    running: Arc<Mutex<HashSet<String>>>,
    now: Arc<Mutex<HashMap<String, String>>>,
    taken: HashMap<String, String>,
    busy: bool,
    sel: Option<String>,
    seen: HashSet<String>,
    hist: bool,
    /// "Sem nada a fazer" aberto (pulados, aprovados, você revisou)
    quiet: bool,
    /// a revisão automática ligada (`enabled` do `ai-review.json`): "Pausar o Nitzsche"
    nz_on: bool,
    answer: Entity<TextField>,
    herdr: Option<Arc<Herdr>>,
    focus: FocusHandle,
    theme: Theme,
    _repaint: Option<Task<()>>,
}

impl EventEmitter<Event> for AgentsView {}

impl AgentsView {
    pub fn new(theme: Theme, herdr: Option<Arc<Herdr>>, cx: &mut Context<Self>) -> Self {
        let mergeavel = Arc::new(Mergeavel::new());
        let nitzsche = Arc::new(Nitzsche::new());
        let kinds: Vec<Arc<dyn Kind>> = vec![mergeavel.clone(), nitzsche.clone()];
        let old = std::env::var_os("MAESTRO_MR_WATCH").map_or_else(
            || {
                std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                    .join(".local/share/maestro/mr-watch.json")
            },
            std::path::PathBuf::from,
        );
        let _ = std::fs::remove_file(old);
        let mut state = State::load();
        crate::nitzsche::migrate(&mut state);
        let names: Vec<&str> = kinds.iter().map(|k| k.def().name.as_str()).collect();
        state.retain_agents(&names);
        let answer =
            cx.new(|cx| TextField::new(theme.clone(), "", "Sua resposta…", false, false, cx));
        cx.subscribe(&answer, |this, _, e: &FieldEvent, cx| {
            if matches!(e, FieldEvent::Submit) {
                this.act(cx);
            }
        })
        .detach();
        Self {
            mergeavel,
            nitzsche,
            kinds,
            snap: state.clone(),
            state: Arc::new(Mutex::new(state)),
            running: Arc::default(),
            now: Arc::default(),
            taken: HashMap::new(),
            busy: false,
            sel: None,
            seen: HashSet::new(),
            hist: false,
            quiet: false,
            nz_on: crate::ai_review::Config::load().enabled,
            answer,
            herdr,
            focus: cx.focus_handle(),
            theme,
            _repaint: None,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn waiting(&self) -> usize {
        self.snap.insts.values().filter(|i| i.needs_user()).count()
    }

    pub fn select(&mut self, key: &str, cx: &mut Context<Self>) {
        self.sel = Some(key.to_string());
        self.seen.insert(key.to_string());
        cx.emit(Event::Changed);
        self.hist = false;
        cx.notify();
    }

    fn kind(kinds: &[Arc<dyn Kind>], agent: &str) -> Option<Arc<dyn Kind>> {
        kinds.iter().find(|k| k.def().name == agent).cloned()
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        if let Ok(s) = self.state.try_lock() {
            self.snap = s.clone();
        }
        cx.emit(Event::Changed);
        cx.notify();
    }

    /// Os itens da Fila: quem precisa de você e quem ficou pronto (até você abrir o detalhe).
    pub fn attention(&self) -> Vec<AttItem> {
        let mut q = vec![];
        for (k, i) in &self.snap.insts {
            let title = Self::kind(&self.kinds, &i.agent)
                .map_or_else(String::new, |k| k.def().title.clone());
            if i.needs_user() {
                q.push(AttItem {
                    p: 0,
                    tag: "agente",
                    text: format!("{title} · {}: {}", i.info.reference, self.line(k, i)),
                    go: Go::Agent(k.clone()),
                });
            } else if i.ready()
                && !self.seen.contains(k)
                && Self::kind(&self.kinds, &i.agent).is_some_and(|k| k.ready_notifies())
            {
                q.push(AttItem {
                    p: 2,
                    tag: "agente",
                    text: format!("{title} · {} {}", i.info.reference, self.word(k, i)),
                    go: Go::Agent(k.clone()),
                });
            }
        }
        q
    }

    /// O retrato da instância na pose de agora (o aviso do mascote).
    pub fn portrait_of(&self, key: &str) -> Option<Arc<Image>> {
        let i = self.snap.insts.get(key)?;
        let b = self.bytes(i, self.pose(key, i));
        (!b.is_empty()).then(|| image_of(b))
    }

    fn emit_events(&mut self, events: Vec<Ev>, cx: &mut Context<Self>) {
        for e in events {
            let (key, ask, notice) = match e {
                Ev::NeedsUser(k) => (k, true, None),
                Ev::Ready(k) => (k, false, None),
                Ev::Notice(k, n) => (k, false, Some(n)),
                Ev::Gone(_) => continue,
            };
            let Some(i) = self.snap.insts.get(&key) else {
                continue;
            };
            let title = Self::kind(&self.kinds, &i.agent)
                .map_or_else(String::new, |k| k.def().title.clone());
            let text = if ask {
                i.ask
                    .clone()
                    .or_else(|| i.stuck.clone())
                    .or_else(|| {
                        i.user_open()
                            .map(|x| format!("{}: {}", self.word(&key, i), x.detail))
                    })
                    .unwrap_or_default()
            } else {
                notice.unwrap_or_else(|| self.word(&key, i))
            };
            cx.emit(Event::Notify(
                key.clone(),
                ask,
                format!("{title} · {}", i.info.reference),
                text,
            ));
        }
    }

    /// Uma volta do heartbeat: a inbox "Meus" chega do polling de 60 s.
    /// `review`: "Para revisar" e o grupo (o Nitzsche); `None` quando a leitura falhou.
    pub fn tick(
        &mut self,
        me: String,
        rows: Vec<Row>,
        review: Option<Vec<Row>>,
        cx: &mut Context<Self>,
    ) {
        self.mergeavel.set_rows(&me, rows);
        self.nitzsche.set_rows(review);
        self.nz_on = crate::ai_review::Config::load().enabled;
        self.round(cx);
    }

    /// Lê os itens de todos e roda o que estiver devido (a volta do heartbeat, ou logo depois de uma execução).
    fn round(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let (kinds, state, running, herdr) = (
            self.kinds.clone(),
            self.state.clone(),
            self.running.clone(),
            self.herdr.clone(),
        );
        let mut taken = self.taken.clone();
        cx.spawn(async move |this, cx| {
            let (events, keys, taken) = cx
                .background_executor()
                .spawn(async move {
                    if let Some(h) = &herdr {
                        let panes = h.panes().map(|v| v.to_string()).unwrap_or_default();
                        taken.retain(|_, p| panes.contains(p.as_str()));
                    }
                    let memos = agents::memos(&state.lock().unwrap());
                    let active: Vec<_> = kinds.iter().filter(|k| k.active()).cloned().collect();
                    let fetched: Vec<_> = active
                        .iter()
                        .map(|k| agents::collect(k.as_ref(), &memos))
                        .collect();
                    let run = running.lock().unwrap().clone();
                    let mut events = vec![];
                    let mut gone = vec![];
                    let keys = {
                        let mut st = state.lock().unwrap();
                        for (k, f) in active.iter().zip(fetched) {
                            let (e, g) = agents::apply(k.as_ref(), &mut st, f, &run);
                            events.extend(e);
                            gone.extend(g.into_iter().map(|i| (k.clone(), i)));
                        }
                        let mut hold: HashSet<String> = taken.keys().cloned().collect();
                        hold.extend(Self::held(&kinds, &st));
                        let keys = agents::due(&mut st, &run, &hold, &Limits::from_env());
                        st.save();
                        keys
                    };
                    for (k, i) in gone {
                        k.gone(&i);
                    }
                    (events, keys, taken)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.taken = taken;
                this.sync(cx);
                this.emit_events(events, cx);
                this.launch(keys, cx);
            });
        })
        .detach();
    }

    /// As instâncias de tipos parados nesta volta (`Kind::active`) ou pausados: não rodam.
    fn held(kinds: &[Arc<dyn Kind>], st: &State) -> Vec<String> {
        let off: Vec<&Arc<dyn Kind>> = kinds.iter().filter(|k| !k.active() || k.paused()).collect();
        st.insts
            .iter()
            .filter(|(_, i)| off.iter().any(|k| k.def().name == i.agent && !k.forced(i)))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Roda o que está devido sem reler o GitLab (depois de uma resposta ou de "Tentar de novo").
    fn kick(&mut self, cx: &mut Context<Self>) {
        let keys = {
            let run = self.running.lock().unwrap().clone();
            let mut taken: HashSet<String> = self.taken.keys().cloned().collect();
            let Ok(mut st) = self.state.try_lock() else {
                return;
            };
            taken.extend(Self::held(&self.kinds, &st));
            let k = agents::due(&mut st, &run, &taken, &Limits::from_env());
            st.save();
            k
        };
        self.sync(cx);
        self.launch(keys, cx);
    }

    fn launch(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        for key in keys {
            let Some(kind) = self
                .snap
                .insts
                .get(&key)
                .and_then(|i| Self::kind(&self.kinds, &i.agent))
            else {
                continue;
            };
            self.running.lock().unwrap().insert(key.clone());
            let what = self.snap.insts.get(&key).map(|i| {
                let open: Vec<&str> = i
                    .items
                    .iter()
                    .filter(|x| x.open_for_agent())
                    .map(|x| x.label.as_str())
                    .collect();
                format!(
                    "{} · {}: {}",
                    kind.def().title,
                    i.info.reference,
                    if open.is_empty() {
                        "sua resposta".into()
                    } else {
                        open.join(", ").to_lowercase()
                    }
                )
            });
            if let Some(w) = what {
                cx.emit(Event::Toast(w));
            }
            let (state, now, k2) = (self.state.clone(), self.now.clone(), key.clone());
            cx.spawn(async move |this, cx| {
                let (events, toast) = cx
                    .background_executor()
                    .spawn(async move {
                        let info = state.lock().unwrap().insts.get(&k2).map(|i| i.info.clone());
                        let done = |k: &dyn Kind| {
                            if let Some(i) = &info {
                                k.finished(i);
                            }
                        };
                        let job = info
                            .clone()
                            .ok_or_else(|| "instância sumiu".to_string())
                            .and_then(|i| kind.workspace(&i))
                            .and_then(|dir| {
                                let mut st = state.lock().unwrap();
                                agents::start_with(kind.as_ref(), &mut st, &k2, dir)
                            });
                        let job = match job {
                            Ok(j) => j,
                            Err(e) => {
                                let mut st = state.lock().unwrap();
                                if let Some(i) = st.insts.get_mut(&k2) {
                                    i.log(format!("não consegui preparar a pasta: {e}"));
                                    i.last_sent.clear();
                                }
                                st.save();
                                drop(st);
                                done(kind.as_ref());
                                return (vec![], None);
                            }
                        };
                        {
                            let mut st = state.lock().unwrap();
                            if let Some(i) = st.insts.get_mut(&k2) {
                                for n in &job.notes {
                                    i.log(n.clone());
                                }
                            }
                        }
                        let n2 = now.clone();
                        let kk = k2.clone();
                        let res = agents::execute(&job, "claude", &move |s| {
                            n2.lock().unwrap().insert(kk.clone(), s);
                        });
                        now.lock().unwrap().remove(&k2);
                        let (before, mut events, publish) = {
                            let mut st = state.lock().unwrap();
                            let before = st.insts.get(&k2).map_or(0., |i| i.cost);
                            let (e, p) = agents::settle(kind.as_ref(), &mut st, &k2, res);
                            (before, e, p)
                        };
                        if let Some(mut p) = publish {
                            let lines = kind.publish(&p.info, &job.dir, &p.out, &mut p.memo);
                            events.extend(agents::conclude(
                                &mut state.lock().unwrap(),
                                &k2,
                                p,
                                lines,
                            ));
                        }
                        done(kind.as_ref());
                        let st = state.lock().unwrap();
                        let toast = st.insts.get(&k2).map(|i| {
                            format!(
                                "{} · {}: {}",
                                kind.def().title,
                                i.info.reference,
                                i.history.first().map_or("terminou".into(), |h| h.1.clone())
                            )
                            .replace(
                                "execução terminou",
                                &format!("terminou (US$ {:.2})", i.cost - before).replace('.', ","),
                            )
                        });
                        st.save();
                        (events, toast)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.running.lock().unwrap().remove(&key);
                    this.sync(cx);
                    if let Some(t) = toast {
                        cx.emit(Event::Toast(t));
                    }
                    this.emit_events(events, cx);
                    // sem isto o card fica com os itens de antes da execução até a próxima volta
                    this.round(cx);
                });
            })
            .detach();
        }
        self.repaint_while_running(cx);
    }

    /// A linha "agora" muda durante a execução: redesenha a cada segundo enquanto algo roda.
    fn repaint_while_running(&mut self, cx: &mut Context<Self>) {
        if self._repaint.is_some() || self.running.lock().unwrap().is_empty() {
            return;
        }
        self._repaint = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    this.sync(cx);
                    if this.running.lock().unwrap().is_empty() {
                        this._repaint = None;
                        return false;
                    }
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn edit(&mut self, key: &str, f: impl FnOnce(&mut Inst), cx: &mut Context<Self>) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(i) = st.insts.get_mut(key) {
                f(i);
            }
            st.save();
        }
        self.sync(cx);
    }

    /// O botão da pergunta: responder ou tentar de novo.
    fn act(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.current() else { return };
        let Some(i) = self.snap.insts.get(&key) else {
            return;
        };
        if i.ask.is_some() {
            let text = self.answer.read(cx).value.trim().to_string();
            if text.is_empty() {
                return;
            }
            self.edit(
                &key,
                |i| {
                    i.log(format!("você respondeu: {text}"));
                    i.answer = Some(text);
                },
                cx,
            );
            self.answer.update(cx, |a, cx| a.set(String::new(), cx));
        } else if i.stuck.is_some() {
            self.edit(&key, Inst::retry, cx);
        } else if i.user_open().is_some() {
            return self.open_web(cx);
        }
        self.kick(cx);
    }

    fn toggle_nitzsche(&mut self, cx: &mut Context<Self>) {
        let on = !crate::ai_review::Config::load().enabled;
        if let Err(e) = crate::ai_review::Config::set_enabled(on) {
            return cx.emit(Event::Toast(format!("Não consegui gravar a config: {e}")));
        }
        self.nz_on = on;
        cx.emit(Event::Toast(if on {
            "Nitzsche retomado".into()
        } else {
            "Nitzsche pausado: nenhum MR é revisado sozinho".into()
        }));
        self.sync(cx);
        self.kick(cx);
    }

    fn show_report(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self
            .current()
            .and_then(|k| self.snap.insts.get(&k).cloned())
        else {
            return;
        };
        let e: crate::ai_review::Entry = serde_json::from_value(i.memo.clone()).unwrap_or_default();
        let Some(mut rep) = e.report else {
            return cx.emit(Event::Toast("O Nitzsche ainda não revisou este MR".into()));
        };
        // só exibição: o veredito que virou aprovação de verdade nesta sha
        if e.approved_sha.as_deref() == Some(e.sha.as_str()) {
            rep.verdict = "approved".into();
        }
        cx.emit(Event::Report(i.info.key.clone(), rep, e.sha, i.cost));
    }

    /// O Nitzsche de cada MR (`path!iid`) para "Para revisar": chave do estado, pose e veredito.
    pub fn reviewers(&self) -> HashMap<String, (String, Pose, String)> {
        self.snap
            .insts
            .iter()
            .filter(|(_, i)| i.agent == "nitzsche" && !i.info.key.is_empty())
            .map(|(k, i)| {
                (
                    i.info.key.clone(),
                    (k.clone(), self.pose(k, i), self.word(k, i)),
                )
            })
            .collect()
    }

    /// A barra do topo: o Nitzsche ligado (quantos revisando, gasto do dia) ou pausado, e o botão.
    /// O cabeçalho de "MRs dos outros": o Nitzsche, o que ele está fazendo e o Pausar.
    fn nitzsche_head(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme.clone();
        let on = self.nz_on;
        let revising = self
            .running
            .lock()
            .unwrap()
            .iter()
            .filter(|k| k.starts_with("nitzsche:"))
            .count();
        let spent = (self.snap.day == agents::today())
            .then(|| self.snap.spent_by.get("nitzsche").copied())
            .flatten()
            .unwrap_or_default();
        div()
            .mt(px(18.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("MRs dos outros"))
            .child(div().text_size(px(12.)).text_color(self.color_of("nitzsche")).child("Nitzsche"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(if on { t.muted } else { t.orange })
                    .child(if on {
                        format!(
                            "revisa sozinho Para revisar e o grupo · {revising} revisando · hoje {}",
                            money(spent)
                        )
                    } else {
                        "pausado: nenhum MR é revisado sozinho, a memória fica".into()
                    }),
            )
            .child(
                button(
                    &t,
                    "ag-nz",
                    if on { "Pausar o Nitzsche" } else { "Retomar o Nitzsche" },
                    !on,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_nitzsche(cx))),
            )
    }

    fn color_of(&self, agent: &str) -> Hsla {
        self.kinds
            .iter()
            .find(|k| k.def().name == agent)
            .and_then(|k| u32::from_str_radix(k.def().color.trim_start_matches('#'), 16).ok())
            .map_or(self.theme.accent, |c| rgb(c).into())
    }

    /// Uma linha da lista compacta do Nitzsche.
    fn nz_row(&self, k: &str, i: &Inst, dim: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme.clone();
        let on = self.current().as_deref() == Some(k);
        let p = self.pose(k, i);
        let word = self.word(k, i);
        let (draft, title) = title_of(&i.info.title);
        let key = k.to_string();
        div()
            .id(SharedString::from(format!("ag-z-{k}")))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(if on { rgb(0x353748).into() } else { t.raise })
            .border_1()
            .border_color(if on {
                t.accent
            } else {
                gpui_kit::transparent_black()
            })
            .when(dim, |d| d.opacity(0.6))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select(&key, cx)))
            .child(portrait(&t, self.bytes(i, p), p, 28.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(draft, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(t.line)
                                .text_size(px(11.))
                                .text_color(t.muted)
                                .child("draft"),
                        )
                    })
                    .child(div().min_w_0().truncate().child(title.to_string())),
            )
            .child(
                div()
                    .w(px(240.))
                    .flex_none()
                    .truncate()
                    .font_family(t.mono.clone())
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child(format!("{} · {}", i.info.reference, i.info.branch)),
            )
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(px(12.5))
                    .text_color(if dim || word == "pausado" || i.paused {
                        t.muted
                    } else {
                        pose_color(&t, p)
                    })
                    .child(if i.paused {
                        "pausado por você".to_string()
                    } else {
                        word
                    }),
            )
    }

    /// Um botão extra do tipo ("Revisar agora", "Pular").
    fn kind_action(&mut self, name: &'static str, cx: &mut Context<Self>) {
        let Some(key) = self.current() else { return };
        if self.running.lock().unwrap().contains(&key) {
            return cx.emit(Event::Toast(
                "O agente está rodando: espere a execução terminar".into(),
            ));
        }
        let Some(kind) = self
            .snap
            .insts
            .get(&key)
            .and_then(|i| Self::kind(&self.kinds, &i.agent))
        else {
            return;
        };
        let mut msg = None;
        self.edit(&key, |i| msg = kind.act(name, i), cx);
        if let Some(m) = msg {
            cx.emit(Event::Toast(m));
        }
        self.kick(cx);
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.current() else { return };
        self.edit(
            &key,
            |i| {
                i.paused = !i.paused;
                i.log(if i.paused {
                    "pausado por você"
                } else {
                    "retomado por você"
                });
            },
            cx,
        );
        if !self.snap.insts.get(&key).is_some_and(|i| i.paused) {
            self.kick(cx);
        }
    }

    fn open_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.current() else { return };
        if self.running.lock().unwrap().contains(&key) {
            return cx.emit(Event::Toast(
                "O agente está rodando: espere a execução terminar".into(),
            ));
        }
        let Some(i) = self.snap.insts.get(&key) else {
            return;
        };
        let (Some(dir), Some(session), Some(h)) =
            (i.dir.clone(), i.session.clone(), self.herdr.clone())
        else {
            return cx.emit(Event::Toast("O agente ainda não rodou neste MR".into()));
        };
        let label = i.info.reference.clone();
        let target = h.panes().ok().and_then(|v| {
            v["panes"]
                .as_array()?
                .iter()
                .find(|p| p["focused"] == true)
                .and_then(|p| p["pane_id"].as_str().map(String::from))
        });
        let r = h.call(
            "pane.split",
            json!({ "direction": "right", "cwd": dir, "target_pane_id": target, "focus": true }),
        );
        let pane = r
            .ok()
            .and_then(|v| v["pane"]["pane_id"].as_str().map(String::from));
        let Some(p) = pane else {
            return cx.emit(Event::Toast("O herdr não abriu o terminal".into()));
        };
        let _ = h.call(
            "pane.send_text",
            json!({ "pane_id": p, "text": format!("claude --resume {session}\r") }),
        );
        self.taken.insert(key, p);
        cx.emit(Event::ShowTerminal);
        cx.emit(Event::Toast(format!(
            "Sessão do agente de {label} num pane ao lado: feche o pane para ele voltar a rodar"
        )));
        cx.notify();
    }

    fn open_web(&mut self, cx: &mut Context<Self>) {
        let url = self
            .current()
            .and_then(|k| self.snap.insts.get(&k))
            .and_then(|i| i.info.data["web_url"].as_str().map(String::from));
        match url {
            Some(u) => crate::spawn_reaped(std::process::Command::new("xdg-open").arg(u)),
            None => cx.emit(Event::Toast("Este agente não tem link".into())),
        }
    }

    fn base_budget(&self, i: &Inst) -> f64 {
        Self::kind(&self.kinds, &i.agent).map_or(2., |k| k.def().budget_usd)
    }

    /// Dobra o teto por execução desta instância (US$ 2 → 4 → 8).
    fn raise_budget(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.current() else { return };
        let Some(base) = self.snap.insts.get(&key).map(|i| self.base_budget(i)) else {
            return;
        };
        self.edit(
            &key,
            |i| {
                let b = i.budget.unwrap_or(base) * 2.;
                i.budget = Some(b);
                i.log(format!("teto por execução aumentado para {}", money(b)));
            },
            cx,
        );
    }

    fn raise_daily(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut st) = self.state.lock() {
            let b = st.daily_cap.unwrap_or(Limits::from_env().daily_usd) * 2.;
            st.daily_cap = Some(b);
            st.save();
        }
        self.kick(cx);
    }

    fn daily_hit(&self) -> Option<f64> {
        let cap = self.snap.daily_cap.unwrap_or(Limits::from_env().daily_usd);
        (self.snap.day == agents::today() && self.snap.spent >= cap).then_some(cap)
    }

    fn current(&self) -> Option<String> {
        self.sel
            .clone()
            .filter(|k| self.snap.insts.contains_key(k))
            .or_else(|| {
                // o primeiro que aparece na tela, não um recolhido em "Sem nada a fazer"
                let v = self.ordered();
                v.iter()
                    .find(|(_, i)| crate::nitzsche::done(i).is_none())
                    .or(v.first())
                    .map(|(k, _)| k.clone())
            })
    }

    /// Precisa de você primeiro; o resto na ordem do estado.
    fn ordered(&self) -> Vec<(String, &Inst)> {
        let mut v: Vec<(String, &Inst)> = self
            .snap
            .insts
            .iter()
            .map(|(k, i)| (k.clone(), i))
            .collect();
        v.sort_by_key(|(_, i)| !i.needs_user());
        v
    }

    fn pose(&self, key: &str, i: &Inst) -> Pose {
        Pose::of(i, self.running.lock().unwrap().contains(key))
    }

    fn bytes(&self, i: &Inst, p: Pose) -> &'static [u8] {
        Self::kind(&self.kinds, &i.agent).map_or(&[], |k| k.portrait(p))
    }

    fn word(&self, key: &str, i: &Inst) -> String {
        let running = self.running.lock().unwrap().contains(key);
        let forced = Self::kind(&self.kinds, &i.agent).is_some_and(|k| k.forced(i));
        if i.agent == "nitzsche" && !self.nz_on && !running && !forced {
            return "pausado".into();
        }
        let p = Pose::of(i, running);
        Self::kind(&self.kinds, &i.agent).map_or_else(|| p.word().into(), |k| k.word(i, p, running))
    }

    /// O nome do agente na cor dele (o "· Nitzsche" do card).
    fn name_of(&self, i: &Inst) -> (String, Hsla) {
        Self::kind(&self.kinds, &i.agent).map_or_else(
            || (String::new(), self.theme.muted),
            |k| {
                let d = k.def();
                let c = u32::from_str_radix(d.color.trim_start_matches('#'), 16)
                    .map_or(self.theme.cyan, |c| rgb(c).into());
                (d.title.clone(), c)
            },
        )
    }

    fn line(&self, key: &str, i: &Inst) -> String {
        if let Some(e) = &i.error {
            return e.clone();
        }
        if let Some(a) = &i.ask {
            return a.clone();
        }
        if let Some(s) = &i.stuck {
            return s.clone();
        }
        if let Some(u) = i.user_open() {
            return u.detail.clone();
        }
        if let Some(n) = self.now.lock().unwrap().get(key) {
            return n.clone();
        }
        if i.paused {
            return "pausado por você".into();
        }
        i.items
            .iter()
            .find(|x| x.open_for_agent())
            .or_else(|| i.items.iter().find(|x| x.status != Status::Ok))
            .map_or_else(
                || self.word(key, i),
                |x| format!("{}: {}", x.label, x.detail),
            )
    }

    fn detail(&self, key: &str, i: &Inst, cx: &mut Context<Self>) -> Div {
        let t = self.theme.clone();
        let budget = i.budget.unwrap_or_else(|| self.base_budget(i));
        let p = self.pose(key, i);
        let running = self.running.lock().unwrap().contains(key);
        let ask = i
            .ask
            .clone()
            .map(|a| ("Pergunta para você".to_string(), a, true, "Responder"))
            .or_else(|| {
                i.stuck
                    .clone()
                    .map(|s| ("Parei de tentar".to_string(), s, false, "Tentar de novo"))
            })
            .or_else(|| {
                i.user_open().map(|u| {
                    let mut w = self.word(key, i);
                    w[..1].make_ascii_uppercase();
                    (w, u.detail.clone(), false, "Abrir o MR")
                })
            });
        let (name, name_c) = self.name_of(i);
        let role =
            Self::kind(&self.kinds, &i.agent).map_or_else(String::new, |k| k.def().role.clone());
        let actions = Self::kind(&self.kinds, &i.agent).map_or(&[][..], |k| k.actions());
        let has_report = i.agent == "nitzsche" && !i.memo["report"].is_null();
        let word = self.word(key, i);
        let mut goal: Vec<(String, String, Hsla, &'static str)> = vec![];
        for it in &i.items {
            if goal.iter().any(|g| g.0 == it.label) {
                continue;
            }
            let worst = i
                .items
                .iter()
                .filter(|x| x.label == it.label)
                .find(|x| x.status != Status::Ok)
                .unwrap_or(it);
            let (c, mark) = match (worst.status, worst.owner) {
                (Status::Ok, _) => (t.ok, "✓"),
                (_, Owner::Agent) if running => (t.cyan, "⟳"),
                (_, Owner::Agent) => (rgb(0xff5555).into(), "✗"),
                _ => (rgb(0xf1fa8c).into(), "◷"),
            };
            goal.push((it.label.clone(), worst.detail.clone(), c, mark));
        }
        div()
            .w(px(420.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.panel)
            .border_l_1()
            .border_color(t.line)
            .child(
                div()
                    .id("ag-detail")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .items_center()
                            .child(portrait(&t, self.bytes(i, p), p, 60.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_size(px(12.)).text_color(name_c).child(
                                        format!(
                                            "{name} · {}",
                                            role.split(" · ").next().unwrap_or_default()
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title_of(&i.info.title).1.to_string()),
                                    )
                                    .child(
                                        div()
                                            .id("ag-ref")
                                            .font_family(t.mono.clone())
                                            .text_size(px(12.))
                                            .text_color(t.accent)
                                            .cursor_pointer()
                                            .hover(|d| d.text_color(t.fg))
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.open_web(cx)),
                                            )
                                            .child(format!(
                                                "{} ↗ · {}",
                                                i.info.reference, i.info.branch
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(if word == "pausado" {
                                                t.muted
                                            } else {
                                                pose_color(&t, p)
                                            })
                                            .child(word.clone()),
                                    )
                                    .child(
                                        div()
                                            .id("ag-budget")
                                            .text_size(px(12.))
                                            .text_color(t.muted)
                                            .cursor_pointer()
                                            .hover(|d| d.text_color(t.fg))
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.raise_budget(cx)),
                                            )
                                            .child(format!(
                                                "teto {} por execução · aumentar",
                                                money(budget)
                                            )),
                                    ),
                            ),
                    )
                    .map(|d| match ask {
                        Some((title, text, input, label)) => d.child(
                            div()
                                .p(px(14.))
                                .rounded(px(10.))
                                .border_1()
                                .border_color(t.orange)
                                .bg(Hsla {
                                    a: 0.10,
                                    ..t.orange
                                })
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(div().child(text))
                                .when(input, |d| d.child(self.answer.clone()))
                                .child(
                                    div().flex().child(
                                        button(&t, "ag-act", label, true)
                                            .on_click(cx.listener(|this, _, _, cx| this.act(cx))),
                                    ),
                                ),
                        ),
                        None => d.child(div().text_color(t.muted).child(self.line(key, i))),
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .children(goal.into_iter().map(|(n, d, c, m)| {
                                div()
                                    .flex()
                                    .gap(px(10.))
                                    .items_center()
                                    .child(div().w(px(14.)).text_color(c).child(m))
                                    .child(div().w(px(110.)).flex_none().child(n))
                                    .child(div().min_w_0().truncate().text_color(t.muted).child(d))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .when(has_report, |d| {
                                d.child(
                                    button(&t, "ag-rep", "Ver relatório", false).on_click(
                                        cx.listener(|this, _, _, cx| this.show_report(cx)),
                                    ),
                                )
                            })
                            .child(
                                button(
                                    &t,
                                    "ag-hist",
                                    &if self.hist {
                                        "Esconder histórico".to_string()
                                    } else {
                                        format!("Ver histórico ({})", i.history.len())
                                    },
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.hist = !this.hist;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .when(self.hist, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(i.history.iter().map(|(h, x)| {
                                    div()
                                        .flex()
                                        .gap(px(10.))
                                        .text_size(px(12.5))
                                        .child(
                                            div()
                                                .w(px(40.))
                                                .flex_none()
                                                .text_color(t.muted)
                                                .child(h.clone()),
                                        )
                                        .child(div().min_w_0().child(x.clone()))
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .px(px(20.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(t.line)
                    .flex()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(
                        button(&t, "ag-term", "Ver no terminal", false)
                            .when(running, |b| b.opacity(0.5))
                            .on_click(cx.listener(|this, _, _, cx| this.open_terminal(cx))),
                    )
                    .child(
                        button(&t, "ag-web", "Abrir no GitLab ↗", false)
                            .on_click(cx.listener(|this, _, _, cx| this.open_web(cx))),
                    )
                    .children(actions.iter().enumerate().map(|(n, name)| {
                        let name: &'static str = name;
                        button(&t, ("ag-x", n), name, false)
                            .when(running, |b| b.opacity(0.5))
                            .on_click(cx.listener(move |this, _, _, cx| this.kind_action(name, cx)))
                    }))
                    .child(
                        button(
                            &t,
                            "ag-pause",
                            if i.paused { "Retomar" } else { "Pausar" },
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
                    ),
            )
    }
}

impl Render for AgentsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let cur = self.current();
        let list = self.ordered();
        let needs: Vec<_> = list.iter().filter(|(_, i)| i.needs_user()).collect();
        let others: Vec<_> = list.iter().filter(|(_, i)| !i.needs_user()).collect();
        let row = |k: &String, i: &Inst, cx: &mut Context<Self>| {
            let on = cur.as_deref() == Some(k.as_str());
            let p = self.pose(k, i);
            let key = k.clone();
            div()
                .id(SharedString::from(format!("ag-n-{k}")))
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(10.))
                .bg(if on { rgb(0x353748).into() } else { t.raise })
                .border_1()
                .border_color(if on {
                    t.accent
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.select(&key, cx)))
                .child(portrait(&t, self.bytes(i, p), p, 48.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .items_baseline()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title_of(&i.info.title).1.to_string()),
                                )
                                .child({
                                    let (n, c) = self.name_of(i);
                                    div()
                                        .text_size(px(12.))
                                        .text_color(c)
                                        .child(format!("· {n}"))
                                }),
                        )
                        .child(div().truncate().text_color(t.muted).child(self.line(k, i))),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(12.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .bg(t.accent)
                        .text_color(rgb(0x282a36))
                        .font_weight(FontWeight::MEDIUM)
                        .child(if i.ask.is_some() {
                            "Responder"
                        } else if i.stuck.is_some() {
                            "Tentar de novo"
                        } else {
                            "Abrir o MR"
                        }),
                )
        };
        let tile = |k: &String, i: &Inst, cx: &mut Context<Self>| {
            let on = cur.as_deref() == Some(k.as_str());
            let p = self.pose(k, i);
            let word = self.word(k, i);
            let key = k.clone();
            div()
                .id(SharedString::from(format!("ag-t-{k}")))
                .w(px(180.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .pt(px(14.))
                .pb(px(12.))
                .rounded(px(10.))
                .bg(if on { rgb(0x353748).into() } else { t.raise })
                .border_1()
                .border_color(if on {
                    t.accent
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.select(&key, cx)))
                .child(portrait(&t, self.bytes(i, p), p, 60.))
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title_of(&i.info.title).1.to_string()),
                )
                .child({
                    let (n, c) = self.name_of(i);
                    div().text_size(px(12.)).text_color(c).child(n)
                })
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(if i.error.is_some() || i.paused || word == "pausado" {
                            t.muted
                        } else {
                            pose_color(&t, p)
                        })
                        .child(if i.error.is_some() {
                            "não acompanhado".to_string()
                        } else if i.paused {
                            "pausado por você".to_string()
                        } else {
                            word
                        }),
                )
        };
        let rows: Vec<_> = needs.iter().map(|(k, i)| row(k, i, cx)).collect();
        let tiles: Vec<_> = others
            .iter()
            .filter(|(_, i)| i.agent != "nitzsche")
            .map(|(k, i)| tile(k, i, cx))
            .collect();
        let nz: Vec<_> = others
            .iter()
            .filter(|(_, i)| i.agent == "nitzsche")
            .collect();
        let live: Vec<_> = nz
            .iter()
            .filter(|(_, i)| crate::nitzsche::done(i).is_none())
            .map(|(k, i)| self.nz_row(k, i, false, cx))
            .collect();
        let quiet: Vec<_> = nz
            .iter()
            .filter_map(|(k, i)| crate::nitzsche::done(i).map(|d| (k, i, d)))
            .collect();
        let quiet_txt = ["pulado", "aprovado", "você revisou"]
            .iter()
            .filter_map(|w| {
                let n = quiet.iter().filter(|q| q.2 == *w).count();
                (n > 0).then(|| match (n, *w) {
                    (1, w) | (_, w @ "você revisou") => format!("{n} {w}"),
                    (n, w) => format!("{n} {w}s"),
                })
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let quiet_rows: Vec<_> = if self.quiet {
            quiet
                .iter()
                .map(|(k, i, _)| self.nz_row(k, i, true, cx))
                .collect()
        } else {
            vec![]
        };
        let count = |a: &str| self.snap.insts.values().filter(|i| i.agent == a).count();
        let (n_mine, n_nz) = (count("mergeavel"), count("nitzsche"));
        let summary = div()
            .mb(px(10.))
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if needs.is_empty() { t.ok } else { t.orange })
                    .child(match needs.len() {
                        0 => "✓ Nada precisa de você agora".to_string(),
                        1 => "1 precisa de você".to_string(),
                        n => format!("{n} precisam de você"),
                    }),
            )
            .child(div().text_size(px(13.)).text_color(t.muted).child({
                let pl = |n: usize| if n == 1 { "" } else { "s" };
                let mut parts = vec![];
                if n_mine > 0 {
                    parts.push(format!(
                        "Mergeável cuida de {n_mine} MR{} seu{}",
                        pl(n_mine),
                        pl(n_mine)
                    ));
                }
                if n_nz > 0 {
                    parts.push(format!(
                        "Nitzsche acompanha {n_nz} MR{} dos outros",
                        pl(n_nz)
                    ));
                }
                if parts.is_empty() {
                    String::new()
                } else {
                    format!("· {}", parts.join(" · "))
                }
            }));
        let detail = cur
            .clone()
            .and_then(|k| self.snap.insts.get(&k).cloned().map(|i| (k, i)))
            .map(|(k, i)| self.detail(&k, &i, cx));
        div()
            .track_focus(&self.focus)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .bg(t.win)
            .text_color(t.fg)
            .font_family(t.sans)
            .text_size(px(14.))
            .child(
                div()
                    .id("ag-list")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when_some(self.daily_hit(), |d, cap| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .p(px(12.))
                                .rounded(px(10.))
                                .border_1()
                                .border_color(t.orange)
                                .child(div().flex_1().child(format!(
                                    "Os agentes atingiram o teto do dia ({}): nada roda até amanhã.",
                                    money(cap)
                                )))
                                .child(
                                    button(&t, "ag-daily", &format!("Aumentar para {}", money(cap * 2.)), true)
                                        .on_click(cx.listener(|this, _, _, cx| this.raise_daily(cx))),
                                ),
                        )
                    })
                    .child(summary)
                    .when(list.is_empty(), |d| {
                        d.child(div().text_color(t.muted).child(
                            "Nenhum MR seu aberto nem para revisar agora. Quando aparecer um, o Mergeável (seus) ou o Nitzsche (dos outros) começa na próxima volta (até 60 s).",
                        ))
                    })
                    .when(!rows.is_empty(), |d| {
                        d.child(div().font_weight(FontWeight::SEMIBOLD).text_color(t.orange).child("Precisa de você"))
                            .children(rows)
                    })
                    .when(!tiles.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(if needs.is_empty() { 0. } else { 18. }))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Seus MRs"))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(self.color_of("mergeavel"))
                                        .child("Mergeável"),
                                ),
                        )
                        .child(div().flex().flex_wrap().gap(px(10.)).children(tiles))
                    })
                    .child(self.nitzsche_head(cx))
                    .map(|d| {
                        if live.is_empty() {
                            d.child(
                                div()
                                    .px(px(12.))
                                    .text_color(t.muted)
                                    .child("Nenhuma revisão em andamento."),
                            )
                        } else {
                            d.children(live)
                        }
                    })
                    .when(!quiet.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(12.))
                                .py(px(4.))
                                .flex()
                                .gap(px(10.))
                                .text_size(px(13.))
                                .text_color(t.muted)
                                .child(format!("Sem nada a fazer: {quiet_txt}"))
                                .child(
                                    div()
                                        .id("ag-quiet")
                                        .text_color(t.accent)
                                        .cursor_pointer()
                                        .hover(|d| d.text_color(t.fg))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.quiet = !this.quiet;
                                            cx.notify();
                                        }))
                                        .child(if self.quiet { "esconder" } else { "mostrar" }),
                                ),
                        )
                        .children(quiet_rows)
                    }),
            )
            .children(detail)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn title_without_draft() {
        assert_eq!(super::title_of("Draft: feat: x"), (true, "feat: x"));
        assert_eq!(super::title_of("draft:fix"), (true, "fix"));
        assert_eq!(super::title_of("feat: drafts"), (false, "feat: drafts"));
        assert_eq!(super::title_of("é"), (false, "é"));
    }
}
