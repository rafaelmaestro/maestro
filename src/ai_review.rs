//! Revisão automática por IA: config, banco de produção só leitura e o guard de SQL do hook.

use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub daily_budget: f64,
    pub auto_comment: bool,
    /// prefixos de path que nunca são aprovados sozinhos
    pub never_approve: Vec<String>,
    /// nomes (ou ids) de conexão do dbx com credencial só de leitura
    pub read_only_connections: Vec<String>,
    /// autor → prefixos de path: fora deles, MR desse autor não entra na revisão automática
    pub author_only_in: std::collections::HashMap<String, Vec<String>>,
    /// ferramentas MCP só de leitura de uma base de conhecimento (nomes exatos)
    pub knowledge_tools: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: false,
            daily_budget: 20.,
            auto_comment: true,
            never_approve: vec!["ctbz/devops/".into()],
            read_only_connections: vec![],
            author_only_in: Default::default(),
            knowledge_tools: vec![],
        }
    }
}

pub fn config_path() -> PathBuf {
    std::env::var_os("MAESTRO_AI_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config/maestro/ai-review.json"))
}

impl Config {
    pub fn save(&self) {
        let p = config_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_string_pretty(self).unwrap());
    }

    pub fn out_of_scope(&self, author: &str, path: &str) -> bool {
        self.author_only_in
            .get(author.trim_start_matches('@'))
            .is_some_and(|ps| !ps.iter().any(|p| path.starts_with(p.as_str())))
    }

    pub fn load() -> Config {
        std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
}

/// O servidor `dbx` do `~/.claude.json`, para o revisor subir só ele.
fn dbx_server() -> Option<Value> {
    let cfg: Value =
        serde_json::from_str(&std::fs::read_to_string(home().join(".claude.json")).ok()?).ok()?;
    let s = &cfg["mcpServers"]["dbx"];
    (!s.is_null()).then(|| s.clone())
}

/// O que o `claude -p` do revisor recebe quando há banco: o MCP, o hook que barra escrita e as conexões.
pub struct Db {
    pub mcp: String,
    pub settings: String,
    pub connections: Vec<String>,
}

pub const DB_TOOLS: &[&str] = &[
    "mcp__dbx__dbx_execute_query",
    "mcp__dbx__dbx_describe_table",
    "mcp__dbx__dbx_list_tables",
    "mcp__dbx__dbx_list_databases",
    "mcp__dbx__dbx_get_schema_context",
];

pub fn db(cfg: &Config) -> Option<Db> {
    if cfg.read_only_connections.is_empty() {
        return None;
    }
    Some(Db {
        mcp: json!({ "mcpServers": { "dbx": dbx_server()? } }).to_string(),
        settings: guard_settings()?,
        connections: cfg.read_only_connections.clone(),
    })
}

/// O hook que passa toda ferramenta MCP pelo `maestro sql-guard`: sem o strict, os MCPs do usuário carregam junto.
pub fn guard_settings() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let exe = crate::feature::sh_quote(&exe.to_string_lossy());
    Some(
        json!({ "hooks": { "PreToolUse": [ {
            "matcher": "mcp__.*",
            "hooks": [ { "type": "command", "command": format!("{exe} sql-guard") } ]
        } ] } })
        .to_string(),
    )
}

const WRITE_WORDS: &[&str] = &[
    "insert",
    "update",
    "delete",
    "merge",
    "upsert",
    "drop",
    "alter",
    "create",
    "truncate",
    "grant",
    "revoke",
    "copy",
    "call",
    "do",
    "set",
    "reset",
    "begin",
    "start",
    "commit",
    "rollback",
    "savepoint",
    "vacuum",
    "lock",
    "refresh",
    "reindex",
    "cluster",
    "comment",
    "execute",
    "prepare",
    "deallocate",
    "listen",
    "notify",
    "discard",
    "import",
    "into",
    "replace",
    "rename",
    "attach",
    "detach",
    "pragma",
    "load",
];

fn strip_comments(sql: &str) -> String {
    let mut out = String::new();
    let mut rest = sql;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("--") {
            rest = r.find('\n').map_or("", |i| &r[i..]);
        } else if let Some(r) = rest.strip_prefix("/*") {
            rest = r.find("*/").map_or("", |i| &r[i + 2..]);
            out.push(' ');
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// `None` = é uma consulta só de leitura. Sem parser: palavra suspeita em qualquer lugar barra.
pub fn read_only_sql(sql: &str) -> Option<String> {
    let s = strip_comments(sql).to_lowercase();
    let s = s.trim().trim_end_matches(';').trim();
    if s.contains(';') {
        return Some("uma consulta por vez".into());
    }
    let words: Vec<&str> = s
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .collect();
    if !matches!(
        words.first().copied(),
        Some("select" | "with" | "explain" | "show" | "table" | "values")
    ) {
        return Some("só SELECT/WITH/EXPLAIN".into());
    }
    if let Some(w) = words.iter().find(|w| {
        WRITE_WORDS.contains(w)
            || w.starts_with("pg_")
            || w.starts_with("lo_")
            || w.starts_with("dblink")
            || **w == "set_config"
    }) {
        return Some(format!("`{w}` não é de leitura"));
    }
    None
}

/// O hook PreToolUse (`maestro sql-guard`): conexão fora da lista, sessão ou SQL de escrita → nega.
pub fn sql_guard(stdin: &str, allowed: &[String]) -> Option<String> {
    let v: Value = serde_json::from_str(stdin).ok()?;
    let tool = v["tool_name"].as_str().unwrap_or_default();
    let i = &v["tool_input"];
    if !DB_TOOLS.contains(&tool) {
        return Some(format!("{tool} não é permitido na revisão"));
    }
    if !i["session_id"].is_null() {
        return Some("sem sessão: passe connection_name".into());
    }
    let conn = i["connection_name"]
        .as_str()
        .or(i["connection_id"].as_str())
        .unwrap_or_default();
    if !allowed.iter().any(|a| a == conn) {
        return Some(format!(
            "conexão `{conn}` não está entre as somente leitura (use uma destas: {})",
            allowed.join(", ")
        ));
    }
    if tool == "mcp__dbx__dbx_execute_query" {
        return read_only_sql(i["sql"].as_str().unwrap_or_default());
    }
    None
}

/// Ferramenta da base de conhecimento passa; o resto cai no `sql_guard`, que nega o que não é do banco.
pub fn mcp_guard(stdin: &str, cfg: &Config) -> Option<String> {
    let tool = serde_json::from_str::<Value>(stdin).ok()?["tool_name"]
        .as_str()
        .map(String::from)
        .unwrap_or_default();
    if cfg.knowledge_tools.contains(&tool) {
        return None;
    }
    sql_guard(stdin, &cfg.read_only_connections)
}

pub fn guard_main(stdin: &str) {
    if let Some(r) = mcp_guard(stdin, &Config::load()) {
        println!(
            "{}",
            json!({ "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": r
            } })
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_leitura() {
        assert_eq!(
            read_only_sql("select count(*) from t where created_at > now()"),
            None
        );
        assert_eq!(
            read_only_sql("-- x\nWITH a AS (select 1) select * from a;"),
            None
        );
        for bad in [
            "delete from t",
            "select 1; drop table t",
            "with x as (delete from t returning *) select * from x",
            "select * into novo from t",
            "select pg_sleep(10)",
            "select set_config('transaction_read_only','off',false)",
            "/* select */ update t set a=1",
            "begin read write",
        ] {
            assert!(read_only_sql(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn guard_so_libera_a_base_listada_e_o_banco() {
        let cfg = Config {
            knowledge_tools: vec!["mcp__kb__search".into()],
            read_only_connections: vec!["PRD - x".into()],
            ..Config::default()
        };
        let ev = |t: &str, i: Value| json!({"tool_name": t, "tool_input": i}).to_string();
        assert_eq!(
            mcp_guard(&ev("mcp__kb__search", json!({"q": "x"})), &cfg),
            None
        );
        assert!(mcp_guard(&ev("mcp__kb__add_note", json!({})), &cfg).is_some());
        assert!(mcp_guard(&ev("mcp__outro__ler", json!({})), &cfg).is_some());
        let q = |sql: &str| json!({"connection_name": "PRD - x", "sql": sql});
        assert_eq!(
            mcp_guard(&ev("mcp__dbx__dbx_execute_query", q("select 1")), &cfg),
            None
        );
        assert!(mcp_guard(&ev("mcp__dbx__dbx_execute_query", q("delete from t")), &cfg).is_some());
    }

    #[test]
    fn guard_do_hook() {
        let ok = vec!["PRD - bots_api".to_string()];
        let call = |tool: &str, input: Value| {
            sql_guard(
                &json!({"tool_name": tool, "tool_input": input}).to_string(),
                &ok,
            )
        };
        assert_eq!(
            call(
                "mcp__dbx__dbx_execute_query",
                json!({"connection_name":"PRD - bots_api","sql":"select 1"})
            ),
            None
        );
        assert!(
            call(
                "mcp__dbx__dbx_execute_query",
                json!({"connection_name":"PRD - outro","sql":"select 1"})
            )
            .is_some()
        );
        assert!(
            call(
                "mcp__dbx__dbx_execute_query",
                json!({"connection_name":"PRD - bots_api","sql":"delete from t"})
            )
            .is_some()
        );
        assert!(
            call(
                "mcp__dbx__dbx_execute_query",
                json!({"session_id":"s","connection_name":"PRD - bots_api","sql":"select 1"})
            )
            .is_some()
        );
        assert!(
            call(
                "mcp__dbx__dbx_execute_batch",
                json!({"connection_name":"PRD - bots_api"})
            )
            .is_some()
        );
        assert_eq!(
            call(
                "mcp__dbx__dbx_list_tables",
                json!({"connection_name":"PRD - bots_api"})
            ),
            None
        );
    }

    #[test]
    fn portas_do_dbx() {
        let t = "| ID | Name | Group Path | Type | Host | Port | Database | Note |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n| a | PRD - experts_nfs |  | postgres | localhost | 5437 |  |  |\n| b | x |  | postgres | localhost | abc | y |  |";
        let p = parse_ports(t);
        assert_eq!(p.get("PRD - experts_nfs"), Some(&5437));
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn config_com_default() {
        let c: Config = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(c.enabled && c.auto_comment);
        assert_eq!(c.never_approve, ["ctbz/devops/"]);
        assert!(db(&c).is_none());
    }
}

/// `Name` → `Port` da tabela que o `dbx_list_connections` devolve.
fn parse_ports(table: &str) -> std::collections::HashMap<String, u16> {
    let mut rows = table
        .lines()
        .filter(|l| l.trim_start().starts_with('|'))
        .map(|l| l.split('|').map(str::trim).collect::<Vec<_>>());
    let Some(head) = rows.next() else {
        return Default::default();
    };
    let (Some(n), Some(p)) = (
        head.iter().position(|c| *c == "Name"),
        head.iter().position(|c| *c == "Port"),
    ) else {
        return Default::default();
    };
    rows.filter_map(|r| Some((r.get(n)?.to_string(), r.get(p)?.parse().ok()?)))
        .collect()
}

/// Pergunta ao próprio servidor MCP do dbx (a API pública; o `dbx.db` é interno dele).
fn dbx_ports() -> std::collections::HashMap<String, u16> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("npx")
        .args(["-y", "@dbx-app/mcp-server"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Default::default();
    };
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let msgs = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"maestro","version":"0"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"dbx_list_connections","arguments":{}}}),
    ];
    for m in msgs {
        let _ = writeln!(stdin, "{m}");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&l) else {
                continue;
            };
            if v["id"] == 2 {
                let _ = tx.send(
                    v["result"]["content"][0]["text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                );
                break;
            }
        }
    });
    let text = rx
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    parse_ports(&text)
}

/// Liga o túnel (alias do zsh, como a tela Bancos) de cada conexão cuja porta está fechada.
/// Devolve uma linha por conexão: aberta agora, ou por que não deu.
pub fn ensure_proxies(conns: &[String]) -> Vec<String> {
    use crate::tunnels;
    let ports = dbx_ports();
    let all = tunnels::load();
    let procs = tunnels::Procs::default();
    let mut out = Vec::new();
    let mut opened: Vec<u16> = Vec::new();
    for c in conns {
        let Some(&port) = ports.get(c) else {
            out.push(format!("{c}: não achei a porta no dbx"));
            continue;
        };
        if opened.contains(&port) || tunnels::listening(port) {
            continue;
        }
        let Some(t) = all.iter().find(|t| t.port == port) else {
            out.push(format!("{c}: nenhum alias de proxy na porta {port}"));
            continue;
        };
        if let Err(e) = procs.start(t) {
            out.push(format!("{c}: {} não subiu ({e})", t.name));
            continue;
        }
        let up = (0..40).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(500));
            tunnels::listening(port)
        });
        out.push(if up {
            opened.push(port);
            format!("proxy {} aberto para {c}", t.name)
        } else {
            format!("{c}: {} não abriu a porta {port} em 20 s", t.name)
        });
    }
    out
}

// ---------- fila automática e gate ----------

use crate::mrs::{self, Finding, Report, Row};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub sha: String,
    /// `queue`, `run`, `skip` ou `done`
    pub status: String,
    pub why: String,
    pub report: Option<Report>,
    pub cost: f64,
    pub at: u64,
    pub approved_sha: Option<String>,
    pub posted: usize,
    /// a barra de comentário já rodou nesta sha
    pub commented: bool,
    /// pediu no MR para resolver as threads; aprova quando resolverem
    pub wait_threads: bool,
    /// última sha revisada até o fim e o veredito dela: base da revisão incremental
    pub last: Option<(String, String)>,
    /// hash da descrição revisada: se o check `desc` reprovou e ela mudou, revisa de novo
    pub desc: u64,
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// A descrição segurou a aprovação e o autor já editou: vale revisar de novo, mesmo sem commit.
fn desc_redo(e: &Entry, desc: &str) -> bool {
    e.approved_sha.as_deref() != Some(e.sha.as_str())
        && e.desc != hash(desc)
        && e.report.as_ref().is_some_and(|r| {
            r.checks
                .iter()
                .any(|c| c.dimension == "desc" && c.status == "fail")
        })
}

impl Entry {
    /// A pill do protótipo (`AIP`): (tipo, texto). `ok`, `bad`, `inc` ou vazio.
    pub fn pill(&self) -> (&'static str, String) {
        match self.status.as_str() {
            "run" => ("", "⟳ revisando".into()),
            "queue" => ("", "na fila".into()),
            "skip" | "ignored" => ("", "pulado".into()),
            _ if self.approved_sha.as_deref() == Some(self.sha.as_str()) => {
                ("ok", "aprovado pela IA".into())
            }
            _ if self.wait_threads => ("", "esperando threads".into()),
            _ if self.report.as_ref().is_some_and(|r| r.verdict == "changes") => {
                ("bad", format!("pediu mudanças · {}", self.posted))
            }
            _ if self.posted > 0 => ("inc", format!("comentou · {}", self.posted)),
            _ => ("inc", "revise você".into()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub day: String,
    pub spent: f64,
    pub following_at: u64,
    pub following: Vec<String>,
    pub mrs: BTreeMap<String, Entry>,
}

pub fn state_path() -> PathBuf {
    std::env::var_os("MAESTRO_AI_REVIEW")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share/maestro/ai-review.json"))
}

impl State {
    pub fn load() -> State {
        std::fs::read_to_string(state_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        let p = state_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_string(self).unwrap());
    }
}

/// O que o gate olha, tudo já lido do GitLab.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub report: &'a Report,
    pub path: &'a str,
    pub author: &'a str,
    pub reviewed_sha: &'a str,
    pub head_sha: &'a str,
    pub draft: bool,
    pub ci_ok: bool,
    pub i_approved: bool,
    pub prev_approved_sha: Option<&'a str>,
    pub following: &'a [String],
    pub cfg: &'a Config,
    pub threads_open: bool,
}

/// Motivo que o gate dava quando a confiança contava; esses MRs passam no gate de novo.
const LOW_CONFIDENCE: &str = "confiança baixa";
pub const NO_DB: &str = "sem acesso ao banco para validar";

/// O veredito do modelo só propõe: quem aprova é esta função.
pub fn may_approve(f: &Facts) -> Result<(), String> {
    let r = f.report;
    if let Some(c) = r
        .claims
        .iter()
        .find(|c| c.critical && c.status == "unverified" && c.no_access)
    {
        return Err(format!("{NO_DB}: {}", c.claim));
    }
    if r.verdict != "approve" {
        return Err(if r.summary.is_empty() {
            "a IA não chegou num veredito".into()
        } else {
            r.summary.clone()
        });
    }
    if r.findings
        .iter()
        .any(|x| matches!(x.severity.as_str(), "blocker" | "major"))
        || !bar(r).is_empty()
    {
        return Err("tem achado para o autor resolver".into());
    }
    if let Some(c) = r.claims.iter().find(|c| c.status == "refuted") {
        return Err(format!("afirmação desmentida: {}", c.claim));
    }
    if let Some(c) = r
        .claims
        .iter()
        .find(|c| c.critical && c.status != "confirmed")
    {
        return Err(format!("afirmação crítica não confirmada: {}", c.claim));
    }
    if r.checks.is_empty() || r.checks.iter().any(|c| c.status != "pass") {
        return Err("nem todos os checks passaram".into());
    }
    if f.draft {
        return Err("MR em draft".into());
    }
    if !f.ci_ok {
        return Err("pipeline não está verde".into());
    }
    if f.head_sha != f.reviewed_sha {
        return Err("o MR recebeu commit depois da revisão".into());
    }
    if f.i_approved {
        return Err("você já aprovou".into());
    }
    if f.prev_approved_sha == Some(f.reviewed_sha) {
        return Err("você desaprovou esta versão".into());
    }
    if let Some(p) = f
        .cfg
        .never_approve
        .iter()
        .find(|p| f.path.starts_with(p.as_str()))
    {
        return Err(format!("repo em {p}: nunca aprova sozinha"));
    }
    if !f.following.iter().any(|u| u == f.author) {
        return Err(format!("você não segue @{}", f.author));
    }
    // por último: só barra quando todo o resto já passou
    if f.threads_open {
        return Err(THREADS.into());
    }
    Ok(())
}

pub const THREADS: &str = "esperando resolverem as threads abertas";
const THREADS_NOTE: &str = "note: tem threads abertas ou revisão pendente neste MR. Do meu lado está ok; assim que resolverem, eu aprovo.";

/// Duo ainda revisando, ou alguém pediu mudança: as threads dele chegam segundos depois da aprovação.
fn reviewers_pending(reviewers: &Value, me: &str) -> bool {
    reviewers.as_array().is_some_and(|v| {
        v.iter().any(|r| {
            let who = r["user"]["username"].as_str().unwrap_or_default();
            who != me
                && match r["state"].as_str().unwrap_or_default() {
                    "requested_changes" => true,
                    "unreviewed" | "review_started" => who == "GitLabDuo",
                    _ => false,
                }
        })
    })
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Approve,
    /// aprovaria, mas há threads abertas: pede no MR para resolver
    Resolve,
    Comment(Vec<Finding>, String),
    Human(String),
}

pub fn decide(f: &Facts) -> Action {
    let why = match may_approve(f) {
        Ok(()) => return Action::Approve,
        Err(w) if w == THREADS => return Action::Resolve,
        Err(w) => w,
    };
    if f.cfg.auto_comment {
        let c = bar(f.report);
        if !c.is_empty() {
            return Action::Comment(c, why);
        }
    }
    Action::Human(why)
}

/// Os achados que passam na barra de comentário (seção 6 da skill).
fn bar(r: &Report) -> Vec<Finding> {
    r.findings
        .iter()
        .filter(|x| x.post && !x.outside && x.line.is_some())
        .filter(|x| x.category != "desc")
        .filter(|x| matches!(x.severity.as_str(), "blocker" | "major" | "minor"))
        .filter(|x| !(x.severity == "minor" && x.body.trim_start().starts_with("question:")))
        .cloned()
        .collect()
}

/// Publica os achados como uma review só; devolve quantos saíram e o erro, se houve.
fn post(
    r: &Row,
    sha: &str,
    opened: &Result<mrs::Opened, String>,
    f: &[Finding],
) -> (usize, Result<(), String>) {
    let mut drafts: Vec<mrs::Draft> = f
        .iter()
        .enumerate()
        .map(|(i, x)| mrs::Draft {
            id: i,
            file: x.file.clone(),
            line: x.line,
            old: None,
            body: x.body.clone(),
            by: "Claude".into(),
            sev: None,
            label: None,
            head: sha.to_string(),
            gitlab_id: None,
            error: None,
            general: false,
            reply_to: None,
        })
        .collect();
    let res = opened
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|o| mrs::publish(&r.path, r.iid, o, &mut drafts));
    (drafts.iter().filter(|d| d.gitlab_id.is_some()).count(), res)
}

fn posted_why(n: usize, res: &Result<(), String>, why: &str) -> String {
    match res {
        Ok(()) => format!(
            "{n} comentário{} publicado{} · {why}",
            if n == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" }
        ),
        Err(err) => format!("comentários não saíram ({err}) · {why}"),
    }
}

/// MRs revisados antes de a IA comentar no "revise você": publica do relatório salvo, sem rever.
fn backfill(st: &mut State, rows: &[Row]) {
    let me = mrs::me().unwrap_or_default();
    let me = me.as_str();
    for r in rows {
        let Some(e) = st.mrs.get_mut(&r.key()) else {
            continue;
        };
        if e.commented || e.status != "done" || e.sha != r.sha {
            continue;
        }
        e.commented = true;
        let Some(rep) = &e.report else { continue };
        let f = bar(rep);
        if f.is_empty() || e.posted > 0 || e.approved_sha.as_deref() == Some(e.sha.as_str()) {
            continue;
        }
        let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
        let notes = mrs::read(&format!("{base}/notes?per_page=100"), true).unwrap_or_default();
        let mine = |n: &Value| n["system"] != true && n["author"]["username"].as_str() == Some(me);
        if me.is_empty() || notes.as_array().is_none_or(|v| v.iter().any(mine)) {
            continue;
        }
        let opened = mrs::open(&r.path, r.iid);
        let head = opened.as_ref().map_or("", |o| {
            o.detail["diff_refs"]["head_sha"]
                .as_str()
                .unwrap_or_default()
        });
        if head != e.sha {
            continue;
        }
        let (n, res) = post(r, &e.sha, &opened, &f);
        e.posted = n;
        e.why = posted_why(n, &res, &e.why);
    }
}

fn gate(
    r: &Row,
    rep: &Report,
    opened: &Result<mrs::Opened, String>,
    prev_approved_sha: Option<&str>,
    following: &[String],
    cfg: &Config,
    stale_mine: bool,
) -> Action {
    let d = opened.as_ref().map(|o| &o.detail);
    decide(&Facts {
        report: rep,
        path: &r.path,
        author: r.who.trim_start_matches('@'),
        reviewed_sha: &r.sha,
        head_sha: d.map_or("", |d| {
            d["diff_refs"]["head_sha"].as_str().unwrap_or_default()
        }),
        draft: d.map_or(true, |d| d["draft"] == true),
        ci_ok: d.is_ok_and(|d| mrs::ci_of(d) == crate::mr::Status::Ok),
        i_approved: !stale_mine
            && opened
                .as_ref()
                .is_ok_and(|o| o.approvals["user_has_approved"] == true),
        prev_approved_sha,
        following,
        cfg,
        threads_open: d.is_ok_and(|d| d["blocking_discussions_resolved"] == false)
            || mrs::read(
                &format!(
                    "projects/{}/merge_requests/{}/reviewers",
                    mrs::enc(&r.path),
                    r.iid
                ),
                false,
            )
            .map_or(true, |v| {
                reviewers_pending(&v, &mrs::me().unwrap_or_default())
            }),
    })
}

fn approve(r: &Row, e: &mut Entry, summary: &str) -> Option<String> {
    match mrs::approve(&r.path, r.iid, &r.sha) {
        Ok(()) => {
            e.approved_sha = Some(r.sha.clone());
            e.wait_threads = false;
            e.why = summary.to_string();
            None
        }
        Err(err) => {
            e.why = format!("não consegui aprovar: {err}");
            Some("não consegui aprovar".to_string())
        }
    }
}

/// MRs que esperavam resolverem as threads: quando resolvem (mesma sha), passa no gate de novo e aprova.
fn recheck(st: &mut State, rows: &[Row], cfg: &Config) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let following = st.following.clone();
    for r in rows {
        let Some(e) = st.mrs.get_mut(&r.key()) else {
            continue;
        };
        let legacy = e.status == "done" && e.why.starts_with(LOW_CONFIDENCE);
        if !(e.wait_threads || legacy) || e.sha != r.sha {
            continue;
        }
        let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
        if e.wait_threads
            && mrs::read(&base, false).map_or(true, |d| d["blocking_discussions_resolved"] == false)
        {
            continue;
        }
        let Some(rep) = e.report.clone() else {
            continue;
        };
        let opened = mrs::open(&r.path, r.iid);
        match gate(r, &rep, &opened, None, &following, cfg, false) {
            Action::Approve => {
                if let Some(n) = approve(r, e, &rep.summary) {
                    out.push((r.key(), format!("{} !{} · {n}", r.proj(), r.iid)));
                }
            }
            Action::Resolve if legacy => {
                ask_threads(r, e, &rep.summary);
                out.push((
                    r.key(),
                    format!("{} !{} · pedi para resolverem as threads", r.proj(), r.iid),
                ));
            }
            Action::Resolve => {}
            Action::Human(why) | Action::Comment(_, why) if legacy => e.why = why,
            _ => {
                e.wait_threads = false;
                e.why = "o MR mudou enquanto esperava as threads".into();
                out.push((r.key(), format!("{} !{} · revise você", r.proj(), r.iid)));
            }
        }
    }
    out
}

fn ask_threads(r: &Row, e: &mut Entry, summary: &str) {
    // nota comum, não draft: draft publicado vira thread resolvível e segura a própria aprovação
    let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
    let res = mrs::write(
        "POST",
        &format!("{base}/notes"),
        &json!({"body": THREADS_NOTE}),
    );
    e.wait_threads = true;
    e.why = match res {
        Ok(_) => format!("{THREADS} · pedi no MR · {summary}"),
        Err(err) => format!("{THREADS} · o pedido não saiu ({err}) · {summary}"),
    };
}

fn following() -> Result<Vec<String>, String> {
    let id = mrs::read("user", false)?["id"].as_u64().ok_or("sem id")?;
    let v = mrs::read(&format!("users/{id}/following?per_page=100"), true)?;
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u["username"].as_str().map(String::from))
        .collect())
}

/// "Pular": some da aba IA até o MR receber commit novo.
pub fn ignore(key: &str, sha: &str) {
    let mut st = State::load();
    set(&mut st, key, sha, "ignored", "pulado por você");
    st.save();
}

const FAILED: &str = "revisão falhou: ";

fn set(st: &mut State, key: &str, sha: &str, status: &str, why: &str) {
    let e = st.mrs.entry(key.to_string()).or_default();
    if e.sha != sha {
        *e = Entry {
            approved_sha: e.approved_sha.take(),
            last: e.last.take(),
            ..Default::default()
        };
    }
    e.sha = sha.into();
    e.status = status.into();
    e.why = why.into();
}

/// Atualiza o estado de todos e escolhe o próximo MR a revisar (já salvo como `run`).
/// `force` roda mesmo com a fila pausada (o botão "Revisar agora"); `only` revisa só esse MR,
/// mesmo já revisado, em draft ou com CI vermelho.
pub type Notice = (String, String);

pub fn next(rows: &[Row], force: bool, only: Option<&str>) -> (Option<(Row, Value)>, Vec<Notice>) {
    let cfg = Config::load();
    if !cfg.enabled && !force {
        return (None, Vec::new());
    }
    let mut st = State::load();
    let today = crate::vault::today();
    if st.day != today {
        st.day = today;
        st.spent = 0.;
    }
    let now = crate::news::now();
    if now.saturating_sub(st.following_at) > 3600
        && let Ok(f) = following()
    {
        st.following = f;
        st.following_at = now;
    }
    if cfg.auto_comment && only.is_none() {
        backfill(&mut st, rows);
    }
    let notices = if only.is_none() {
        recheck(&mut st, rows, &cfg)
    } else {
        Vec::new()
    };
    let mut pick = None;
    for r in rows.iter().filter(|r| !r.sha.is_empty()) {
        let key = r.key();
        let forced = only == Some(key.as_str());
        if only.is_some() && !forced {
            continue;
        }
        if !forced
            && st.mrs.get(&key).is_some_and(|e| {
                e.sha == r.sha
                    && (e.status == "done" && !desc_redo(e, &r.description)
                        || e.status == "ignored"
                        || e.why.starts_with(FAILED) && now.saturating_sub(e.at) < 3600)
            })
        {
            continue;
        }
        if !forced && cfg.out_of_scope(&r.who, &r.path) {
            set(
                &mut st,
                &key,
                &r.sha,
                "ignored",
                "autor fora do escopo da revisão automática",
            );
            continue;
        }
        let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
        let Ok(detail) = mrs::read(&base, false) else {
            continue;
        };
        let (status, why) = if forced {
            pick = Some((r.clone(), detail));
            ("run", "revisando")
        } else if detail["draft"] == true {
            ("skip", "MR em draft")
        } else {
            match mrs::ci_of(&detail) {
                crate::mr::Status::Fail => ("skip", "pipeline falhou"),
                crate::mr::Status::Running => ("queue", "esperando o CI ficar verde"),
                _ if st.spent >= cfg.daily_budget => ("queue", "teto do dia atingido"),
                _ if pick.is_some() => ("queue", "na fila"),
                _ => {
                    pick = Some((r.clone(), detail));
                    ("run", "revisando")
                }
            }
        };
        set(&mut st, &key, &r.sha, status, why);
        if status == "run" {
            st.mrs.get_mut(&key).unwrap().desc = hash(&r.description);
        }
    }
    st.save();
    (pick, notices)
}

/// Revisa o MR escolhido por `next`. Devolve (chave, texto) para notificar quando precisa de você
/// e se a revisão chegou ao fim.
/// O 👀 no MR enquanto a revisão roda: avisa o time (e as IAs dele) que alguém está revisando.
struct Eyes(String);

impl Drop for Eyes {
    fn drop(&mut self) {
        let _ = mrs::write("DELETE", &self.0, &json!({}));
    }
}

fn eyes(base: &str) -> Option<Eyes> {
    let v = mrs::write(
        "POST",
        &format!("{base}/award_emoji"),
        &json!({"name": "eyes"}),
    )
    .ok()?;
    Some(Eyes(format!("{base}/award_emoji/{}", v["id"].as_u64()?)))
}

/// Espera (até 10 min) quem pôs 👀 nos últimos 15 min terminar, para deduplicar em cima do que publicar.
fn wait_others(base: &str, me: &str) {
    for _ in 0..20 {
        let now = crate::news::now();
        let busy = mrs::read(&format!("{base}/award_emoji"), false)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .any(|a| {
                a["name"] == "eyes"
                    && a["user"]["username"] != me
                    && a["created_at"]
                        .as_str()
                        .and_then(crate::news::epoch)
                        .is_some_and(|t| now.saturating_sub(t) < 900)
            });
        if !busy {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}

/// Quem já comentou no mesmo arquivo a até 10 linhas do achado.
fn dup(f: &Finding, discussions: &Value) -> Option<String> {
    let line = f.line? as i64;
    discussions
        .as_array()?
        .iter()
        .flat_map(|d| d["notes"].as_array().into_iter().flatten())
        .find(|n| {
            n["position"]["new_path"].as_str() == Some(f.file.as_str())
                && n["position"]["new_line"]
                    .as_i64()
                    .is_some_and(|l| (l - line).abs() <= 10)
        })
        .map(|n| format!("@{}", n["author"]["username"].as_str().unwrap_or_default()))
}

fn stale_approval(ai_sha: Option<&str>, sha: &str, approved: bool) -> bool {
    approved && ai_sha.is_some_and(|s| s != sha)
}

/// Commit novo depois de uma revisão que aprovou ou pediu mudanças: revisa só o delta.
fn since_of(last: Option<&(String, String)>, sha: &str) -> Option<String> {
    last.filter(|(s, v)| s != sha && matches!(v.as_str(), "approve" | "changes"))
        .map(|(s, _)| s.clone())
}

/// Threads que eu abri e ninguém resolveu.
fn mine_open(discussions: &Value, me: &str) -> bool {
    discussions.as_array().is_some_and(|ds| {
        ds.iter().any(|d| {
            let n = &d["notes"][0];
            n["resolvable"] == true && n["resolved"] != true && n["author"]["username"] == me
        })
    })
}

pub fn run(r: Row, detail: Value, full: bool) -> (Option<(String, String)>, bool) {
    let cfg = Config::load();
    let now = crate::news::now();
    let st = State::load();
    let key = r.key();
    let prev = st.mrs.get(&key).cloned().unwrap_or_default();
    let since = if full {
        None
    } else {
        since_of(prev.last.as_ref(), &r.sha)
    };
    let from_changes = since.is_some() && prev.last.as_ref().is_some_and(|l| l.1 == "changes");
    let base = format!("projects/{}/merge_requests/{}", mrs::enc(&r.path), r.iid);
    let notes = mrs::read(&format!("{base}/notes?per_page=100"), true).unwrap_or_default();
    let _eyes = eyes(&base);
    let out = std::sync::Mutex::new(Err("o Claude parou sem devolver o relatório".to_string()));
    mrs::review(
        &r.path,
        r.iid,
        &r.title,
        &r.target,
        detail["description"].as_str().unwrap_or_default(),
        &notes,
        since,
        |m| match m {
            mrs::Run::Done(rep, c) => *out.lock().unwrap() = Ok((rep, c)),
            mrs::Run::Failed(e) => *out.lock().unwrap() = Err(e),
            _ => {}
        },
    );
    let out = out.into_inner().unwrap();
    if out.is_ok() {
        wait_others(&base, &mrs::me().unwrap_or_default());
    }
    let mut st = State::load();
    let (mut rep, cost) = match out {
        Ok(x) => x,
        Err(e) => {
            set(&mut st, &key, &r.sha, "skip", &format!("{FAILED}{e}"));
            if let Some(e) = st.mrs.get_mut(&key) {
                e.at = now;
            }
            st.save();
            return (None, false);
        }
    };
    st.spent += cost;
    let opened = mrs::open(&r.path, r.iid);
    let raw: Vec<(String, String)> = opened
        .as_ref()
        .map(|o| o.raw.iter().map(|x| (x.0.clone(), x.2.clone())).collect())
        .unwrap_or_default();
    mrs::mark_outside(&mut rep.findings, &raw);
    // aprovação da IA numa sha antiga continua valendo no GitLab: só se mantém se a nova revisão aprovaria
    let stale = stale_approval(
        prev.approved_sha.as_deref(),
        &r.sha,
        opened
            .as_ref()
            .is_ok_and(|o| o.approvals["user_has_approved"] == true),
    );
    let action = gate(
        &r,
        &rep,
        &opened,
        prev.approved_sha.as_deref(),
        &st.following,
        &cfg,
        stale,
    );
    // o delta passou, mas a revisão anterior pediu mudanças: só aprova com os meus comentários resolvidos
    let action = if action == Action::Approve
        && from_changes
        && mine_open(
            &mrs::read(&format!("{base}/discussions?per_page=100"), true).unwrap_or_default(),
            &mrs::me().unwrap_or_default(),
        ) {
        Action::Human(
            "o que mudou está ok, mas os meus comentários anteriores seguem abertos".into(),
        )
    } else {
        action
    };
    set(&mut st, &key, &r.sha, "done", "");
    let e = st.mrs.get_mut(&key).unwrap();
    e.last = Some((r.sha.clone(), rep.verdict.clone()));
    let revoked = if stale && action != Action::Approve {
        let res = mrs::write("POST", &format!("{base}/unapprove"), &json!({}));
        if res.is_ok() {
            e.approved_sha = None;
        }
        Some(res)
    } else {
        None
    };
    let notice = match action {
        Action::Approve if stale => {
            e.approved_sha = Some(r.sha.clone());
            e.wait_threads = false;
            e.why = rep.summary.clone();
            None
        }
        Action::Approve => approve(&r, e, &rep.summary),
        Action::Resolve => {
            ask_threads(&r, e, &rep.summary);
            Some("pronto para aprovar, pedi para resolverem as threads".into())
        }
        Action::Comment(f, why) => {
            let seen =
                mrs::read(&format!("{base}/discussions?per_page=100"), true).unwrap_or_default();
            let mut by: Vec<String> = f.iter().filter_map(|x| dup(x, &seen)).collect();
            by.sort();
            by.dedup();
            let why = if by.is_empty() {
                why
            } else {
                format!("já levantado por {} · {why}", by.join(", "))
            };
            let f: Vec<Finding> = f.into_iter().filter(|x| dup(x, &seen).is_none()).collect();
            if f.is_empty() {
                e.why = why;
                Some("revise você · o que achei já foi comentado".into())
            } else {
                let (n, res) = post(&r, &r.sha, &opened, &f);
                e.posted = n;
                e.why = posted_why(n, &res, &why);
                let head = if rep.verdict == "changes" {
                    "pediu mudanças"
                } else {
                    "revise você"
                };
                Some(match &res {
                    Ok(()) => format!("{head} · {}", e.why.split(" · ").next().unwrap_or_default()),
                    Err(_) => format!("{head} · comentários não saíram"),
                })
            }
        }
        Action::Human(why) => {
            let short = if why.starts_with(NO_DB) {
                format!("{NO_DB} · rode de novo quando tiver acesso")
            } else if why.chars().count() <= 60 {
                format!("revise você · {why}")
            } else {
                "revise você".into()
            };
            e.why = why;
            Some(short)
        }
    };
    let notice = match revoked {
        Some(Ok(_)) => Some(format!(
            "tirei minha aprovação · {}",
            notice.unwrap_or_default()
        )),
        Some(Err(err)) => {
            e.why = format!("não consegui tirar a aprovação ({err}) · {}", e.why);
            Some("não consegui tirar a aprovação".into())
        }
        None => notice,
    };
    e.report = Some(rep);
    e.commented = true;
    e.cost = cost;
    e.at = now;
    st.save();
    (
        notice.map(|n| (key, format!("{} !{} · {n}", r.proj(), r.iid))),
        true,
    )
}

#[cfg(test)]
mod gate_tests {
    use super::*;
    use crate::mrs::Check;

    fn ok_report() -> Report {
        Report {
            verdict: "approve".into(),
            confidence: 0.9,
            checks: ["correct", "sec"]
                .iter()
                .map(|d| Check {
                    dimension: d.to_string(),
                    status: "pass".into(),
                    note: String::new(),
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn autor_fora_do_escopo() {
        let cfg = Config {
            author_only_in: [("bot".to_string(), vec!["g/a/".to_string()])].into(),
            ..Config::default()
        };
        assert!(cfg.out_of_scope("@bot", "g/b/x"));
        assert!(!cfg.out_of_scope("@bot", "g/a/x"));
        assert!(!cfg.out_of_scope("@zé", "g/b/x"));
    }

    #[test]
    fn achado_ja_comentado() {
        let f = Finding {
            file: "a.ts".into(),
            line: Some(50),
            ..Default::default()
        };
        let at = |path: &str, line: u32| {
            json!([{"notes": [{"author": {"username": "zé"},
                "position": {"new_path": path, "new_line": line}}]}])
        };
        assert_eq!(dup(&f, &at("a.ts", 50)).as_deref(), Some("@zé"));
        assert_eq!(dup(&f, &at("a.ts", 60)).as_deref(), Some("@zé"));
        assert!(dup(&f, &at("a.ts", 61)).is_none());
        assert!(dup(&f, &at("b.ts", 50)).is_none());
        assert!(
            dup(
                &f,
                &json!([{"notes": [{"author": {"username": "zé"}, "position": null}]}])
            )
            .is_none()
        );
    }

    #[test]
    fn revisao_incremental() {
        let l = |v: &str| Some(("s1".to_string(), v.to_string()));
        assert_eq!(since_of(l("approve").as_ref(), "s2").as_deref(), Some("s1"));
        assert_eq!(since_of(l("changes").as_ref(), "s2").as_deref(), Some("s1"));
        assert!(since_of(l("needs_human").as_ref(), "s2").is_none());
        assert!(since_of(l("approve").as_ref(), "s1").is_none());
        assert!(since_of(None, "s2").is_none());
        let d = |by: &str, resolved: bool| json!([{"notes": [{"resolvable": true, "resolved": resolved, "author": {"username": by}}]}]);
        assert!(mine_open(&d("eu", false), "eu"));
        assert!(!mine_open(&d("eu", true), "eu"));
        assert!(!mine_open(&d("zé", false), "eu"));
    }

    #[test]
    fn aprovacao_da_ia_em_sha_antiga() {
        assert!(stale_approval(Some("s1"), "s2", true));
        assert!(!stale_approval(Some("s2"), "s2", true));
        assert!(!stale_approval(None, "s2", true));
        assert!(!stale_approval(Some("s1"), "s2", false));
    }

    #[test]
    fn gate_de_aprovacao() {
        let cfg = Config::default();
        let fol = vec!["ana".to_string()];
        let rep = ok_report();
        let base = || Facts {
            report: &rep,
            path: "ctbz/experts/bots-api",
            author: "ana",
            reviewed_sha: "s1",
            head_sha: "s1",
            draft: false,
            ci_ok: true,
            i_approved: false,
            prev_approved_sha: None,
            following: &fol,
            cfg: &cfg,
            threads_open: false,
        };
        assert_eq!(decide(&base()), Action::Approve);
        let open = Facts {
            threads_open: true,
            ..base()
        };
        assert_eq!(decide(&open), Action::Resolve);
        let mut e = Entry {
            sha: "s1".into(),
            desc: hash("antes"),
            report: Some(Report {
                checks: vec![Check {
                    dimension: "desc".into(),
                    status: "fail".into(),
                    note: String::new(),
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!desc_redo(&e, "antes"));
        assert!(desc_redo(&e, "depois"));
        e.approved_sha = Some("s1".into());
        assert!(!desc_redo(&e, "depois"));
        let rev = |who: &str, st: &str| json!([{"user": {"username": who}, "state": st}]);
        assert!(reviewers_pending(&rev("GitLabDuo", "unreviewed"), "eu"));
        assert!(reviewers_pending(&rev("GitLabDuo", "review_started"), "eu"));
        assert!(reviewers_pending(&rev("ana", "requested_changes"), "eu"));
        assert!(!reviewers_pending(&rev("ana", "unreviewed"), "eu"));
        assert!(!reviewers_pending(&rev("GitLabDuo", "reviewed"), "eu"));
        assert!(!reviewers_pending(&rev("eu", "requested_changes"), "eu"));
        assert!(
            may_approve(&Facts {
                author: "zé",
                ..open
            })
            .unwrap_err()
            .contains("não segue")
        );
        let no = |f: Facts| may_approve(&f).unwrap_err();
        assert!(
            no(Facts {
                author: "zé",
                ..base()
            })
            .contains("não segue")
        );
        assert!(
            no(Facts {
                path: "ctbz/devops/infra",
                ..base()
            })
            .contains("ctbz/devops/")
        );
        assert!(
            no(Facts {
                head_sha: "s2",
                ..base()
            })
            .contains("commit")
        );
        assert!(
            no(Facts {
                draft: true,
                ..base()
            })
            .contains("draft")
        );
        assert!(
            no(Facts {
                ci_ok: false,
                ..base()
            })
            .contains("pipeline")
        );
        assert!(
            no(Facts {
                i_approved: true,
                ..base()
            })
            .contains("já aprovou")
        );
        assert!(
            no(Facts {
                prev_approved_sha: Some("s1"),
                ..base()
            })
            .contains("desaprovou")
        );
        let low = Report {
            confidence: 0.5,
            ..ok_report()
        };
        assert_eq!(
            decide(&Facts {
                report: &low,
                ..base()
            }),
            Action::Approve
        );
        let claim = |status: &str, critical, no_access| Report {
            claims: vec![mrs::Claim {
                claim: "x".into(),
                status: status.into(),
                critical,
                no_access,
                ..Default::default()
            }],
            ..ok_report()
        };
        let gate = |r: &Report| {
            may_approve(&Facts {
                report: r,
                ..base()
            })
        };
        assert_eq!(gate(&claim("unverified", false, true)), Ok(()));
        assert!(
            gate(&claim("unverified", true, false))
                .unwrap_err()
                .contains("crítica")
        );
        assert!(
            gate(&claim("unverified", true, true))
                .unwrap_err()
                .starts_with(NO_DB)
        );
        assert!(
            gate(&claim("refuted", false, false))
                .unwrap_err()
                .contains("desmentida")
        );
        let no_db = Report {
            verdict: "needs_human".into(),
            ..claim("unverified", true, true)
        };
        assert!(gate(&no_db).unwrap_err().starts_with(NO_DB));
        let unk = Report {
            checks: vec![Check {
                status: "unknown".into(),
                ..Default::default()
            }],
            ..ok_report()
        };
        assert!(
            no(Facts {
                report: &unk,
                ..base()
            })
            .contains("checks")
        );
        let human = Report {
            verdict: "needs_human".into(),
            summary: "dúvida".into(),
            ..ok_report()
        };
        assert_eq!(
            decide(&Facts {
                report: &human,
                ..base()
            }),
            Action::Human("dúvida".into())
        );
    }

    #[test]
    fn comenta_quem_voce_nao_segue() {
        let cfg = Config::default();
        let f = |sev: &str, cat: &str, post: bool, line| Finding {
            file: "a".into(),
            line,
            severity: sev.into(),
            category: cat.into(),
            post,
            ..Default::default()
        };
        let rep = Report {
            verdict: "changes".into(),
            findings: vec![
                f("major", "correct", true, Some(1)),
                f("minor", "read", true, Some(2)),
                f("minor", "sec", true, Some(3)),
                f("major", "perf", false, Some(4)),
                f("blocker", "sec", true, None),
                f("minor", "correct", false, Some(5)),
            ],
            ..ok_report()
        };
        let facts = Facts {
            report: &rep,
            path: "g/p",
            author: "zé",
            reviewed_sha: "s",
            head_sha: "s",
            draft: false,
            ci_ok: true,
            i_approved: false,
            prev_approved_sha: None,
            following: &[],
            cfg: &cfg,
            threads_open: false,
        };
        let Action::Comment(c, _) = decide(&facts) else {
            panic!()
        };
        assert_eq!(
            c.iter().map(|x| x.line).collect::<Vec<_>>(),
            [Some(1), Some(2), Some(3)]
        );
        let q = |sev: &str, body: &str| Finding {
            body: body.into(),
            ..f(sev, "tests", true, Some(9))
        };
        let asks = Report {
            findings: vec![
                q("minor", "question: vai validar em homologação?"),
                q("minor", "issue: soma errada"),
                q("major", "question: isso perde dado?"),
            ],
            ..rep.clone()
        };
        assert_eq!(
            bar(&asks)
                .iter()
                .map(|x| x.body.as_str())
                .collect::<Vec<_>>(),
            ["issue: soma errada", "question: isso perde dado?"]
        );
        let unsure = Report {
            verdict: "needs_human".into(),
            ..rep.clone()
        };
        assert!(matches!(
            decide(&Facts {
                report: &unsure,
                ..facts
            }),
            Action::Comment(..)
        ));
        let small = Report {
            verdict: "approve".into(),
            findings: vec![
                f("minor", "correct", false, Some(5)),
                f("minor", "desc", true, Some(6)),
                f("nit", "read", true, Some(7)),
            ],
            ..ok_report()
        };
        assert!(bar(&small).is_empty());
        let mine = ["zé".to_string()];
        assert_eq!(
            decide(&Facts {
                report: &small,
                following: &mine,
                ..facts
            }),
            Action::Approve
        );
        let quiet = Config {
            auto_comment: false,
            ..Config::default()
        };
        assert!(matches!(
            decide(&Facts {
                cfg: &quiet,
                ..facts
            }),
            Action::Human(_)
        ));
    }

    #[test]
    fn pill_da_aba() {
        let e = |status: &str, verdict: &str, appr: Option<&str>| Entry {
            sha: "s".into(),
            status: status.into(),
            report: Some(Report {
                verdict: verdict.into(),
                ..Default::default()
            }),
            approved_sha: appr.map(String::from),
            posted: 2,
            ..Default::default()
        };
        assert_eq!(e("done", "approve", Some("s")).pill().1, "aprovado pela IA");
        assert_eq!(e("done", "needs_human", None).pill().1, "comentou · 2");
        let quiet = Entry {
            posted: 0,
            ..e("done", "approve", Some("old"))
        };
        assert_eq!(quiet.pill().1, "revise você");
        assert_eq!(e("done", "changes", None).pill().1, "pediu mudanças · 2");
        assert_eq!(e("queue", "", None).pill().1, "na fila");
    }

    #[test]
    fn entrada_zera_com_sha_nova_mas_guarda_o_approve() {
        let mut st = State::default();
        set(&mut st, "k", "s1", "done", "ok");
        st.mrs.get_mut("k").unwrap().approved_sha = Some("s1".into());
        st.mrs.get_mut("k").unwrap().posted = 2;
        set(&mut st, "k", "s2", "queue", "na fila");
        let e = &st.mrs["k"];
        assert_eq!(
            (e.posted, e.approved_sha.as_deref(), e.status.as_str()),
            (0, Some("s1"), "queue")
        );
        let round: State = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(round.mrs["k"].sha, "s2");
    }
}
