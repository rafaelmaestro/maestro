//! O Mergeável: leva cada MR seu até ficar pronto para o merge, sem fazer o merge.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

use serde_json::{Value, json};

use crate::{
    agents::{AgentDef, Instance, Item, Kind, Output, Owner, Pose, Status},
    mr::{self, Status as Ci},
    mrs::{self, Row},
};

const AGENT: &str = include_str!("../agents/mergeavel/agent.json");
const PROMPT: &str = include_str!("../agents/mergeavel/prompt.md");

pub struct Mergeavel {
    def: AgentDef,
    prompt: String,
    rows: Mutex<(String, Vec<Row>)>,
    repos: Mutex<HashMap<String, PathBuf>>,
}

impl Mergeavel {
    pub fn new() -> Self {
        let (def, prompt) = AgentDef::load(AGENT, PROMPT);
        Self {
            def,
            prompt,
            rows: Mutex::new((String::new(), vec![])),
            repos: Mutex::new(HashMap::new()),
        }
    }

    /// A inbox "Meus" de cada volta do polling: quem sou eu e os meus MRs abertos.
    pub fn set_rows(&self, me: &str, rows: Vec<Row>) {
        *self.rows.lock().unwrap() = (me.to_string(), rows);
    }

    fn me(&self) -> String {
        self.rows.lock().unwrap().0.clone()
    }

    fn repo(&self, path: &str) -> Option<PathBuf> {
        if let Some(r) = self.repos.lock().unwrap().get(path) {
            return Some(r.clone());
        }
        let found = repo_of(path, &local_repos(&mrs::repos_root()))?;
        self.repos
            .lock()
            .unwrap()
            .insert(path.into(), found.clone());
        Some(found)
    }
}

/// As pastas diretas de `root` que são repos (`.git` diretório; worktree tem `.git` arquivo).
fn local_repos(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(".git").is_dir())
        .collect();
    v.sort();
    v
}

fn repo_of(path: &str, repos: &[PathBuf]) -> Option<PathBuf> {
    repos
        .iter()
        .find(|r| crate::audit::project_of(r).as_deref() == Some(path))
        .cloned()
}

fn data(inst: &Instance) -> (String, u64, String, String) {
    let d = &inst.data;
    (
        d["path"].as_str().unwrap_or_default().into(),
        d["iid"].as_u64().unwrap_or_default(),
        d["source"].as_str().unwrap_or_default().into(),
        d["target"].as_str().unwrap_or_default().into(),
    )
}

fn base(path: &str, iid: u64) -> String {
    format!("projects/{}/merge_requests/{iid}", mrs::enc(path))
}

struct Mr {
    detail: Value,
    jobs: Value,
    discussions: Value,
    approvals: Value,
}

// ponytail: lê os jobs e as aprovações a cada volta (2 chamadas por MR por minuto); guardar por pipeline se pesar
fn fetch(path: &str, iid: u64) -> Result<Mr, String> {
    let b = base(path, iid);
    let detail = mrs::read(&b, false)?;
    let jobs = match detail["head_pipeline"]["id"].as_u64() {
        Some(p) => mrs::read(
            &format!(
                "projects/{}/pipelines/{p}/jobs?per_page=100",
                mrs::enc(path)
            ),
            false,
        )?,
        None => Value::Null,
    };
    let discussions = mrs::read(&format!("{b}/discussions?per_page=100"), true)?;
    let approvals = mrs::read(&format!("{b}/approvals"), false).unwrap_or(Value::Null);
    Ok(Mr {
        detail,
        jobs,
        discussions,
        approvals,
    })
}

fn author(n: &Value) -> &str {
    n["author"]["username"].as_str().unwrap_or_default()
}

/// As threads resolvíveis abertas, sem sistema, juiz nem nota solta de bot.
fn open_threads(discussions: &Value) -> Vec<&Value> {
    discussions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| {
            let n = &d["notes"][0];
            // achado do juiz (`juiz-f`) é thread para corrigir; o resto dele (veredito, resumo) não
            let juiz = n["body"]
                .as_str()
                .is_some_and(|b| b.contains("<!-- juiz-") && !b.contains("<!-- juiz-f "));
            let loose_bot = mr::is_bot(author(n)) && n["resolvable"] != true;
            n["system"] != true
                && !juiz
                && !loose_bot
                && n["resolvable"] == true
                && n["resolved"] != true
        })
        .collect()
}

fn item(
    id: impl Into<String>,
    label: &str,
    detail: impl Into<String>,
    owner: Owner,
    status: Status,
) -> Item {
    Item {
        id: id.into(),
        label: label.into(),
        detail: detail.into(),
        owner,
        status,
    }
}

fn short(s: &str, n: usize) -> String {
    let s = s.replace('\n', " ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// O checklist do objetivo, a partir do que o GitLab devolveu e do `memo` da instância.
const PUSH_WAIT: u64 = 600;

fn items_of(m: &Mr, me: &str, memo: &Value, now: u64) -> Vec<Item> {
    let mut v = vec![];
    let ci = mrs::ci_of(&m.detail);
    let head = m.detail["sha"].as_str().unwrap_or_default();
    let pipe_sha = m.detail["head_pipeline"]["sha"].as_str().unwrap_or(head);
    let pushed = memo["pushed_sha"].as_str();
    let pushed_at = memo["pushed_at"].as_u64().unwrap_or_default();
    let failed = mr::failed_job(&m.jobs);
    // só o push do próprio agente segura; outro push na branch ou 10 min sem pipeline liberam
    let waiting_push =
        pushed.is_some_and(|p| p != pipe_sha) && now.saturating_sub(pushed_at) < PUSH_WAIT;
    let pipe = if waiting_push {
        item(
            "pipeline",
            "Pipeline",
            "esperando o pipeline do push",
            Owner::Others,
            Status::Wait,
        )
    } else {
        match (ci, &failed) {
            (Ci::Fail, Some((job, _))) => item(
                format!("pipeline:{job}"),
                "Pipeline",
                format!("falhou em {job}"),
                Owner::Agent,
                Status::Bad,
            ),
            (Ci::Fail, None) => item(
                "pipeline",
                "Pipeline",
                "cancelado ou só com falha permitida",
                Owner::Others,
                Status::Wait,
            ),
            (Ci::Running, _) => item(
                "pipeline",
                "Pipeline",
                "rodando",
                Owner::Others,
                Status::Wait,
            ),
            (Ci::None, _) => item(
                "pipeline",
                "Pipeline",
                "sem pipeline",
                Owner::Others,
                Status::Ok,
            ),
            (Ci::Ok, _) => item("pipeline", "Pipeline", "verde", Owner::Others, Status::Ok),
        }
    };
    let pipe_is_sonar = pipe.id.starts_with("pipeline:sonar");
    v.push(pipe);
    v.push(match mr::sonar(&m.jobs) {
        _ if waiting_push => item(
            "sonar",
            "Sonar",
            "espera o pipeline",
            Owner::Others,
            Status::Wait,
        ),
        Ci::Fail if pipe_is_sonar => item(
            "sonar",
            "Sonar",
            "reprovado (ver Pipeline)",
            Owner::Others,
            Status::Wait,
        ),
        Ci::Fail => item(
            "sonar",
            "Sonar",
            "quality gate reprovado",
            Owner::Agent,
            Status::Bad,
        ),
        Ci::Running => item("sonar", "Sonar", "analisando", Owner::Others, Status::Wait),
        Ci::Ok => item("sonar", "Sonar", "aprovado", Owner::Others, Status::Ok),
        Ci::None => item(
            "sonar",
            "Sonar",
            "sem Sonar neste pipeline",
            Owner::Others,
            Status::Ok,
        ),
    });
    let threads = open_threads(&m.discussions);
    for d in &threads {
        let notes = d["notes"].as_array().cloned().unwrap_or_default();
        let first = &notes[0];
        let last = notes.last().unwrap_or(first);
        let at = first["position"]["new_path"].as_str().map_or_else(
            || "geral".to_string(),
            |p| {
                first["position"]["new_line"]
                    .as_u64()
                    .map_or(p.to_string(), |l| format!("{p}:{l}"))
            },
        );
        let mine = author(last) == me;
        let detail = format!(
            "@{} em {at}: {}",
            author(first),
            short(first["body"].as_str().unwrap_or_default(), 70)
        );
        let id = format!("thread:{}", d["id"].as_str().unwrap_or_default());
        v.push(if mine {
            item(
                id,
                "Comentários",
                format!("respondido, esperando @{}", author(first)),
                Owner::Others,
                Status::Wait,
            )
        } else {
            item(id, "Comentários", detail, Owner::Agent, Status::Bad)
        });
    }
    if threads.is_empty() {
        v.push(item(
            "threads",
            "Comentários",
            "nenhum aberto",
            Owner::Others,
            Status::Ok,
        ));
    }
    if memo["conflict"] == true {
        v.push(item(
            "conflict",
            "Conflito",
            "a branch do MR mudou e o rebase conflitou",
            Owner::Agent,
            Status::Bad,
        ));
    }
    if ci == Ci::Ok && !waiting_push && memo["reviewed_sha"].as_str() != Some(head) {
        v.push(item(
            format!("review:{}", &head[..head.len().min(8)]),
            "Revisão própria",
            "revisar o diff contra o destino",
            Owner::Agent,
            Status::Bad,
        ));
    }
    let required = m.approvals["approvals_required"]
        .as_u64()
        .unwrap_or_default();
    let left = m.approvals["approvals_left"].as_u64().unwrap_or_default();
    let given = m.approvals["approved_by"]
        .as_array()
        .map_or(0, |a| a.len() as u64);
    v.push(if left > 0 {
        item(
            "approvals",
            "Aprovações",
            format!("{given} de {}", given + left),
            Owner::Others,
            Status::Wait,
        )
    } else if required == 0 && given == 0 {
        item(
            "approvals",
            "Aprovações",
            "nenhuma exigida",
            Owner::Others,
            Status::Ok,
        )
    } else {
        item(
            "approvals",
            "Aprovações",
            format!("{given} de {}", given.max(required)),
            Owner::Others,
            Status::Ok,
        )
    });
    v
}

fn should_undraft(m: &Mr) -> bool {
    m.detail["draft"] == true && mrs::ci_of(&m.detail) == Ci::Ok && mr::sonar(&m.jobs) != Ci::Fail
}

fn undrafted(title: &str) -> String {
    let t = title.trim_start();
    ["Draft:", "[Draft]", "(Draft)"]
        .iter()
        .find_map(|p| t.strip_prefix(p))
        .map_or_else(|| title.to_string(), |r| r.trim_start().to_string())
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("git falhou")
            .to_string())
    }
}

/// A worktree do MR, HEAD destacado na branch remota; trabalho local (mudança ou commit não publicado) fica.
fn prepare(repo: &Path, dir: &Path, source: &str, target: &str) -> Result<(), String> {
    git(repo, &["fetch", "-q", "origin", source, target])?;
    let remote = format!("origin/{source}");
    if !dir.join(".git").exists() {
        if let Some(p) = dir.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        git(
            repo,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                &dir.display().to_string(),
                &remote,
            ],
        )?;
        let exclude = git(dir, &["rev-parse", "--git-path", "info/exclude"])?;
        let exclude = if Path::new(&exclude).is_absolute() {
            PathBuf::from(exclude)
        } else {
            dir.join(exclude)
        };
        let cur = std::fs::read_to_string(&exclude).unwrap_or_default();
        if !cur.lines().any(|l| l == ".maestro/") {
            if let Some(p) = exclude.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            let _ = std::fs::write(&exclude, format!("{cur}\n.maestro/\n"));
        }
        return Ok(());
    }
    let rebasing = git(dir, &["rev-parse", "--git-path", "rebase-merge"])
        .map(|p| dir.join(&p).exists() || Path::new(&p).exists())
        .unwrap_or(false);
    let clean = git(dir, &["status", "--porcelain"])?.is_empty();
    let unpushed = !git(dir, &["rev-list", &format!("{remote}..HEAD")])?.is_empty();
    if !rebasing && clean && !unpushed {
        git(dir, &["reset", "-q", "--hard", &remote])?;
    }
    Ok(())
}

/// Rebase e push normal na branch do MR; conflito desfaz e vira pendência. Nunca força.
fn push(dir: &Path, source: &str, memo: &mut Value) -> Vec<String> {
    let remote = format!("origin/{source}");
    if let Err(e) = git(dir, &["fetch", "-q", "origin", source]) {
        return vec![format!("não consegui buscar {source}: {e}")];
    }
    let ahead = git(dir, &["rev-list", "--count", &format!("{remote}..HEAD")]).unwrap_or_default();
    if ahead.is_empty() || ahead == "0" {
        memo["conflict"] = json!(false);
        return vec![];
    }
    if let Err(e) = git(dir, &["rebase", "-q", &remote]) {
        let conflict =
            git(dir, &["diff", "--name-only", "--diff-filter=U"]).is_ok_and(|f| !f.is_empty());
        let _ = git(dir, &["rebase", "--abort"]);
        if !conflict {
            return vec![format!("rebase em {source} falhou: {e}")];
        }
        memo["conflict"] = json!(true);
        return vec![format!("conflito com {source}: não fiz push")];
    }
    memo["conflict"] = json!(false);
    match git(
        dir,
        &["push", "-q", "origin", &format!("HEAD:refs/heads/{source}")],
    ) {
        Ok(_) => {
            memo["pushed_sha"] = json!(git(dir, &["rev-parse", "HEAD"]).unwrap_or_default());
            memo["pushed_at"] = json!(crate::news::now());
            vec![format!("push de {ahead} commit(s) em {source}")]
        }
        Err(e) => vec![format!("push rejeitado em {source}: {e}")],
    }
}

/// Só respostas para threads abertas deste MR.
fn valid_replies<'a>(
    out: &'a Output,
    discussions: &Value,
) -> (Vec<&'a crate::agents::Reply>, usize) {
    let ids: Vec<&str> = open_threads(discussions)
        .iter()
        .filter_map(|d| d["id"].as_str())
        .collect();
    let ok: Vec<_> = out
        .replies
        .iter()
        .filter(|r| ids.contains(&r.thread.as_str()) && !r.body.trim().is_empty())
        .collect();
    let bad = out.replies.len() - ok.len();
    (ok, bad)
}

/// A worktree que é dona do MR: a da branch, ou a da feature fatiada pelo `/mr` (`<branch>-n`).
fn owns(branch: &str, source: &str) -> bool {
    source == branch
        || source
            .strip_prefix(branch)
            .and_then(|r| r.strip_prefix('-'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Na aba MR da feature, o comentário que o Mergeável respondeu aparece como enviado.
fn mark_sent(path: &str, source: &str, note: u64) {
    for inv in crate::feature::inventories() {
        let mine = inv.worktrees.iter().any(|w| {
            owns(&w.branch, source) && crate::audit::project_of(&w.repo).as_deref() == Some(path)
        });
        if mine && !crate::feature::state_lines(&inv.id, "sent").contains(&note.to_string()) {
            crate::feature::add_state_line(&inv.id, "sent", &note.to_string());
        }
    }
}

/// Só resolve a thread que acabou de receber resposta nesta execução.
fn to_resolve(out: &Output, replied: &[String]) -> Vec<String> {
    out.resolve
        .iter()
        .filter(|t| replied.contains(t))
        .cloned()
        .collect()
}

fn trace(path: &str, job: u64) -> String {
    Command::new("glab")
        .args([
            "api",
            &format!("projects/{}/jobs/{job}/trace", mrs::enc(path)),
        ])
        .output()
        .map(|o| {
            let t = String::from_utf8_lossy(&o.stdout);
            let lines: Vec<&str> = t.lines().filter(|l| !l.starts_with("section_")).collect();
            lines[lines.len().saturating_sub(300)..].join("\n")
        })
        .unwrap_or_default()
}

/// `.maestro/`: o log dos jobs que falharam (Sonar incluído) e o texto das threads abertas.
fn notes_for_agent(dir: &Path, path: &str, m: &Mr) {
    let d = dir.join(".maestro");
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::create_dir_all(&d);
    for j in m
        .jobs
        .as_array()
        .into_iter()
        .flatten()
        .filter(|j| j["status"] == "failed")
    {
        let (Some(id), Some(name)) = (j["id"].as_u64(), j["name"].as_str()) else {
            continue;
        };
        let t = trace(path, id).replace('\u{1b}', "");
        let _ = std::fs::write(d.join(format!("job-{name}.log")), t);
    }
    let desc = m.detail["description"].as_str().unwrap_or_default();
    let _ = std::fs::write(d.join("description.md"), desc);
    let threads: Vec<String> = open_threads(&m.discussions)
        .iter()
        .map(|t| {
            let n0 = &t["notes"][0];
            let at = n0["position"]["new_path"].as_str().map_or_else(
                || "geral".into(),
                |p| {
                    format!(
                        "{p}:{}",
                        n0["position"]["new_line"].as_u64().unwrap_or_default()
                    )
                },
            );
            let notes: Vec<String> = t["notes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|n| {
                    format!(
                        "  @{}: {}",
                        author(n),
                        n["body"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            format!(
                "THREAD_ID: {}\nARQUIVO: {at}\n{}",
                t["id"].as_str().unwrap_or_default(),
                notes.join("\n")
            )
        })
        .collect();
    let _ = std::fs::write(d.join("threads.md"), threads.join("\n\n"));
}

impl Kind for Mergeavel {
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
        let rows = self.rows.lock().unwrap().1.clone();
        rows.into_iter()
            .map(|r| Instance {
                key: r.key(),
                repo: r.proj().to_string(),
                reference: format!("{} !{}", r.proj(), r.iid),
                title: r.title.clone(),
                branch: r.source.clone(),
                data: json!({ "path": r.path, "iid": r.iid, "source": r.source, "target": r.target, "web_url": r.web_url }),
            })
            .collect()
    }

    fn items(&self, inst: &Instance, memo: &mut Value) -> Result<Vec<Item>, String> {
        let (path, iid, _, _) = data(inst);
        if self.repo(&path).is_none() {
            return Err("sem repo local, não acompanhado".into());
        }
        let m = fetch(&path, iid)?;
        if should_undraft(&m) {
            let title = undrafted(m.detail["title"].as_str().unwrap_or_default());
            let _ = mrs::write("PUT", &base(&path, iid), &json!({ "title": title }));
        }
        Ok(items_of(&m, &self.me(), memo, crate::news::now()))
    }

    fn workspace(&self, inst: &Instance) -> Result<PathBuf, String> {
        let (path, iid, source, target) = data(inst);
        let repo = self.repo(&path).ok_or("sem repo local")?;
        let dir = dir_of(inst, iid);
        prepare(&repo, &dir, &source, &target)?;
        if let Ok(m) = fetch(&path, iid) {
            notes_for_agent(&dir, &path, &m);
        }
        Ok(dir)
    }

    fn vars(&self, inst: &Instance, _: &Value) -> Vec<(&'static str, String)> {
        let (_, _, source, target) = data(inst);
        vec![
            ("ref", inst.reference.clone()),
            ("title", inst.title.clone()),
            ("source", source),
            ("target", target),
        ]
    }

    fn publish(&self, inst: &Instance, dir: &Path, out: &Output, memo: &mut Value) -> Vec<String> {
        let (path, iid, source, _) = data(inst);
        let mut lines = push(dir, &source, memo);
        let sent = memo["sent"].as_array().cloned().unwrap_or_default();
        if sent
            .iter()
            .any(|s| s.as_str().is_some_and(|s| s.starts_with("review:")))
        {
            memo["reviewed_sha"] =
                json!(git(dir, &["rev-parse", &format!("origin/{source}")]).unwrap_or_default());
        }
        if let Some(d) = out.description.as_deref().filter(|d| !d.trim().is_empty()) {
            match mrs::write("PUT", &base(&path, iid), &json!({ "description": d })) {
                Ok(_) => lines.push("atualizei a descrição do MR".into()),
                Err(e) => lines.push(format!("não consegui atualizar a descrição: {e}")),
            }
        }
        if out.replies.is_empty() && out.retry.is_empty() {
            return lines;
        }
        let Ok(m) = fetch(&path, iid) else {
            lines.push("não consegui ler o MR para publicar as respostas".into());
            return lines;
        };
        let (ok, bad) = valid_replies(out, &m.discussions);
        let mut replied = vec![];
        for r in ok {
            let at = format!("{}/discussions/{}/notes", base(&path, iid), r.thread);
            match mrs::write("POST", &at, &json!({ "body": r.body })) {
                Ok(_) => {
                    let first = open_threads(&m.discussions)
                        .into_iter()
                        .find(|d| d["id"].as_str() == Some(r.thread.as_str()))
                        .and_then(|d| d["notes"][0]["id"].as_u64());
                    if let Some(n) = first {
                        mark_sent(&path, &source, n);
                    }
                    replied.push(r.thread.clone());
                    lines.push(format!("respondi a thread {}", short(&r.thread, 8)));
                }
                Err(e) => lines.push(format!("não consegui responder a thread: {e}")),
            }
        }
        if bad > 0 {
            lines.push(format!(
                "ignorei {bad} resposta(s) para thread que não está aberta neste MR"
            ));
        }
        for t in to_resolve(out, &replied) {
            let at = format!("{}/discussions/{t}", base(&path, iid));
            match mrs::write("PUT", &at, &json!({ "resolved": true })) {
                Ok(_) => lines.push(format!("resolvi a thread {}", short(&t, 8))),
                Err(e) => lines.push(format!("não consegui resolver a thread: {e}")),
            }
        }
        for j in m.jobs.as_array().into_iter().flatten() {
            let (Some(id), Some(name)) = (j["id"].as_u64(), j["name"].as_str()) else {
                continue;
            };
            if j["status"] == "failed" && out.retry.iter().any(|r| r == name) {
                match mrs::write(
                    "POST",
                    &format!("projects/{}/jobs/{id}/retry", mrs::enc(&path)),
                    &json!({}),
                ) {
                    Ok(_) => lines.push(format!("rodei {name} de novo")),
                    Err(e) => lines.push(format!("não consegui rodar {name} de novo: {e}")),
                }
            }
        }
        lines
    }

    fn gone(&self, inst: &Instance) {
        let (path, iid, _, _) = data(inst);
        let dir = dir_of(inst, iid);
        remove(self.repo(&path).as_deref(), &dir);
    }
}

fn remove(repo: Option<&Path>, dir: &Path) {
    if let Some(repo) = repo {
        let _ = git(
            repo,
            &["worktree", "remove", "--force", &dir.display().to_string()],
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

pub fn portrait(pose: Pose) -> &'static [u8] {
    match pose {
        Pose::Work => include_bytes!("../agents/mergeavel/poses/work.png"),
        Pose::Ask => include_bytes!("../agents/mergeavel/poses/ask.png"),
        Pose::Sleep => include_bytes!("../agents/mergeavel/poses/sleep.png"),
        Pose::Ready => include_bytes!("../agents/mergeavel/poses/ready.png"),
        Pose::Stuck => include_bytes!("../agents/mergeavel/poses/stuck.png"),
    }
}

/// A chave do estado do Mergeável de um MR: `https://gitlab.com/g/p/-/merge_requests/7` → `mergeavel:g/p!7`.
pub fn state_key(web_url: &str, iid: u64) -> Option<String> {
    let path = web_url
        .split_once("://")?
        .1
        .split_once('/')?
        .1
        .split_once("/-/merge_requests/")?
        .0;
    Some(crate::agents::State::key(
        "mergeavel",
        &format!("{path}!{iid}"),
    ))
}

fn dir_of(inst: &Instance, iid: u64) -> PathBuf {
    crate::agents::root()
        .join("mergeavel")
        .join(format!("{}-{iid}", inst.repo))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sh(dir: &Path, cmd: &str) {
        let ok = Command::new("sh")
            .args(["-c", cmd])
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "{cmd}");
    }

    #[test]
    fn repo_by_project() {
        let root = tmp("repos");
        for (n, url) in [
            ("a", "git@gitlab.com:g/a.git"),
            ("b", "https://gitlab.com/g/b.git"),
        ] {
            sh(
                &root,
                &format!("git init -q {n} && git -C {n} remote add origin {url}"),
            );
        }
        std::fs::create_dir_all(root.join("pasta")).unwrap();
        let repos = local_repos(&root);
        assert_eq!(repos.len(), 2);
        assert_eq!(repo_of("g/b", &repos), Some(root.join("b")));
        assert_eq!(repo_of("g/c", &repos), None);
    }

    fn mr(ci: &str, jobs: Value, discussions: Value, approvals: Value) -> Mr {
        Mr {
            detail: json!({ "sha": "abc12345ff", "draft": true, "head_pipeline": { "id": 1, "status": ci, "sha": "abc12345ff" } }),
            jobs,
            discussions,
            approvals,
        }
    }

    fn disc(id: &str, notes: &[(&str, &str)]) -> Value {
        json!({ "id": id, "notes": notes.iter().map(|(w, b)| json!({
            "author": { "username": w }, "body": b, "resolvable": true, "resolved": false, "system": false
        })).collect::<Vec<_>>() })
    }

    fn find<'a>(v: &'a [Item], id: &str) -> &'a Item {
        v.iter()
            .find(|i| i.id == id)
            .unwrap_or_else(|| panic!("sem {id}: {v:?}"))
    }

    #[test]
    fn pipeline_items() {
        let jobs = json!([{ "id": 9, "name": "test:unit", "status": "failed", "web_url": "u" }]);
        let v = items_of(
            &mr("failed", jobs, json!([]), json!({})),
            "eu",
            &Value::Null,
            0,
        );
        assert_eq!(find(&v, "pipeline:test:unit").owner, Owner::Agent);
        let v = items_of(
            &mr("running", json!([]), json!([]), json!({})),
            "eu",
            &Value::Null,
            0,
        );
        assert_eq!(
            (find(&v, "pipeline").owner, find(&v, "pipeline").status),
            (Owner::Others, Status::Wait)
        );
        let v = items_of(
            &mr("success", json!([]), json!([]), json!({})),
            "eu",
            &Value::Null,
            0,
        );
        assert_eq!(find(&v, "pipeline").status, Status::Ok);
        let v = items_of(
            &mr(
                "failed",
                json!([{ "id": 9, "name": "t", "status": "failed" }]),
                json!([]),
                json!({}),
            ),
            "eu",
            &json!({ "pushed_sha": "novo", "pushed_at": 1000 }),
            1100,
        );
        assert_eq!(find(&v, "pipeline").detail, "esperando o pipeline do push");
        let red = || {
            mr(
                "failed",
                json!([{ "id": 9, "name": "t", "status": "failed" }]),
                json!([]),
                json!({}),
            )
        };
        let v = items_of(
            &red(),
            "eu",
            &json!({ "pushed_sha": "novo", "pushed_at": 1000 }),
            1000 + PUSH_WAIT,
        );
        assert_eq!(
            find(&v, "pipeline:t").owner,
            Owner::Agent,
            "10 min sem o pipeline do push: libera"
        );
        let v = items_of(
            &red(),
            "eu",
            &json!({ "pushed_sha": "abc12345ff", "pushed_at": 1000 }),
            1100,
        );
        assert_eq!(
            find(&v, "pipeline:t").owner,
            Owner::Agent,
            "pipeline do push chegou e falhou: é do agente"
        );
    }

    #[test]
    fn sonar_with_green_pipeline() {
        let jobs = json!([{ "id": 2, "name": "sonar", "status": "failed", "allow_failure": true }]);
        let m = mr("success", jobs, json!([]), json!({}));
        let v = items_of(&m, "eu", &Value::Null, 0);
        assert_eq!(find(&v, "sonar").owner, Owner::Agent);
        assert!(
            !should_undraft(&m),
            "verde com Sonar reprovado fica em draft"
        );
        assert!(should_undraft(&mr(
            "success",
            json!([]),
            json!([]),
            json!({})
        )));
    }

    #[test]
    fn threads_by_last_author() {
        let d = json!([
            disc("t1", &[("ana", "isso não devia vir do env?")]),
            disc("t2", &[("ana", "e aqui?"), ("eu", "corrigido")]),
            json!({ "id": "t3", "notes": [{ "author": { "username": "x" }, "body": "<!-- juiz-ok --> aprovado", "resolvable": true, "resolved": false }] }),
            json!({ "id": "t4", "notes": [{ "author": { "username": "x" }, "body": "mudou", "system": true, "resolvable": true }] }),
            json!({ "id": "t5", "notes": [{ "author": { "username": "GitLabDuo" }, "body": "nada a comentar", "resolvable": false }] }),
            json!({ "id": "t6", "notes": [{ "author": { "username": "x" }, "body": "🟠 vaza conexão\n<!-- juiz-f F1 r1 b1bebbfe -->", "resolvable": true, "resolved": false }] }),
        ]);
        let v = items_of(
            &mr("running", json!([]), d, json!({})),
            "eu",
            &Value::Null,
            0,
        );
        assert_eq!(find(&v, "thread:t1").owner, Owner::Agent);
        assert_eq!(find(&v, "thread:t2").owner, Owner::Others);
        assert_eq!(find(&v, "thread:t6").owner, Owner::Agent);
        assert!(
            !v.iter()
                .any(|i| ["thread:t3", "thread:t4", "thread:t5"].contains(&i.id.as_str()))
        );
        let v = items_of(
            &mr("running", json!([]), json!([]), json!({})),
            "eu",
            &Value::Null,
            0,
        );
        assert_eq!(find(&v, "threads").status, Status::Ok);
    }

    #[test]
    fn approvals_and_review() {
        let ap = json!({ "approvals_required": 2, "approvals_left": 1, "approved_by": [{}] });
        let v = items_of(
            &mr("success", json!([]), json!([]), ap),
            "eu",
            &Value::Null,
            0,
        );
        let a = find(&v, "approvals");
        assert_eq!(
            (a.owner, a.status, a.detail.as_str()),
            (Owner::Others, Status::Wait, "1 de 2")
        );
        assert_eq!(find(&v, "review:abc12345").owner, Owner::Agent);
        let v = items_of(
            &mr("success", json!([]), json!([]), json!({})),
            "eu",
            &json!({ "reviewed_sha": "abc12345ff" }),
            0,
        );
        assert!(!v.iter().any(|i| i.id.starts_with("review:")));
        let v = items_of(
            &mr("running", json!([]), json!([]), json!({})),
            "eu",
            &Value::Null,
            0,
        );
        assert!(
            !v.iter().any(|i| i.id.starts_with("review:")),
            "revisão só com verde"
        );
        let v = items_of(
            &mr("success", json!([]), json!([]), json!({})),
            "eu",
            &json!({ "conflict": true }),
            0,
        );
        assert_eq!(find(&v, "conflict").owner, Owner::Agent);
    }

    #[test]
    fn replies_only_for_open_threads() {
        let out = Output {
            replies: vec![
                crate::agents::Reply {
                    thread: "t1".into(),
                    body: "feito".into(),
                },
                crate::agents::Reply {
                    thread: "outro".into(),
                    body: "x".into(),
                },
            ],
            ..Output::default()
        };
        let (ok, bad) = valid_replies(&out, &json!([disc("t1", &[("ana", "?")])]));
        assert_eq!((ok.len(), bad), (1, 1));
    }

    #[test]
    fn resolve_only_replied() {
        let out = Output {
            resolve: vec!["t1".into(), "t2".into()],
            ..Output::default()
        };
        assert_eq!(to_resolve(&out, &["t1".into()]), vec!["t1".to_string()]);
        assert!(to_resolve(&out, &[]).is_empty());
    }

    #[test]
    fn owns_slices() {
        assert!(owns("feat/x", "feat/x"));
        assert!(owns("feat/x", "feat/x-2"));
        assert!(!owns("feat/x", "feat/x-y"));
        assert!(!owns("feat/x", "feat/xy"));
    }

    #[test]
    fn undraft_title() {
        assert_eq!(undrafted("Draft: feat: x"), "feat: x");
        assert_eq!(undrafted("[Draft] feat: x"), "feat: x");
        assert_eq!(undrafted("feat: x"), "feat: x");
    }

    fn remote_with_repo(name: &str) -> (PathBuf, PathBuf) {
        let root = tmp(name);
        sh(
            &root,
            "git init -q --bare -b main remote.git && git init -q -b main repo && cd repo && git remote add origin $(cd .. && pwd)/remote.git && git config user.email t@t && git config user.name t && echo a > a.txt && git add -A && git commit -qm init && git push -q origin main && git checkout -q -b feat && git push -q origin feat",
        );
        (root.clone(), root.join("repo"))
    }

    #[test]
    fn worktree_keeps_local_work() {
        let (root, repo) = remote_with_repo("wt");
        let dir = root.join("agents/x-1");
        prepare(&repo, &dir, "feat", "main").unwrap();
        assert!(dir.join("a.txt").exists());
        let exclude = git(&dir, &["rev-parse", "--git-path", "info/exclude"]).unwrap();
        let exclude = if Path::new(&exclude).is_absolute() {
            PathBuf::from(exclude)
        } else {
            dir.join(exclude)
        };
        assert!(
            std::fs::read_to_string(exclude)
                .unwrap()
                .contains(".maestro/")
        );
        sh(
            &root,
            "git clone -q remote.git other && cd other && git checkout -q feat && echo b > b.txt && git add -A && git commit -qm b && git push -q origin feat",
        );
        prepare(&repo, &dir, "feat", "main").unwrap();
        assert!(dir.join("b.txt").exists(), "remoto avançou: HEAD atualiza");
        sh(&dir, "echo local > c.txt");
        sh(
            &root,
            "cd other && echo d > d.txt && git add -A && git commit -qm d && git push -q origin feat",
        );
        prepare(&repo, &dir, "feat", "main").unwrap();
        assert!(!dir.join("d.txt").exists(), "mudança local: não reseta");
        sh(&dir, "git add -A && git commit -qm local");
        prepare(&repo, &dir, "feat", "main").unwrap();
        assert!(dir.join("c.txt").exists(), "commit não publicado fica");
    }

    #[test]
    fn push_rebase_and_conflict() {
        let (root, repo) = remote_with_repo("push");
        let dir = root.join("agents/x-2");
        prepare(&repo, &dir, "feat", "main").unwrap();
        let mut memo = json!({});
        assert!(
            push(&dir, "feat", &mut memo).is_empty(),
            "sem commit novo: nada"
        );
        sh(&dir, "echo z > z.txt && git add -A && git commit -qm z");
        sh(
            &root,
            "git clone -q remote.git other && cd other && git checkout -q feat && echo y > y.txt && git add -A && git commit -qm y && git push -q origin feat",
        );
        let lines = push(&dir, "feat", &mut memo);
        assert!(lines[0].starts_with("push de 1"), "{lines:?}");
        assert_eq!(memo["conflict"], json!(false));
        assert_eq!(
            git(&root.join("remote.git"), &["rev-parse", "feat"]).unwrap(),
            memo["pushed_sha"].as_str().unwrap()
        );
        sh(
            &dir,
            "echo agente > a.txt && git add -A && git commit -qm a1",
        );
        sh(
            &root,
            "cd other && git pull -q --rebase origin feat && echo outro > a.txt && git add -A && git commit -qm a2 && git push -q origin feat",
        );
        let before = git(&root.join("remote.git"), &["rev-parse", "feat"]).unwrap();
        let lines = push(&dir, "feat", &mut memo);
        assert!(lines[0].starts_with("conflito"), "{lines:?}");
        assert_eq!(memo["conflict"], json!(true));
        assert_eq!(
            git(&root.join("remote.git"), &["rev-parse", "feat"]).unwrap(),
            before,
            "remoto intacto"
        );
        remove(Some(&repo), &dir);
        assert!(!dir.exists());
        assert!(!git(&repo, &["worktree", "list"]).unwrap().contains("x-2"));
        assert!(
            git(&root.join("remote.git"), &["rev-parse", "feat"]).is_ok(),
            "branch remota fica"
        );
    }

    #[test]
    fn state_key_from_url() {
        assert_eq!(
            state_key("https://gitlab.com/g/p/-/merge_requests/7", 7).as_deref(),
            Some("mergeavel:g/p!7")
        );
        assert_eq!(state_key("nada", 7), None);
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
    print(json.dumps({"username": "eu"}))
elif ep.startswith("merge_requests?") and "author_username=eu" in ep:
    print(json.dumps(st["mine"]))
elif ep.startswith("merge_requests?") or ep.startswith("groups/"):
    print("[]")
elif ep.endswith("/trace"):
    print("FAIL src/frete.test.ts > arredonda centavos")
elif re.search(r"/pipelines/\d+/jobs", ep):
    print(json.dumps(st["jobs"]))
elif "/discussions" in ep:
    print(json.dumps(st["discussions"]))
elif ep.endswith("/approvals"):
    print(json.dumps(st["approvals"]))
elif re.search(r"/merge_requests/\d+$", ep):
    print(json.dumps(st["detail"]))
else:
    print("{}")
"#;

    const FAKE_CLAUDE: &str = r#"#!/bin/sh
cat > "$FAKE_DIR/prompt.txt"
echo "$*" >> "$FAKE_DIR/args.log"
mode=$(cat "$FAKE_DIR/mode")
if [ "$mode" = fix ]; then
  echo fix >> frete.txt && git add -A >/dev/null && git commit -qm "fix: arredonda centavos" >/dev/null
  printf '%s\n' '{"type":"result","subtype":"success","session_id":"s1","total_cost_usd":0.3,"result":"pronto\n```maestro\n{\"replies\":[{\"thread\":\"t1\",\"body\":\"corrigido, agora vem do env\"}],\"description\":\"frete vem do env\"}\n```"}'
elif [ "$mode" = ask ]; then
  printf '%s\n' '{"type":"result","subtype":"success","session_id":"s1","total_cost_usd":0.1,"result":"```maestro\n{\"ask\":\"3 ou 5 cupons?\"}\n```"}'
else
  printf '%s\n' '{"type":"result","subtype":"success","session_id":"s1","total_cost_usd":0.1,"result":"revisei, nada a mudar"}'
fi
"#;

    fn write_exec(p: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, body).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, p).unwrap();
    }

    fn set_state(fake: &Path, v: &Value) {
        std::fs::write(fake.join("state.json"), v.to_string()).unwrap();
    }

    /// Ponta a ponta com glab e claude falsos e remoto local: `cargo test e2e -- --ignored --test-threads=1`.
    #[test]
    #[ignore]
    fn e2e_mergeavel_loop() {
        use crate::agents::{self, Event as Ev, Limits, State};
        use std::collections::HashSet;
        let root = tmp("e2e");
        let (fake, repos, bin) = (root.join("fake"), root.join("repos"), root.join("bin"));
        for d in [&fake, &repos, &bin] {
            std::fs::create_dir_all(d).unwrap();
        }
        sh(&root, "git init -q --bare -b main remote.git");
        let url = format!("file://{}", root.join("remote.git").display());
        sh(
            &repos,
            &format!(
                "git init -q -b main loja && cd loja && git remote add origin {url} && echo a > frete.txt && git add -A && git commit -qm init && git push -q origin main && git checkout -q -b feat && git push -q origin feat"
            ),
        );
        let path = crate::audit::project_path(&url).unwrap();
        std::fs::write(fake.join("glab.py"), FAKE_GLAB).unwrap();
        write_exec(
            &bin.join("glab"),
            &format!(
                "#!/bin/sh\nexec python3 -I {} \"$@\"\n",
                fake.join("glab.py").display()
            ),
        );
        write_exec(&bin.join("claude"), FAKE_CLAUDE);
        // SAFETY: teste ignorado, roda sozinho com --test-threads=1
        unsafe {
            std::env::set_var(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            );
            std::env::set_var("FAKE_DIR", &fake);
            std::env::set_var("MAESTRO_REPOS", &repos);
            std::env::set_var("MAESTRO_AGENTS", root.join("agents.json"));
            std::env::set_var("MAESTRO_AGENTS_DIR", root.join("agents"));
            std::env::set_var("GIT_AUTHOR_NAME", "t");
            std::env::set_var("GIT_AUTHOR_EMAIL", "t@t");
            std::env::set_var("GIT_COMMITTER_NAME", "t");
            std::env::set_var("GIT_COMMITTER_EMAIL", "t@t");
        }
        let head = || git(&root.join("remote.git"), &["rev-parse", "feat"]).unwrap();
        let mine = json!([{ "references": { "full": format!("{path}!7") }, "iid": 7, "title": "Frete grátis", "author": { "username": "eu" },
            "sha": head(), "source_branch": "feat", "target_branch": "main", "web_url": format!("https://gitlab.com/{path}/-/merge_requests/7") }]);
        let thread = |last: &str| {
            json!([{ "id": "t1", "notes": [
            { "id": 11, "author": { "username": "ana" }, "body": "esse timeout não devia vir do env?", "resolvable": true, "resolved": false, "system": false },
            { "id": 12, "author": { "username": last }, "body": "…", "resolvable": true, "resolved": false, "system": false }
        ] }])
        };
        let detail = |status: &str, sha: &str| json!({ "sha": sha, "draft": true, "title": "Draft: Frete grátis", "head_pipeline": { "id": 5, "status": status, "sha": sha } });
        let failed = json!([{ "id": 9, "name": "test:unit", "status": "failed" }]);
        set_state(
            &fake,
            &json!({ "mine": mine, "detail": detail("failed", &head()), "jobs": failed, "discussions": thread("ana"),
            "approvals": { "approvals_required": 1, "approvals_left": 1, "approved_by": [] } }),
        );

        let kind = Mergeavel::new();
        kind.set_rows("eu", crate::mrs::rows(&mine));
        let (none, lim) = (
            HashSet::new(),
            Limits {
                parallel: 3,
                daily_usd: 20.,
            },
        );
        let mut st = State::default();
        let run = |st: &mut State, mode: &str| -> Vec<Ev> {
            std::fs::write(fake.join("mode"), mode).unwrap();
            let keys = agents::due(st, &none, &none, &lim);
            assert_eq!(
                keys.len(),
                1,
                "{:?}",
                st.insts.values().map(|i| &i.items).collect::<Vec<_>>()
            );
            let job = agents::start(&kind, st, &keys[0]).unwrap();
            let res = agents::execute(&job, "claude", &|_| {});
            agents::finish(&kind, st, &keys[0], &job.dir, res)
        };

        agents::refresh(&kind, &mut st, &none);
        let key = format!("mergeavel:{path}!7");
        let i = &st.insts[&key];
        assert!(
            i.items
                .iter()
                .any(|x| x.id == "pipeline:test:unit" && x.open_for_agent())
        );
        assert!(
            i.items
                .iter()
                .any(|x| x.id == "thread:t1" && x.open_for_agent())
        );
        let before = head();
        run(&mut st, "fix");
        let dir = st.insts[&key].dir.clone().unwrap();
        assert!(
            dir.join(".maestro/job-test:unit.log").exists()
                && dir.join(".maestro/threads.md").exists()
                && dir.join(".maestro/description.md").exists()
        );
        assert!(
            std::fs::read_to_string(fake.join("prompt.txt"))
                .unwrap()
                .contains("pipeline:test:unit")
        );
        assert_ne!(head(), before, "o Maestro fez push do commit do agente");
        let writes = std::fs::read_to_string(fake.join("writes.log")).unwrap();
        assert!(
            writes.contains("POST")
                && writes.contains("/discussions/t1/notes")
                && writes.contains("vem do env"),
            "{writes}"
        );
        let put = writes.find("frete vem do env");
        assert!(
            put.is_some_and(|p| p < writes.find("/discussions/t1/notes").unwrap()),
            "descrição antes da resposta: {writes}"
        );
        let hist: Vec<&str> = st.insts[&key]
            .history
            .iter()
            .map(|h| h.1.as_str())
            .collect();
        assert!(
            hist.iter().any(|h| h.starts_with("push de 1 commit"))
                && hist.iter().any(|h| h.starts_with("respondi")),
            "{hist:?}"
        );
        assert_eq!(st.insts[&key].session.as_deref(), Some("s1"));

        set_state(
            &fake,
            &json!({ "mine": mine, "detail": detail("running", &head()), "jobs": [], "discussions": thread("eu"),
            "approvals": { "approvals_required": 1, "approvals_left": 1, "approved_by": [] } }),
        );
        agents::refresh(&kind, &mut st, &none);
        assert!(
            agents::due(&mut st, &none, &none, &lim).is_empty(),
            "só espera os outros"
        );
        assert_eq!(
            agents::Pose::of(&st.insts[&key], false),
            agents::Pose::Sleep
        );

        set_state(
            &fake,
            &json!({ "mine": mine, "detail": detail("success", &head()), "jobs": [{ "id": 3, "name": "sonar", "status": "success" }],
            "discussions": [], "approvals": { "approvals_required": 1, "approvals_left": 0, "approved_by": [{}] } }),
        );
        agents::refresh(&kind, &mut st, &none);
        assert!(
            std::fs::read_to_string(fake.join("writes.log"))
                .unwrap()
                .contains("PUT"),
            "verde: saiu do draft"
        );
        assert!(
            st.insts[&key]
                .items
                .iter()
                .any(|x| x.id.starts_with("review:")),
            "verde: revisão própria"
        );
        run(&mut st, "review");
        assert!(
            !std::fs::read_to_string(fake.join("args.log"))
                .unwrap()
                .lines()
                .last()
                .unwrap()
                .contains("--resume"),
            "execução nova não retoma a sessão"
        );
        assert_eq!(
            agents::refresh(&kind, &mut st, &none),
            vec![Ev::Ready(key.clone())]
        );
        assert!(
            agents::refresh(&kind, &mut st, &none).is_empty(),
            "um aviso só"
        );

        set_state(
            &fake,
            &json!({ "mine": mine, "detail": detail("success", &head()), "jobs": [], "discussions": thread("ana"),
            "approvals": { "approvals_required": 1, "approvals_left": 0, "approved_by": [{}] } }),
        );
        agents::refresh(&kind, &mut st, &none);
        assert_eq!(run(&mut st, "ask"), vec![Ev::NeedsUser(key.clone())]);
        agents::refresh(&kind, &mut st, &none);
        assert!(
            agents::due(&mut st, &none, &none, &lim).is_empty(),
            "esperando a resposta"
        );
        st.insts.get_mut(&key).unwrap().answer = Some("vale o PRD: 5".into());
        run(&mut st, "review");
        assert!(
            std::fs::read_to_string(fake.join("prompt.txt"))
                .unwrap()
                .contains("vale o PRD: 5")
        );

        kind.set_rows("eu", vec![]);
        assert_eq!(
            agents::refresh(&kind, &mut st, &none),
            vec![Ev::Gone(key.clone())]
        );
        assert!(!dir.exists(), "MR saiu: worktree removida");
    }
}
