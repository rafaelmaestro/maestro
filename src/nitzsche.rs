//! O Nitzsche: revisa os MRs dos outros, comenta o que importa e aprova só quando o gate em código deixa.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

use serde_json::{Value, json};

use crate::{
    agents::{AgentDef, Inst, Instance, Item, Kind, Output, Owner, Pose, Status},
    ai_review::{self, Config, Entry},
    mr::Status as Ci,
    mrs::{self, Row},
};

const AGENT: &str = include_str!("../agents/nitzsche/agent.json");
const PROMPT: &str = include_str!("../agents/nitzsche/prompt.md");

/// O que a execução precisa e só dá para ler com rede: lido no `workspace`, usado no `vars` e no `publish`.
#[derive(Default)]
struct Ctx {
    desc: String,
    notes: String,
    db: String,
    criteria: String,
    eyes: Option<String>,
}

pub struct Nitzsche {
    def: AgentDef,
    prompt: String,
    /// `None` até a primeira leitura boa: sem lista, o motor não pode achar que os MRs sumiram
    rows: Mutex<Option<Vec<Row>>>,
    following: Mutex<(u64, Vec<String>)>,
    ctx: Mutex<HashMap<String, Ctx>>,
}

impl Nitzsche {
    pub fn new() -> Self {
        let (mut def, prompt) = AgentDef::load(AGENT, PROMPT);
        if def.schema.is_none() {
            def.schema = serde_json::from_str(mrs::SCHEMA).ok();
        }
        let exe = std::env::current_exe()
            .map(|e| crate::feature::sh_quote(&e.to_string_lossy()))
            .unwrap_or_else(|_| "maestro".into());
        def.hooks = serde_json::from_str(&def.hooks.to_string().replace("$MAESTRO", &exe))
            .unwrap_or(def.hooks);
        if def.system.is_empty() {
            def.system.push(mrs::SKILL.to_string());
            let rubric = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".claude/mr-review-rubric.md");
            if let Ok(r) = std::fs::read_to_string(rubric) {
                def.system.push(format!(
                    "## Tom do comentário (vale só para o `body`)\n\n{r}"
                ));
            }
        }
        Self {
            def,
            prompt,
            rows: Mutex::new(None),
            following: Mutex::new((0, vec![])),
            ctx: Mutex::new(HashMap::new()),
        }
    }

    /// "Para revisar" e o grupo de cada volta do polling; `None` (a leitura falhou) mantém os de antes.
    pub fn set_rows(&self, rows: Option<Vec<Row>>) {
        if let Some(r) = rows {
            *self.rows.lock().unwrap() = Some(r);
        }
    }

    fn following(&self) -> Vec<String> {
        let now = crate::news::now();
        let mut f = self.following.lock().unwrap();
        if now.saturating_sub(f.0) > 3600
            && let Ok(v) = ai_review::following()
        {
            *f = (now, v);
        }
        f.1.clone()
    }
}

/// As regras de hoje para entrar na revisão automática; ligada ou pausada é o `Kind::paused`.
pub fn eligible(r: &Row, cfg: &Config) -> bool {
    !r.sha.is_empty() && !cfg.out_of_scope(&r.who, &r.path)
}

fn row(inst: &Instance) -> Row {
    let d = &inst.data;
    let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    Row {
        path: s("path"),
        iid: d["iid"].as_u64().unwrap_or_default(),
        title: inst.title.clone(),
        who: s("who"),
        sha: s("sha"),
        source: s("source"),
        target: s("target"),
        web_url: s("web_url"),
        ci: None,
        notes: 0,
        updated: String::new(),
        created: String::new(),
        description: s("description"),
    }
}

fn entry(memo: &Value) -> Entry {
    serde_json::from_value(memo.clone()).unwrap_or_default()
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

/// O que `items` leu do GitLab nesta volta (o que não leu fica no padrão).
#[derive(Default)]
struct Now {
    draft: bool,
    ci: Option<Ci>,
    /// você aprovou ou revisou à mão
    you: bool,
}

fn reviewed(e: &Entry, r: &Row) -> bool {
    e.sha == r.sha && e.status == "done" && !ai_review::desc_redo(e, &r.description)
}

fn item(id: &str, label: &str, detail: impl Into<String>, owner: Owner, status: Status) -> Item {
    Item {
        id: id.into(),
        label: label.into(),
        detail: detail.into(),
        owner,
        status,
    }
}

/// O checklist do revisor: Diff (o objetivo do agente), Contexto, Comentários e Aprovação.
fn items_of(e: &Entry, r: &Row, now: &Now) -> Vec<Item> {
    let review = format!("review:{}", r.sha);
    let wait = |label: &str, d: &str| item(label, label, d, Owner::Others, Status::Wait);
    if e.skip_sha == r.sha {
        return vec![
            item(
                &review,
                "Diff",
                "pulado por você até o próximo commit",
                Owner::Agent,
                Status::Ok,
            ),
            item(
                "decision",
                "Aprovação",
                "pulado por você",
                Owner::Others,
                Status::Wait,
            ),
        ];
    }
    if !reviewed(e, r) {
        let forced = e.force_sha == r.sha;
        let since = ai_review::since_of(e.last.as_ref(), &r.sha).filter(|_| !forced);
        let diff = match (now.draft, now.ci) {
            _ if forced => item(
                &review,
                "Diff",
                "revisar agora (você pediu)",
                Owner::Agent,
                Status::Bad,
            ),
            (true, _) => item(&review, "Diff", "MR em draft", Owner::Others, Status::Wait),
            (_, Some(Ci::Fail)) => item(
                &review,
                "Diff",
                "pipeline falhou",
                Owner::Others,
                Status::Wait,
            ),
            (_, Some(Ci::Running)) => item(
                &review,
                "Diff",
                "esperando o CI ficar verde",
                Owner::Others,
                Status::Wait,
            ),
            _ => item(
                &review,
                "Diff",
                since.map_or_else(
                    || format!("revisar {}", short(&r.sha)),
                    |s| format!("revisar só o que mudou desde {}", short(&s)),
                ),
                Owner::Agent,
                Status::Bad,
            ),
        };
        return vec![
            diff,
            wait("Contexto", "depois da revisão"),
            wait("Comentários", "depois da revisão"),
            wait("Aprovação", "depois da revisão"),
        ];
    }
    let rep = e.report.clone().unwrap_or_default();
    let ok = |label: &str, d: String| item(label, label, d, Owner::Others, Status::Ok);
    let confirmed = rep
        .claims
        .iter()
        .filter(|c| c.status == "confirmed")
        .count();
    let decision = match e.decision.as_str() {
        _ if now.you => ok("Aprovação", "você revisou".into()),
        "approve" => ok("Aprovação", "aprovado".into()),
        "threads" => wait("Aprovação", ai_review::THREADS),
        "changes" => wait("Aprovação", "pediu mudanças, espera o autor"),
        _ => item(
            "decision",
            "Aprovação",
            e.why.clone(),
            Owner::User,
            Status::Bad,
        ),
    };
    vec![
        item(
            &review,
            "Diff",
            rep.summary.clone(),
            Owner::Agent,
            Status::Ok,
        ),
        ok(
            "Contexto",
            if rep.claims.is_empty() {
                "nada a conferir fora do diff".into()
            } else {
                format!("{confirmed} de {} afirmações confirmadas", rep.claims.len())
            },
        ),
        ok(
            "Comentários",
            match e.posted {
                0 => "nenhum publicado".into(),
                1 => "1 publicado".into(),
                n => format!("{n} publicados"),
            },
        ),
        decision,
    ]
}

/// As palavras da prancheta "Nitzsche · retrato" (o `NZW` do protótipo).
pub fn word(i: &Inst, pose: Pose, running: bool) -> String {
    let e = entry(&i.memo);
    match pose {
        Pose::Work if running => "revisando".into(),
        Pose::Work => "na fila".into(),
        Pose::Ask => "revise você".into(),
        Pose::Stuck => "travou".into(),
        Pose::Ready if e.decision == "approve" => "aprovou".into(),
        Pose::Ready => "você revisou".into(),
        Pose::Sleep if e.skip_sha == e.sha && !e.sha.is_empty() => "pulado".into(),
        // a revisão ainda não rodou porque o MR não deixa: diz o porquê, não "espera o autor"
        Pose::Sleep if waiting(i).is_some() => waiting(i).unwrap_or_default().into(),
        Pose::Sleep if e.posted > 0 => format!("comentou · {}", e.posted),
        Pose::Sleep => "espera o autor".into(),
    }
}

fn waiting(i: &Inst) -> Option<&'static str> {
    let x = i
        .items
        .iter()
        .find(|x| x.id.starts_with("review:") && x.owner == Owner::Others)?;
    Some(match x.detail.as_str() {
        "MR em draft" => "em draft",
        "pipeline falhou" => "CI vermelho",
        _ => "espera o CI",
    })
}

/// A revisão terminou e não pede nada de ninguém: some da lista, contada em "Sem nada a fazer".
pub fn done(i: &Inst) -> Option<&'static str> {
    if i.needs_user() {
        return None;
    }
    let e = entry(&i.memo);
    let sha = i.info.data["sha"].as_str().unwrap_or_default();
    if !sha.is_empty() && e.skip_sha == sha {
        Some("pulado")
    } else if i.ready() && e.decision == "approve" {
        Some("aprovado")
    } else if i.ready() {
        Some("você revisou")
    } else {
        None
    }
}

/// Entradas do `ai-review.json` antigo viram a memória do Nitzsche; o arquivo some depois.
pub fn migrate(st: &mut crate::agents::State) {
    let path = ai_review::state_path();
    if !path.exists() {
        return;
    }
    for (key, mut e) in ai_review::State::load().mrs {
        if e.status == "ignored" {
            e.skip_sha = e.sha.clone();
        }
        if e.status == "done" && e.decision.is_empty() {
            e.decision = if e.approved_sha.as_deref() == Some(e.sha.as_str()) {
                "approve"
            } else if e.wait_threads {
                "threads"
            } else if e.report.as_ref().is_some_and(|r| r.verdict == "changes") && e.posted > 0 {
                "changes"
            } else {
                "human"
            }
            .into();
        }
        let i = st
            .insts
            .entry(crate::agents::State::key("nitzsche", &key))
            .or_default();
        if i.memo.is_null() {
            i.agent = "nitzsche".into();
            i.memo = serde_json::to_value(e).unwrap_or_default();
        }
    }
    st.save();
    let _ = std::fs::remove_file(path);
}

impl Kind for Nitzsche {
    fn def(&self) -> &AgentDef {
        &self.def
    }

    fn portrait(&self, pose: Pose) -> &'static [u8] {
        portrait(pose)
    }

    fn template(&self) -> &str {
        &self.prompt
    }

    fn instances(&self) -> Vec<Instance> {
        let cfg = Config::load();
        self.rows
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .filter(|r| eligible(r, &cfg))
            .map(|r| Instance {
                key: r.key(),
                repo: r.proj().to_string(),
                reference: format!("{} !{}", r.proj(), r.iid),
                title: r.title.clone(),
                branch: r.who.clone(),
                data: json!({
                    "path": r.path, "iid": r.iid, "source": r.source, "target": r.target,
                    "web_url": r.web_url, "sha": r.sha, "who": r.who, "description": r.description,
                }),
            })
            .collect()
    }

    fn items(&self, inst: &Instance, memo: &mut Value) -> Result<Vec<Item>, String> {
        let r = row(inst);
        let mut e = entry(memo);
        let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
        let mut now = Now::default();
        if e.skip_sha != r.sha {
            if !reviewed(&e, &r) {
                if e.force_sha != r.sha {
                    let d = mrs::read(&base, false)?;
                    now.draft = d["draft"] == true;
                    now.ci = Some(mrs::ci_of(&d));
                }
            } else if e.wait_threads && Config::load().enabled {
                let cfg = Config::load();
                if ai_review::recheck(&r, &mut e, &self.following(), &cfg).is_some() {
                    *memo = serde_json::to_value(&e).unwrap_or_default();
                }
            } else if e.decision == "human" {
                let me = mrs::me().unwrap_or_default();
                let rv = mrs::read(&format!("{base}/reviewers"), false).unwrap_or_default();
                let seen = std::fs::read_to_string(mrs::seen_file()).unwrap_or_default();
                now.you = mrs::seen(&seen, &r.path, r.iid, &r.sha)
                    || matches!(
                        mrs::my_review_state(&rv, &me).as_deref(),
                        Some("reviewed" | "approved" | "requested_changes")
                    );
            }
        }
        Ok(items_of(&e, &r, &now))
    }

    fn workspace(&self, inst: &Instance) -> Result<PathBuf, String> {
        let r = row(inst);
        let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
        let wt = mrs::worktree(&r.path, r.iid, &r.target)?;
        let cfg = Config::load();
        let db = match ai_review::db(&cfg) {
            Some(d) => {
                ai_review::ensure_proxies(&d.connections);
                format!(
                    "## Banco de produção\n\nConexões do dbx só de leitura (passe sempre `connection_name`, nunca `session_id`): {}.",
                    d.connections.join(", ")
                )
            }
            None => "## Banco de produção\n\nNenhum banco disponível: afirmação sobre produção fica `unverified` com `no_access: true`.".into(),
        };
        let desc = mrs::read(&base, false)
            .ok()
            .and_then(|d| d["description"].as_str().map(String::from))
            .unwrap_or(r.description);
        let notes = mrs::read(&format!("{base}/notes?per_page=100"), true).unwrap_or_default();
        let old = self.ctx.lock().unwrap().remove(&inst.key);
        if let Some(x) = old.and_then(|c| c.eyes) {
            ai_review::uneyes(&x);
        }
        let c = Ctx {
            desc,
            notes: mrs::notes_text(&notes),
            db,
            criteria: cfg.criteria(&r.who),
            eyes: ai_review::eyes(&base),
        };
        self.ctx.lock().unwrap().insert(inst.key.clone(), c);
        Ok(wt)
    }

    fn vars(&self, inst: &Instance, memo: &Value) -> Vec<(&'static str, String)> {
        let r = row(inst);
        let e = entry(memo);
        let since = ai_review::since_of(e.last.as_ref(), &r.sha).filter(|_| e.force_sha != r.sha);
        let diff = match since {
            Some(sha) => format!(
                "git diff {sha}...HEAD (só os commits novos desde a sua última revisão; comente só linhas que esse diff tocou, mas leia o MR inteiro, git diff origin/{t}...HEAD, para entender o contexto e dar o veredito. Se {sha} não existir mais, por rebase, revise o MR inteiro)",
                t = r.target
            ),
            None => format!("git diff origin/{}...HEAD", r.target),
        };
        let ctx = self.ctx.lock().unwrap();
        let c = ctx.get(&inst.key);
        vec![
            // primeiro: título, descrição e comentários vêm de fora e não podem trazer um marcador que expanda
            (
                "criteria",
                c.map(|c| c.criteria.clone()).unwrap_or_default(),
            ),
            ("ref", inst.reference.clone()),
            ("title", inst.title.clone()),
            ("diff", diff),
            (
                "desc",
                c.map_or(r.description.as_str(), |c| c.desc.as_str())
                    .chars()
                    .take(3000)
                    .collect(),
            ),
            ("notes", c.map(|c| c.notes.clone()).unwrap_or_default()),
            ("db", c.map(|c| c.db.clone()).unwrap_or_default()),
            ("repos", mrs::repos_root().display().to_string()),
        ]
    }

    fn publish(&self, inst: &Instance, dir: &Path, out: &Output, memo: &mut Value) -> Vec<String> {
        let mut r = row(inst);
        let c = self
            .ctx
            .lock()
            .unwrap()
            .remove(&inst.key)
            .unwrap_or_default();
        if let Some(x) = &c.eyes {
            ai_review::uneyes(x);
        }
        if let Some(head) = git_head(dir) {
            r.sha = head;
        }
        let mut e = entry(memo);
        let incremental =
            e.force_sha != r.sha && ai_review::since_of(e.last.as_ref(), &r.sha).is_some();
        let rep = mrs::parse_report(&out.raw);
        let notice = ai_review::conclude(
            &r,
            &mut e,
            rep,
            incremental,
            &self.following(),
            &Config::load(),
        );
        e.desc = ai_review::hash(if c.desc.is_empty() {
            &r.description
        } else {
            &c.desc
        });
        e.force_sha.clear();
        *memo = serde_json::to_value(&e).unwrap_or_default();
        // "Revise você" avisa pelo item do usuário; aprovar não avisa, como antes
        if matches!(e.decision.as_str(), "changes" | "threads") || notice.starts_with("tirei") {
            memo["notify"] = json!(notice);
        }
        let mut lines = vec![notice];
        if !e.why.is_empty() && !lines[0].contains(&e.why) {
            lines.push(e.why.clone());
        }
        lines
    }

    fn gone(&self, inst: &Instance) {
        self.finished(inst);
    }

    fn finished(&self, inst: &Instance) {
        let eyes = self
            .ctx
            .lock()
            .unwrap()
            .remove(&inst.key)
            .and_then(|c| c.eyes);
        if let Some(x) = eyes {
            ai_review::uneyes(&x);
        }
    }

    fn forced(&self, i: &Inst) -> bool {
        let sha = i.info.data["sha"].as_str().unwrap_or_default();
        !sha.is_empty() && entry(&i.memo).force_sha == sha
    }

    fn active(&self) -> bool {
        self.rows.lock().unwrap().is_some()
    }

    // pausado, o Nitzsche segue lendo os MRs mas não roda nem aprova: retomar não revisa tudo de novo
    fn paused(&self) -> bool {
        !Config::load().enabled
    }

    fn word(&self, i: &Inst, pose: Pose, running: bool) -> String {
        word(i, pose, running)
    }

    fn ready_notifies(&self) -> bool {
        false
    }

    fn actions(&self) -> &'static [&'static str] {
        &["Revisar agora", "Pular"]
    }

    fn act(&self, name: &str, i: &mut Inst) -> Option<String> {
        let sha = i.info.data["sha"].as_str().unwrap_or_default().to_string();
        let mut e = entry(&i.memo);
        let review = format!("review:{sha}");
        let msg = match name {
            "Revisar agora" => {
                e.force_sha = sha.clone();
                e.skip_sha.clear();
                e.status.clear();
                i.items.retain(|x| x.owner != Owner::User);
                match i.items.iter_mut().find(|x| x.id == review) {
                    Some(x) => {
                        x.owner = Owner::Agent;
                        x.status = Status::Bad;
                        x.detail = "revisar agora (você pediu)".into();
                    }
                    None => i.items.push(item(
                        &review,
                        "Diff",
                        "revisar agora (você pediu)",
                        Owner::Agent,
                        Status::Bad,
                    )),
                }
                i.stuck = None;
                i.fails.clear();
                i.log("você pediu para revisar agora");
                format!("Nitzsche revisando {} agora", i.info.reference)
            }
            "Pular" => {
                e.skip_sha = sha.clone();
                e.force_sha.clear();
                let r = row(&i.info);
                i.items = items_of(&e, &r, &Now::default());
                i.log("pulado por você até o próximo commit");
                format!("{} pulado até o próximo commit", i.info.reference)
            }
            _ => return None,
        };
        i.memo = serde_json::to_value(&e).unwrap_or_default();
        Some(msg)
    }
}

fn git_head(dir: &Path) -> Option<String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn portrait(pose: Pose) -> &'static [u8] {
    match pose {
        Pose::Work => include_bytes!("../agents/nitzsche/poses/work.png"),
        Pose::Ask => include_bytes!("../agents/nitzsche/poses/ask.png"),
        Pose::Sleep => include_bytes!("../agents/nitzsche/poses/sleep.png"),
        Pose::Ready => include_bytes!("../agents/nitzsche/poses/ready.png"),
        Pose::Stuck => include_bytes!("../agents/nitzsche/poses/stuck.png"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mrs::{Check, Report};

    fn r(sha: &str) -> Row {
        row(&Instance {
            data: json!({"path": "g/p", "iid": 7, "sha": sha, "who": "@ana", "target": "main", "description": "d"}),
            ..Instance::default()
        })
    }

    fn ids(v: &[Item]) -> Vec<(String, Owner, Status)> {
        v.iter()
            .map(|i| (i.id.clone(), i.owner, i.status))
            .collect()
    }

    fn done_entry_changes() -> Entry {
        rev("s1", "changes")
    }

    fn rev(sha: &str, decision: &str) -> Entry {
        Entry {
            sha: sha.into(),
            status: "done".into(),
            decision: decision.into(),
            desc: ai_review::hash("d"),
            last: Some((sha.into(), "approve".into())),
            report: Some(Report::default()),
            ..Default::default()
        }
    }

    #[test]
    fn eligible_rules_of_today() {
        let on = Config {
            enabled: true,
            author_only_in: [("bot".to_string(), vec!["g/a/".to_string()])].into(),
            ..Config::default()
        };
        assert!(eligible(&r("s1"), &on));
        assert!(
            eligible(&r("s1"), &Config::default()),
            "pausada: continua acompanhando, sem rodar"
        );
        assert!(!eligible(&r(""), &on), "sem sha");
        let mut b = r("s1");
        b.who = "@bot".into();
        assert!(!eligible(&b, &on), "autor fora do escopo");
        b.path = "g/a/x".into();
        assert!(eligible(&b, &on));
    }

    #[test]
    fn inactive_until_rows_arrive() {
        let k = Nitzsche::new();
        assert!(!k.active(), "lista ainda não lida");
        k.set_rows(None);
        assert!(!k.active(), "leitura falhou: continua sem lista");
    }

    #[test]
    fn commit_new_reopens_and_reviews_only_the_delta() {
        let e = rev("s1", "approve");
        assert!(
            items_of(&e, &r("s1"), &Now::default())
                .iter()
                .all(|i| i.status == Status::Ok)
        );
        let v = items_of(&e, &r("s2"), &Now::default());
        assert_eq!(v[0].id, "review:s2");
        assert!(v[0].open_for_agent() && v[0].detail.contains("desde s1"));
        let draft = Now {
            draft: true,
            ..Now::default()
        };
        assert!(
            !items_of(&e, &r("s2"), &draft)[0].open_for_agent(),
            "draft espera"
        );
        let red = Now {
            ci: Some(Ci::Fail),
            ..Now::default()
        };
        assert!(
            !items_of(&e, &r("s2"), &red)[0].open_for_agent(),
            "CI vermelho espera"
        );
    }

    #[test]
    fn desc_changed_with_failed_check_reopens() {
        let mut e = rev("s1", "human");
        e.report = Some(Report {
            checks: vec![Check {
                dimension: "desc".into(),
                status: "fail".into(),
                note: String::new(),
            }],
            ..Default::default()
        });
        assert!(!items_of(&e, &r("s1"), &Now::default())[0].open_for_agent());
        let mut changed = r("s1");
        changed.description = "nova".into();
        assert!(items_of(&e, &changed, &Now::default())[0].open_for_agent());
    }

    #[test]
    fn skip_holds_until_next_commit_and_force_runs_anyway() {
        let mut e = rev("s1", "human");
        e.skip_sha = "s1".into();
        let v = items_of(&e, &r("s1"), &Now::default());
        assert!(!v.iter().any(Item::open_for_agent) && !v.iter().any(|i| i.owner == Owner::User));
        assert!(items_of(&e, &r("s2"), &Now::default())[0].open_for_agent());
        let e = Entry {
            force_sha: "s3".into(),
            ..rev("s1", "approve")
        };
        let draft = Now {
            draft: true,
            ci: Some(Ci::Fail),
            ..Now::default()
        };
        assert!(items_of(&e, &r("s3"), &draft)[0].open_for_agent());
    }

    #[test]
    fn decision_per_action() {
        let one = |d: &str, now: &Now| {
            let v = items_of(&rev("s1", d), &r("s1"), now);
            ids(&v).pop().unwrap()
        };
        let n = Now::default();
        assert_eq!(one("approve", &n).2, Status::Ok);
        assert_eq!(
            (one("threads", &n).1, one("threads", &n).2),
            (Owner::Others, Status::Wait)
        );
        assert_eq!(one("changes", &n).1, Owner::Others);
        assert_eq!(
            (one("human", &n).1, one("human", &n).2),
            (Owner::User, Status::Bad),
            "revise você"
        );
        let you = Now {
            you: true,
            ..Now::default()
        };
        assert_eq!(one("human", &you).2, Status::Ok, "você revisou à mão");
    }

    #[test]
    fn words_and_actions() {
        let k = Nitzsche::new();
        let mut i = Inst {
            agent: "nitzsche".into(),
            info: Instance {
                reference: "p !7".into(),
                data: json!({"path": "g/p", "iid": 7, "sha": "s1"}),
                ..Instance::default()
            },
            memo: serde_json::to_value(rev("s1", "approve")).unwrap(),
            ..Inst::default()
        };
        assert_eq!(word(&i, Pose::Ready, false), "aprovou");
        assert_eq!(word(&i, Pose::Work, true), "revisando");
        assert_eq!(word(&i, Pose::Work, false), "na fila");
        let mut ci = i.clone();
        ci.items = items_of(
            &entry(&ci.memo),
            &r("s9"),
            &Now {
                ci: Some(Ci::Running),
                ..Now::default()
            },
        );
        assert_eq!(word(&ci, Pose::Sleep, false), "espera o CI");
        assert!(!k.forced(&i));
        k.act("Revisar agora", &mut i).unwrap();
        assert!(crate::agents::should_run(&i.items, None));
        assert!(k.forced(&i), "roda mesmo com o Nitzsche pausado");
        assert_eq!(entry(&i.memo).force_sha, "s1");
        k.act("Pular", &mut i).unwrap();
        assert!(!crate::agents::should_run(&i.items, None));
        assert_eq!(entry(&i.memo).skip_sha, "s1");
        assert_eq!(word(&i, Pose::Sleep, false), "pulado");
        assert_eq!(done(&i), Some("pulado"));
        i.memo = serde_json::to_value(rev("s1", "approve")).unwrap();
        i.items = items_of(&entry(&i.memo), &row(&i.info), &Now::default());
        assert_eq!(done(&i), Some("aprovado"));
        i.memo = serde_json::to_value(done_entry_changes()).unwrap();
        i.items = items_of(&entry(&i.memo), &row(&i.info), &Now::default());
        assert_eq!(done(&i), None, "espera o autor: segue na lista");
    }

    #[test]
    fn criteria_only_for_listed_author_and_never_from_mr_text() {
        let k = Nitzsche::new();
        let inst = Instance {
            key: "g/a!1".into(),
            title: "título {{criteria}}".into(),
            data: json!({ "who": "@ana", "target": "main", "sha": "abc" }),
            ..Default::default()
        };
        let render = |criteria: &str| {
            k.ctx.lock().unwrap().insert(
                inst.key.clone(),
                Ctx {
                    desc: "descrição {{criteria}}".into(),
                    notes: "nota {{criteria}}".into(),
                    criteria: criteria.into(),
                    ..Default::default()
                },
            );
            crate::agents::render_prompt(&k, &inst, &Value::Null, &[], None)
        };
        let with = render("## Critérios desta revisão\n\nleia os testes\n\n");
        assert_eq!(with.matches("leia os testes").count(), 1);
        assert_eq!(with.matches("{{criteria}}").count(), 3);
        assert!(!with.contains("ana"));
        let without = render("");
        assert_eq!(without.matches("{{criteria}}").count(), 3);
        assert!(!without.contains("Critérios desta revisão"));
    }

    #[test]
    fn profile_matches_today_plus_knowledge_base() {
        let k = Nitzsche::new();
        let d = k.def();
        let a = d.command(Path::new("s"), Path::new("m"), None);
        let today = mrs::claude_args(None, None);
        let at = |v: &[String], flag: &str| {
            v.iter()
                .position(|x| x == flag)
                .and_then(|p| v.get(p + 1).cloned())
        };
        for flag in ["--setting-sources", "--tools", "--max-budget-usd"] {
            assert_eq!(at(&a, flag), at(&today, flag), "{flag}");
        }
        let schema = |v: &[String]| {
            at(v, "--json-schema").and_then(|s| serde_json::from_str::<Value>(&s).ok())
        };
        assert_eq!(schema(&a), schema(&today));
        assert!(
            at(&a, "--append-system-prompt")
                .unwrap()
                .contains(mrs::SKILL.lines().next().unwrap())
        );
        assert!(
            a.windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == mrs::repos_root().display().to_string())
        );
        assert!(
            !a.contains(&"--strict-mcp-config".into()),
            "MCPs do usuário: a base de conhecimento"
        );
        let s = d.settings(Path::new("/nada"));
        let allow: Vec<&str> = s["permissions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let pos = today.iter().position(|x| x == "--allowedTools").unwrap();
        for t in today[pos + 1..].iter().take_while(|x| !x.starts_with("--")) {
            assert!(allow.contains(&t.as_str()), "{t}");
        }
        for t in ai_review::DB_TOOLS {
            assert!(allow.contains(t), "{t}");
        }
        assert!(allow.contains(&"mcp__claude_ai_Base_Conhecimento__search_documents"));
        assert!(
            !allow
                .iter()
                .any(|t| t.contains("bolt_note") || t.ends_with("__*"))
        );
        let deny = s["permissions"]["deny"].to_string();
        assert!(
            deny.contains("git push")
                && deny.contains("git commit")
                && deny.contains("add_bolt_note")
        );
        let hook = s["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(hook.ends_with(" sql-guard") && !hook.contains("$MAESTRO"));
    }

    const FAKE_GLAB: &str = r#"import json, os, re, sys
d = os.environ["FAKE_DIR"]
st = json.load(open(os.path.join(d, "state.json")))
a = sys.argv[1:]
if a and a[0] == "api":
    a = a[1:]
method = "GET"
if "-X" in a:
    method = a[a.index("-X") + 1]
ep = [x for x in a if not x.startswith("-") and x not in ("GET", "POST", "PUT", "DELETE", "Content-Type: application/json")]
ep = ep[-1] if ep else ""
if method != "GET":
    body = sys.stdin.read()
    open(os.path.join(d, "writes.log"), "a").write(method + " " + ep + " " + body + "\n")
    print(json.dumps({"id": 1}))
    sys.exit(0)
if ep == "user":
    print(json.dumps({"username": "eu", "id": 1}))
elif ep.startswith("users/1/following"):
    print(json.dumps([{"username": "ana"}]))
elif "/diffs" in ep:
    print(json.dumps(st.get("diffs", [])))
elif ep.endswith("/approvals"):
    print(json.dumps(st.get("approvals", {"user_has_approved": False})))
elif re.search(r"/merge_requests/\d+$", ep):
    print(json.dumps(st["detail"]))
else:
    print("[]")
"#;

    const FAKE_CLAUDE: &str = r#"#!/bin/sh
cat > "$FAKE_DIR/prompt.txt"
echo "$*" >> "$FAKE_DIR/args.log"
if [ "$(cat "$FAKE_DIR/mode")" = approve ]; then
  out='{"verdict":"approve","confidence":0.9,"summary":"frete ok","checks":[{"dimension":"correct","status":"pass","note":""}],"claims":[],"findings":[]}'
else
  out='{"verdict":"needs_human","confidence":0.5,"summary":"regra de frete por região precisa de você","checks":[{"dimension":"correct","status":"unknown","note":""}],"claims":[],"findings":[]}'
fi
printf '{"type":"result","subtype":"success","session_id":"s1","total_cost_usd":0.4,"result":"","structured_output":%s}\n' "$out"
"#;

    fn sh(dir: &Path, cmd: &str) {
        assert!(
            Command::new("sh")
                .args(["-c", cmd])
                .current_dir(dir)
                .status()
                .unwrap()
                .success(),
            "{cmd}"
        );
    }

    fn write_exec(p: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, body).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, p).unwrap();
    }

    /// Ponta a ponta com glab e claude falsos e remoto local: `cargo test e2e -- --ignored --test-threads=1`.
    #[test]
    #[ignore]
    fn e2e_nitzsche_review_gate_human_skip() {
        use crate::agents::{self, Event as Ev, Limits, State};
        use std::collections::HashSet;
        let root = std::env::temp_dir().join(format!("nz-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (fake, repos, bin) = (root.join("fake"), root.join("repos"), root.join("bin"));
        for d in [&fake, &repos, &bin] {
            std::fs::create_dir_all(d).unwrap();
        }
        // SAFETY: teste ignorado, roda sozinho com --test-threads=1
        unsafe {
            for (k, v) in [
                ("GIT_AUTHOR_NAME", "t"),
                ("GIT_AUTHOR_EMAIL", "t@t"),
                ("GIT_COMMITTER_NAME", "t"),
                ("GIT_COMMITTER_EMAIL", "t@t"),
            ] {
                std::env::set_var(k, v);
            }
            std::env::set_var("HOME", &root);
            std::env::set_var(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            );
            std::env::set_var("FAKE_DIR", &fake);
            std::env::set_var("MAESTRO_REPOS", &repos);
            std::env::set_var("MAESTRO_AGENTS", root.join("agents.json"));
            std::env::set_var("MAESTRO_AGENTS_DIR", root.join("agents"));
            std::env::set_var("MAESTRO_AI_CONFIG", root.join("ai-config.json"));
            std::env::set_var("MAESTRO_AI_REVIEW", root.join("ai-review.json"));
        }
        std::fs::write(
            root.join("ai-config.json"),
            r#"{"enabled":true,"author_instructions":{"ana":"leia quem chama"}}"#,
        )
        .unwrap();
        sh(&root, "git init -q --bare -b main remote.git");
        let url = format!("file://{}", root.join("remote.git").display());
        let path = crate::audit::project_path(&url).unwrap();
        sh(
            &repos,
            &format!(
                "git init -q -b main remote && cd remote && git remote add origin {url} && echo a > frete.txt && git add -A && git commit -qm init && git push -q origin main && echo b >> frete.txt && git commit -qam frete && git push -q origin HEAD:refs/merge-requests/7/head"
            ),
        );
        let head = || {
            let o = Command::new("git")
                .args([
                    "-C",
                    &root.join("remote.git").display().to_string(),
                    "rev-parse",
                    "refs/merge-requests/7/head",
                ])
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        std::fs::write(fake.join("glab.py"), FAKE_GLAB).unwrap();
        write_exec(
            &bin.join("glab"),
            &format!(
                "#!/bin/sh\nexec python3 -I {} \"$@\"\n",
                fake.join("glab.py").display()
            ),
        );
        write_exec(&bin.join("claude"), FAKE_CLAUDE);
        let set = |sha: &str| {
            std::fs::write(
                fake.join("state.json"),
                json!({ "detail": { "draft": false, "description": "frete por região", "blocking_discussions_resolved": true,
                    "head_pipeline": { "status": "success" }, "diff_refs": { "head_sha": sha } } })
                .to_string(),
            )
            .unwrap();
        };
        let rows = |sha: &str| {
            mrs::rows(
                &json!([{ "references": { "full": format!("{path}!7") }, "iid": 7, "title": "Frete por região",
                "author": { "username": "ana" }, "sha": sha, "source_branch": "feat", "target_branch": "main",
                "description": "frete por região", "web_url": format!("https://gitlab.com/{path}/-/merge_requests/7") }]),
            )
        };
        let writes = || std::fs::read_to_string(fake.join("writes.log")).unwrap_or_default();

        let kind = Nitzsche::new();
        let (none, lim) = (
            HashSet::new(),
            Limits {
                parallel: 3,
                daily_usd: 20.,
            },
        );
        let mut st = State::default();
        let key = format!("nitzsche:{path}!7");
        let run = |st: &mut State, mode: &str| {
            std::fs::write(fake.join("mode"), mode).unwrap();
            let keys = agents::due(st, &none, &none, &lim);
            assert_eq!(
                keys,
                vec![key.clone()],
                "{:?}",
                st.insts.get(&key).map(|i| &i.items)
            );
            let job = agents::start(&kind, st, &keys[0]).unwrap();
            let res = agents::execute(&job, "claude", &|_| {});
            agents::finish(&kind, st, &keys[0], &job.dir, res)
        };

        // revisão e aprovação pelo gate
        let s1 = head();
        set(&s1);
        kind.set_rows(Some(rows(&s1)));
        agents::refresh(&kind, &mut st, &none);
        run(&mut st, "approve");
        let args = std::fs::read_to_string(fake.join("args.log")).unwrap();
        assert!(
            args.contains("--json-schema") && args.contains("--setting-sources user"),
            "{args}"
        );
        assert!(
            std::fs::read_to_string(fake.join("prompt.txt"))
                .unwrap()
                .contains("git diff origin/main...HEAD")
        );
        assert!(
            std::fs::read_to_string(fake.join("prompt.txt"))
                .unwrap()
                .contains("## Critérios desta revisão\n\nleia quem chama")
        );
        assert!(!writes().contains("leia quem chama") && !writes().contains("Critérios"));
        assert!(
            writes().contains("/approve") && writes().contains("award_emoji"),
            "{}",
            writes()
        );
        assert!(
            agents::refresh(&kind, &mut st, &none).is_empty(),
            "aprovou: sem aviso"
        );
        let i = &st.insts[&key];
        assert_eq!(word(i, agents::Pose::of(i, false), false), "aprovou");

        // commit novo: revisa só o delta; o gate segura → Revise você
        sh(
            &repos.join("remote"),
            "echo c >> frete.txt && git commit -qam regiao && git push -q origin HEAD:refs/merge-requests/7/head",
        );
        let s2 = head();
        set(&s2);
        kind.set_rows(Some(rows(&s2)));
        agents::refresh(&kind, &mut st, &none);
        run(&mut st, "human");
        assert!(
            std::fs::read_to_string(fake.join("prompt.txt"))
                .unwrap()
                .contains(&format!("git diff {s1}...HEAD"))
        );
        let ev = agents::refresh(&kind, &mut st, &none);
        assert_eq!(ev, vec![Ev::NeedsUser(key.clone())]);
        let i = &st.insts[&key];
        assert!(i.user_open().unwrap().detail.contains("precisa de você"));
        assert_eq!(word(i, agents::Pose::of(i, false), false), "revise você");
        assert!(
            agents::due(&mut st, &none, &none, &lim).is_empty(),
            "esperando você, sem rodar"
        );

        // Pular: sai de "Precisa de você" e não roda até o próximo commit
        kind.act("Pular", st.insts.get_mut(&key).unwrap()).unwrap();
        agents::refresh(&kind, &mut st, &none);
        assert!(
            !st.insts[&key].needs_user() && agents::due(&mut st, &none, &none, &lim).is_empty()
        );
        sh(
            &repos.join("remote"),
            "echo d >> frete.txt && git commit -qam d && git push -q origin HEAD:refs/merge-requests/7/head",
        );
        let s3 = head();
        set(&s3);
        kind.set_rows(Some(rows(&s3)));
        agents::refresh(&kind, &mut st, &none);
        assert_eq!(
            agents::due(&mut st, &none, &none, &lim),
            vec![key.clone()],
            "commit novo reabre"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
