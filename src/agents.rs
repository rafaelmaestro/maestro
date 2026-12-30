//! O motor dos agentes do Maestro: cada tipo cuida das suas instâncias até o objetivo, num `claude -p` isolado.

use std::{
    collections::{BTreeMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Isolation {
    #[default]
    Restricted,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputKind {
    #[default]
    Block,
    Schema,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentDef {
    pub name: String,
    pub title: String,
    pub role: String,
    pub color: String,
    pub isolation: Isolation,
    pub tools: Vec<String>,
    pub allow: Vec<String>,
    pub allow_by_file: BTreeMap<String, Vec<String>>,
    pub deny: Vec<String>,
    pub add_dirs: Vec<String>,
    pub mcp: Vec<String>,
    pub mcp_strict: bool,
    pub hooks: Value,
    pub output: OutputKind,
    pub schema: Option<Value>,
    pub system: Vec<String>,
    pub budget_usd: f64,
    pub max_failures: u32,
}

impl Default for AgentDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            title: String::new(),
            role: String::new(),
            color: String::new(),
            isolation: Isolation::Restricted,
            tools: vec![],
            allow: vec![],
            allow_by_file: BTreeMap::new(),
            deny: vec![],
            add_dirs: vec![],
            mcp: vec![],
            mcp_strict: true,
            hooks: Value::Null,
            output: OutputKind::Block,
            schema: None,
            system: vec![],
            budget_usd: 2.0,
            max_failures: 3,
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn expand(p: &str) -> PathBuf {
    if let Some(r) = p.strip_prefix("~/") {
        return home().join(r);
    }
    if p == "$REPOS" {
        return crate::mrs::repos_root();
    }
    PathBuf::from(p)
}

impl AgentDef {
    /// O `agent.json` e o `prompt.md` embutidos, ou os de `~/.config/maestro/agents/<nome>/` quando existem e são válidos.
    pub fn load(embedded: &str, prompt: &str) -> (AgentDef, String) {
        let base: AgentDef = serde_json::from_str(embedded).unwrap_or_default();
        let dir = std::env::var_os("MAESTRO_AGENTS_CONFIG")
            .map_or_else(|| home().join(".config/maestro/agents"), PathBuf::from)
            .join(&base.name);
        let def = std::fs::read_to_string(dir.join("agent.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(base);
        let prompt = std::fs::read_to_string(dir.join("prompt.md"))
            .ok()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(|| prompt.to_string());
        (def, prompt)
    }

    /// O `--settings` da execução: permissões do tipo, as do tipo de repo da pasta e os hooks.
    pub fn settings(&self, dir: &Path) -> Value {
        let mut allow = self.allow.clone();
        for (file, rules) in &self.allow_by_file {
            if dir.join(file).exists() {
                allow.extend(rules.iter().cloned());
            }
        }
        let mut s = json!({
            "permissions": { "allow": allow, "deny": self.deny },
            "includeCoAuthoredBy": false,
            "attribution": { "commit": "", "pr": "" },
        });
        if !self.hooks.is_null() {
            s["hooks"] = self.hooks.clone();
        }
        s
    }

    /// Só os servidores de `mcp` que o usuário tem no `~/.claude.json`; os ausentes voltam para o histórico.
    pub fn mcp_config(&self, user: &Value) -> (Value, Vec<String>) {
        let mut servers = serde_json::Map::new();
        let mut missing = vec![];
        for name in &self.mcp {
            match user["mcpServers"].get(name) {
                Some(v) => {
                    servers.insert(name.clone(), v.clone());
                }
                None => missing.push(name.clone()),
            }
        }
        (json!({ "mcpServers": servers }), missing)
    }

    /// O comando inteiro sai do tipo: nada específico de um agente fica no motor.
    pub fn command(&self, settings: &Path, mcp: &Path, session: Option<&str>) -> Vec<String> {
        let mut a: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose"]
            .map(String::from)
            .to_vec();
        match self.isolation {
            Isolation::Restricted => a.push("--restricted".into()),
            Isolation::User => a.extend(["--setting-sources".into(), "user".into()]),
        }
        a.extend(["--tools".into(), self.tools.join(",")]);
        a.extend(["--settings".into(), settings.display().to_string()]);
        if self.mcp_strict {
            a.extend([
                "--strict-mcp-config".into(),
                "--mcp-config".into(),
                mcp.display().to_string(),
            ]);
        }
        for d in &self.add_dirs {
            a.extend(["--add-dir".into(), expand(d).display().to_string()]);
        }
        if let (OutputKind::Schema, Some(s)) = (self.output, &self.schema) {
            a.extend(["--json-schema".into(), s.to_string()]);
        }
        if !self.system.is_empty() {
            a.extend(["--append-system-prompt".into(), self.system.join("\n\n")]);
        }
        a.extend([
            "--permission-mode".into(),
            "dontAsk".into(),
            "--max-budget-usd".into(),
            format!("{:.2}", self.budget_usd),
        ]);
        if let Some(s) = session {
            a.extend(["--resume".into(), s.into()]);
        }
        a
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    Agent,
    Others,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Ok,
    Bad,
    Wait,
}

/// Um item do objetivo. O `id` distingue uma falha da outra (`pipeline:<job>`, `thread:<id>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub owner: Owner,
    pub status: Status,
}

impl Item {
    pub fn open_for_agent(&self) -> bool {
        self.owner == Owner::Agent && self.status != Status::Ok
    }

    fn category(&self) -> &str {
        category(&self.id)
    }
}

fn category(id: &str) -> &str {
    id.split_once(':').map_or(id, |(c, _)| c)
}

pub fn should_run(items: &[Item], answer: Option<&str>) -> bool {
    answer.is_some() || items.iter().any(Item::open_for_agent)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub key: String,
    pub repo: String,
    pub reference: String,
    pub title: String,
    pub branch: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Reply {
    pub thread: String,
    pub body: String,
}

/// O que a execução pede ao Maestro no bloco ```` ```maestro ````.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Output {
    pub replies: Vec<Reply>,
    /// threads para resolver depois de responder
    pub resolve: Vec<String>,
    pub retry: Vec<String>,
    pub ask: Option<String>,
    /// descrição nova do MR, inteira
    pub description: Option<String>,
    #[serde(skip)]
    pub raw: Value,
}

impl Output {
    /// O último bloco ```` ```maestro ```` do texto; JSON inválido devolve o erro para o histórico.
    pub fn parse(text: &str) -> Result<Output, String> {
        let Some(start) = text.rfind("```maestro") else {
            return Ok(Output::default());
        };
        let body = &text[start + "```maestro".len()..];
        let body = body.split("```").next().unwrap_or_default().trim();
        let raw: Value = serde_json::from_str(body).map_err(|e| format!("bloco inválido: {e}"))?;
        let mut out: Output =
            serde_json::from_value(raw.clone()).map_err(|e| format!("bloco inválido: {e}"))?;
        out.ask = out.ask.filter(|a| !a.trim().is_empty());
        out.raw = raw;
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    Work,
    Ask,
    Sleep,
    Ready,
    Stuck,
}

impl Pose {
    pub fn of(i: &Inst, running: bool) -> Pose {
        if i.stuck.is_some() {
            Pose::Stuck
        } else if i.ask.is_some() || i.user_open().is_some() {
            Pose::Ask
        } else if running || (!i.paused && i.items.iter().any(Item::open_for_agent)) {
            Pose::Work
        } else if i.ready() {
            Pose::Ready
        } else {
            Pose::Sleep
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Pose::Work => "trabalhando",
            Pose::Ask => "tem uma dúvida",
            Pose::Sleep => "esperando outros",
            Pose::Ready => "pronto para o merge",
            Pose::Stuck => "travou",
        }
    }
}

pub trait Kind: Send + Sync {
    fn def(&self) -> &AgentDef;
    fn portrait(&self, pose: Pose) -> &'static [u8];
    fn template(&self) -> &str;
    fn instances(&self) -> Vec<Instance>;
    /// Bloqueia (rede): chamar fora da thread da UI. O que mudar em `memo` vale se ninguém mexeu nele no meio.
    fn items(&self, inst: &Instance, memo: &mut Value) -> Result<Vec<Item>, String>;
    fn workspace(&self, inst: &Instance) -> Result<PathBuf, String>;
    /// As variáveis do `prompt.md` além de `{{items}}` e `{{answer}}`. Roda com o estado travado: sem rede.
    fn vars(&self, inst: &Instance, memo: &Value) -> Vec<(&'static str, String)>;
    /// Executa o que a execução pediu, com as regras do tipo; devolve as linhas do histórico.
    fn publish(&self, inst: &Instance, dir: &Path, out: &Output, memo: &mut Value) -> Vec<String>;
    fn gone(&self, inst: &Instance);
    /// A palavra do estado no card e no aviso.
    fn word(&self, _i: &Inst, pose: Pose, _running: bool) -> String {
        pose.word().into()
    }
    /// Pronto vira aviso e item da Fila.
    fn ready_notifies(&self) -> bool {
        true
    }
    /// Sem isto, o tipo fica parado na volta: nem lê, nem roda, nem perde instâncias (lista ainda não lida, desligado).
    fn active(&self) -> bool {
        true
    }
    /// Lê os itens mas não roda (o "Pausar o Nitzsche").
    fn paused(&self) -> bool {
        false
    }
    /// Roda mesmo com o tipo parado ou pausado ("Revisar agora").
    fn forced(&self, _i: &Inst) -> bool {
        false
    }
    /// Depois de toda execução, deu certo ou não (limpar o que o `workspace` deixou no MR).
    fn finished(&self, _inst: &Instance) {}
    /// Botões extras do detalhe.
    fn actions(&self) -> &'static [&'static str] {
        &[]
    }
    /// Aplica um botão de `actions` na instância; devolve o texto do toast.
    fn act(&self, _name: &str, _i: &mut Inst) -> Option<String> {
        None
    }
}

pub fn render_prompt(
    kind: &dyn Kind,
    inst: &Instance,
    memo: &Value,
    items: &[Item],
    answer: Option<&str>,
) -> String {
    let list: Vec<String> = items
        .iter()
        .filter(|i| i.open_for_agent())
        .map(|i| format!("- [{}] {}: {}", i.id, i.label, i.detail))
        .collect();
    let answer = answer.map_or_else(String::new, |a| {
        format!("## Resposta do usuário à sua pergunta\n\n{a}\n")
    });
    let mut p = kind
        .template()
        .replace(
            "{{items}}",
            &if list.is_empty() {
                "Nada pendente do seu lado.".into()
            } else {
                list.join("\n")
            },
        )
        .replace("{{answer}}", &answer);
    for (k, v) in kind.vars(inst, memo) {
        p = p.replace(&format!("{{{{{k}}}}}"), &v);
    }
    p
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inst {
    pub agent: String,
    pub info: Instance,
    pub items: Vec<Item>,
    pub session: Option<String>,
    pub paused: bool,
    pub ask: Option<String>,
    pub stuck: Option<String>,
    pub answer: Option<String>,
    pub fails: BTreeMap<String, u32>,
    pub last_sent: Vec<String>,
    pub memo: Value,
    pub history: Vec<(String, String)>,
    pub cost: f64,
    pub ready_notified: bool,
    pub error: Option<String>,
    pub dir: Option<PathBuf>,
    /// teto por execução aumentado pelo usuário (no lugar do `budget_usd` do tipo)
    pub budget: Option<f64>,
}

impl Inst {
    pub fn log(&mut self, text: impl Into<String>) {
        self.history.insert(0, (hhmm(), text.into()));
        self.history.truncate(20);
    }

    pub fn ready(&self) -> bool {
        !self.items.is_empty() && self.items.iter().all(|i| i.status == Status::Ok)
    }

    pub fn needs_user(&self) -> bool {
        self.ask.is_some() || self.stuck.is_some() || self.user_open().is_some()
    }

    /// Um item que só o usuário fecha ("Revise você"): sem caixa de resposta, não segura o agente.
    pub fn user_open(&self) -> Option<&Item> {
        self.items
            .iter()
            .find(|i| i.owner == Owner::User && i.status != Status::Ok)
    }

    /// "Tentar de novo": esquece as falhas e o travamento.
    pub fn retry(&mut self) {
        self.stuck = None;
        self.fails.clear();
        self.last_sent.clear();
        self.log("você pediu para tentar de novo");
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub day: String,
    pub spent: f64,
    /// teto do dia aumentado pelo usuário (no lugar do `MAESTRO_AGENTS_DAILY`)
    pub daily_cap: Option<f64>,
    /// o gasto do dia por agente (a barra do Nitzsche)
    pub spent_by: BTreeMap<String, f64>,
    pub insts: BTreeMap<String, Inst>,
}

// teste de unidade nunca grava em ~/.local/share/maestro
fn data_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("maestro-agents-test-{}", std::process::id()));
    }
    home().join(".local/share/maestro")
}

fn state_file() -> PathBuf {
    std::env::var_os("MAESTRO_AGENTS").map_or_else(|| data_dir().join("agents.json"), PathBuf::from)
}

/// As pastas das instâncias e os arquivos gerados de cada execução.
pub fn root() -> PathBuf {
    std::env::var_os("MAESTRO_AGENTS_DIR").map_or_else(|| data_dir().join("agents"), PathBuf::from)
}

impl State {
    pub fn load() -> Self {
        std::fs::read_to_string(state_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let f = state_file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, serde_json::to_string(self).unwrap_or_default());
    }

    pub fn key(agent: &str, inst: &str) -> String {
        format!("{agent}:{inst}")
    }

    /// Instância de agente que saiu do app não tem quem a remova no `apply`.
    pub fn retain_agents(&mut self, names: &[&str]) {
        self.insts.retain(|_, i| names.contains(&i.agent.as_str()));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    NeedsUser(String),
    Ready(String),
    Gone(String),
    /// um aviso que o tipo pediu no `publish` (`memo.notify`)
    Notice(String, String),
}

/// Uma volta: instâncias e itens de cada tipo, contas de falha, prontas e sumidas. Bloqueia (rede).
/// O que cada instância viva tem agora; o resultado de `items` vem com a chave do estado.
pub type Fetched = Vec<(String, Instance, Result<Vec<Item>, String>, Value, Value)>;

/// A memória de cada instância, para ler o GitLab sem segurar o estado.
pub fn memos(st: &State) -> BTreeMap<String, Value> {
    st.insts
        .iter()
        .map(|(k, i)| (k.clone(), i.memo.clone()))
        .collect()
}

/// A parte de rede de uma volta: instâncias e itens. Bloqueia; não toca no estado.
pub fn collect(kind: &dyn Kind, memos: &BTreeMap<String, Value>) -> Fetched {
    let name = &kind.def().name;
    kind.instances()
        .into_iter()
        .map(|inst| {
            let key = State::key(name, &inst.key);
            let before = memos.get(&key).cloned().unwrap_or(Value::Null);
            let mut memo = before.clone();
            let items = kind.items(&inst, &mut memo);
            (key, inst, items, before, memo)
        })
        .collect()
}

/// Junta uma volta ao estado: contas de falha, prontas e sumidas (devolvidas para limpar fora do lock).
pub fn apply(
    kind: &dyn Kind,
    st: &mut State,
    fetched: Fetched,
    running: &HashSet<String>,
) -> (Vec<Event>, Vec<Instance>) {
    let def = kind.def();
    let mut events = vec![];
    let keys: Vec<&String> = fetched.iter().map(|(k, ..)| k).collect();
    let gone_keys: Vec<String> = st
        .insts
        .iter()
        .filter(|(k, v)| v.agent == def.name && !keys.contains(k) && !running.contains(*k))
        .map(|(k, _)| k.clone())
        .collect();
    let mut gone = vec![];
    for k in gone_keys {
        if let Some(i) = st.insts.remove(&k) {
            gone.push(i.info);
            events.push(Event::Gone(k));
        }
    }
    for (key, inst, items, before, memo) in fetched {
        let e = st.insts.entry(key.clone()).or_default();
        e.agent = def.name.clone();
        e.info = inst;
        if memo != before && e.memo == before && !running.contains(&key) {
            e.memo = memo;
        }
        let needed = e.needs_user();
        match items {
            Ok(items) => {
                e.items = items;
                e.error = None;
            }
            Err(err) => {
                e.error = Some(err);
                continue;
            }
        }
        if !running.contains(&key) {
            account(e, def.max_failures);
        }
        if !needed && e.needs_user() {
            events.push(Event::NeedsUser(key.clone()));
        }
        if e.ready() {
            if !e.ready_notified {
                e.ready_notified = true;
                if kind.ready_notifies() {
                    e.log("pronto para o merge, avisei você");
                    events.push(Event::Ready(key.clone()));
                }
            }
        } else if e.items.iter().any(|i| i.status != Status::Ok) {
            e.ready_notified = false;
        }
    }
    (events, gone)
}

/// Uma volta inteira de uma vez (testes e uso sem estado compartilhado).
#[cfg(test)]
pub fn refresh(kind: &dyn Kind, st: &mut State, running: &HashSet<String>) -> Vec<Event> {
    let fetched = collect(kind, &memos(st));
    let (events, gone) = apply(kind, st, fetched, running);
    for i in &gone {
        kind.gone(i);
    }
    events
}

/// O que ficou aberto depois de uma execução conta como falha; o que fechou zera.
fn account(e: &mut Inst, max: u32) {
    let mut pending = vec![];
    for id in std::mem::take(&mut e.last_sent) {
        let same = e.items.iter().find(|i| i.id == id);
        match same {
            Some(i) if i.open_for_agent() => {
                let n = e.fails.entry(id.clone()).or_default();
                *n += 1;
                if *n >= max {
                    e.stuck = Some(format!(
                        "{} continua aberto depois de {n} tentativas: {}",
                        i.label, i.detail
                    ));
                }
            }
            Some(_) => {
                e.fails.remove(&id);
            }
            None => {
                let cat = category(&id);
                let closed = e.items.iter().any(|i| {
                    i.category() == cat
                        && (i.status == Status::Ok || (i.open_for_agent() && i.id != id))
                });
                if closed {
                    e.fails.remove(&id);
                } else {
                    pending.push(id);
                }
            }
        }
    }
    e.last_sent = pending;
}

pub fn today() -> String {
    date("+%Y-%m-%d")
}

fn hhmm() -> String {
    date("+%H:%M")
}

fn date(fmt: &str) -> String {
    Command::new("date")
        .arg(fmt)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub struct Limits {
    pub parallel: usize,
    pub daily_usd: f64,
}

impl Limits {
    pub fn from_env() -> Self {
        let num = |k: &str, d: f64| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
        };
        Self {
            parallel: num("MAESTRO_AGENTS_PARALLEL", 3.) as usize,
            daily_usd: num("MAESTRO_AGENTS_DAILY", 20.),
        }
    }
}

/// As instâncias que devem rodar agora, respeitando pausa, terminal aberto, pergunta, travamento e os limites.
pub fn due(
    st: &mut State,
    running: &HashSet<String>,
    taken: &HashSet<String>,
    lim: &Limits,
) -> Vec<String> {
    let day = today();
    if st.day != day {
        st.day = day;
        st.spent = 0.;
        st.spent_by.clear();
    }
    if st.spent >= st.daily_cap.unwrap_or(lim.daily_usd) {
        return vec![];
    }
    let free = lim.parallel.saturating_sub(running.len());
    st.insts
        .iter()
        .filter(|(k, i)| {
            !running.contains(*k)
                && !taken.contains(*k)
                && !i.paused
                && i.stuck.is_none()
                && i.error.is_none()
                && (i.ask.is_none() || i.answer.is_some())
                && should_run(&i.items, i.answer.as_deref())
        })
        .map(|(k, _)| k.clone())
        .take(free)
        .collect()
}

pub struct Job {
    pub dir: PathBuf,
    pub prompt: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub notes: Vec<String>,
}

/// Prepara a execução: pasta, prompt, arquivos gerados e o comando. Bloqueia (git).
/// Prepara a execução de uma vez (testes): pasta e depois o resto.
#[cfg(test)]
pub fn start(kind: &dyn Kind, st: &mut State, key: &str) -> Result<Job, String> {
    let info = st.insts.get(key).ok_or("instância sumiu")?.info.clone();
    let dir = kind.workspace(&info)?;
    start_with(kind, st, key, dir)
}

/// Com a pasta já pronta (`Kind::workspace`, fora do lock): prompt, arquivos gerados e o comando.
pub fn start_with(kind: &dyn Kind, st: &mut State, key: &str, dir: PathBuf) -> Result<Job, String> {
    let i = st.insts.get(key).ok_or("instância sumiu")?.clone();
    let mut def = kind.def().clone();
    if let Some(b) = i.budget {
        def.budget_usd = b;
    }
    let cfg = root().join(".cfg").join(key.replace([':', '/', '!'], "_"));
    std::fs::create_dir_all(&cfg).map_err(|e| e.to_string())?;
    let glab = cfg.join("glab");
    let _ = std::fs::create_dir_all(&glab);
    let settings = cfg.join("settings.json");
    let mcp = cfg.join("mcp.json");
    let user: Value = std::fs::read_to_string(home().join(".claude.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let (mcp_cfg, missing) = def.mcp_config(&user);
    std::fs::write(&settings, def.settings(&dir).to_string()).map_err(|e| e.to_string())?;
    std::fs::write(&mcp, mcp_cfg.to_string()).map_err(|e| e.to_string())?;
    let prompt = render_prompt(kind, &i.info, &i.memo, &i.items, i.answer.as_deref());
    // retomar reenvia o histórico inteiro a cada execução; só vale para responder à pergunta do agente
    let resume = i.answer.is_some();
    let e = st.insts.get_mut(key).ok_or("instância sumiu")?;
    e.last_sent = e
        .items
        .iter()
        .filter(|x| x.open_for_agent())
        .map(|x| x.id.clone())
        .collect();
    e.answer = None;
    e.ask = None;
    e.dir = Some(dir.clone());
    let notes = missing
        .into_iter()
        .map(|m| format!("MCP {m} não está no ~/.claude.json: rodando sem ele"))
        .collect();
    Ok(Job {
        args: def.command(&settings, &mcp, e.session.as_deref().filter(|_| resume)),
        dir,
        prompt,
        env: vec![
            ("GITLAB_TOKEN".into(), String::new()),
            ("GLAB_CONFIG_DIR".into(), glab.display().to_string()),
        ],
        notes,
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub session: Option<String>,
    pub cost: f64,
    pub text: String,
    pub budget: bool,
    pub failed: Option<String>,
    /// ferramentas negadas por permissão ou hook (o SQL de escrita do revisor)
    pub denied: Vec<String>,
}

/// Um `tool_result` com erro de permissão ou de hook: a negação vira linha do histórico.
fn denial(v: &Value) -> Vec<String> {
    v["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "tool_result" && c["is_error"] == true)
        .filter_map(|c| match &c["content"] {
            Value::String(t) => Some(t.clone()),
            Value::Array(a) => a.iter().find_map(|x| x["text"].as_str().map(String::from)),
            _ => None,
        })
        .filter(|t| {
            let l = t.to_lowercase();
            l.contains("hook") || l.contains("denied") || l.contains("permission")
        })
        .map(|t| t.chars().take(160).collect())
        .collect()
}

/// Lê o stream-json; `on_step` recebe cada ferramenta usada (a linha "agora" da UI).
fn read_stream(out: impl Read, on_step: &dyn Fn(String)) -> Option<Outcome> {
    let mut res = None;
    let mut denied = vec![];
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("assistant") => {
                if let Some(crate::mrs::Step::Tool(t)) = crate::mrs::parse_event(&line) {
                    on_step(t);
                }
            }
            Some("user") => denied.extend(denial(&v)),
            Some("result") => {
                let budget = v["subtype"].as_str().is_some_and(|s| s.contains("budget"));
                let failed = (v["is_error"] == true || v["subtype"] != "success").then(|| {
                    v["result"]
                        .as_str()
                        .unwrap_or("o Claude falhou")
                        .to_string()
                });
                let text = match &v["structured_output"] {
                    Value::Null => v["result"].as_str().unwrap_or_default().to_string(),
                    s => s.to_string(),
                };
                res = Some(Outcome {
                    session: v["session_id"].as_str().map(String::from),
                    cost: v["total_cost_usd"].as_f64().unwrap_or_default(),
                    text,
                    budget,
                    failed,
                    denied: std::mem::take(&mut denied),
                });
            }
            _ => {}
        }
    }
    res
}

/// Roda o `claude`; sessão que não existe mais vira uma execução nova. Bloqueia por minutos.
pub fn execute(job: &Job, bin: &str, on_step: &dyn Fn(String)) -> Result<Outcome, String> {
    let once = |args: &[String]| -> Result<(Option<Outcome>, String), String> {
        let spawn = || {
            Command::new(bin)
                .args(args)
                .current_dir(&job.dir)
                .envs(job.env.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
        };
        // ETXTBSY: outro processo fez fork com o executável ainda aberto para escrita; passa em milissegundos
        let mut child = spawn();
        for _ in 0..20 {
            match &child {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    child = spawn();
                }
                _ => break,
            }
        }
        let mut child = child.map_err(|e| format!("{bin}: {e}"))?;
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(job.prompt.as_bytes());
        }
        let mut err = String::new();
        let stderr = child.stderr.take();
        let errs = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut e) = stderr {
                let _ = e.read_to_string(&mut s);
            }
            s
        });
        let out = child.stdout.take().and_then(|o| read_stream(o, on_step));
        let _ = child.wait();
        err.push_str(&errs.join().unwrap_or_default());
        Ok((out, err))
    };
    let (out, err) = once(&job.args)?;
    let lost = |o: &Option<Outcome>, e: &str| {
        let t = format!(
            "{e} {}",
            o.as_ref()
                .and_then(|o| o.failed.clone())
                .unwrap_or_default()
        );
        t.contains("No conversation found") || t.contains("conversation not found")
    };
    let (out, err) = if job.args.iter().any(|a| a == "--resume") && lost(&out, &err) {
        let mut args = job.args.clone();
        if let Some(p) = args.iter().position(|a| a == "--resume") {
            args.drain(p..=p + 1);
        }
        once(&args)?
    } else {
        (out, err)
    };
    out.ok_or_else(|| {
        let tail: String = err.lines().rev().take(3).collect::<Vec<_>>().join(" · ");
        if tail.is_empty() {
            "o claude saiu sem resultado".into()
        } else {
            tail
        }
    })
}

/// Fecha a execução: sessão, custo, publicação, pergunta ou travamento.
/// O que publicar depois de uma execução que terminou bem.
pub struct ToPublish {
    pub info: Instance,
    pub memo: Value,
    pub out: Output,
    cost: String,
}

/// Primeira metade do fim: sessão, custo, teto e falha. Devolve o que publicar, se for o caso.
pub fn settle(
    kind: &dyn Kind,
    st: &mut State,
    key: &str,
    res: Result<Outcome, String>,
) -> (Vec<Event>, Option<ToPublish>) {
    let mut events = vec![];
    let Some(e) = st.insts.get_mut(key) else {
        return (events, None);
    };
    let o = match res {
        // `last_sent` fica: o que seguir aberto conta como falha e trava depois de `max_failures`
        Err(err) => {
            e.log(format!("a execução falhou: {err}"));
            return (events, None);
        }
        Ok(o) => o,
    };
    for d in &o.denied {
        e.log(format!("negado: {d}"));
    }
    if o.session.is_some() {
        e.session = o.session.clone();
    }
    e.cost += o.cost;
    let cost = format!("US$ {:.2}", o.cost).replace('.', ",");
    let mut publish = None;
    if o.budget {
        e.stuck = Some(format!(
            "a execução parou no teto de {}",
            format!("US$ {:.2}", e.budget.unwrap_or(kind.def().budget_usd)).replace('.', ",")
        ));
        e.log(format!("parou no teto de custo · {cost}"));
        e.last_sent.clear();
        events.push(Event::NeedsUser(key.into()));
    } else if let Some(f) = o.failed {
        e.log(format!("a execução falhou: {f} · {cost}"));
    } else {
        let out = match kind.def().output {
            OutputKind::Block => Output::parse(&o.text),
            OutputKind::Schema => serde_json::from_str::<Value>(&o.text)
                .map(|raw| Output {
                    raw,
                    ..Output::default()
                })
                .map_err(|err| format!("saída inválida: {err}")),
        };
        match out {
            Err(err) => e.log(format!("{err} · {cost}")),
            Ok(out) => {
                let mut memo = e.memo.clone();
                memo["sent"] = json!(e.last_sent);
                publish = Some(ToPublish {
                    info: e.info.clone(),
                    memo,
                    out,
                    cost,
                });
            }
        }
    }
    st.spent += o.cost;
    *st.spent_by.entry(kind.def().name.clone()).or_default() += o.cost;
    (events, publish)
}

/// Segunda metade, depois do `Kind::publish` (fora do lock): memória, histórico e pergunta.
pub fn conclude(st: &mut State, key: &str, p: ToPublish, lines: Vec<String>) -> Vec<Event> {
    let Some(e) = st.insts.get_mut(key) else {
        return vec![];
    };
    let mut memo = p.memo;
    let mut events = vec![];
    if let Some(m) = memo.as_object_mut() {
        m.remove("sent");
        if let Some(Value::String(n)) = m.remove("notify") {
            events.push(Event::Notice(key.into(), n));
        }
    }
    e.memo = memo;
    e.log(format!("execução terminou · {}", p.cost));
    for l in lines {
        e.log(l);
    }
    if let Some(a) = p.out.ask {
        e.ask = Some(a);
        e.last_sent.clear();
        events.push(Event::NeedsUser(key.into()));
    }
    events
}

/// O fim inteiro de uma vez (testes e uso sem estado compartilhado).
#[cfg(test)]
pub fn finish(
    kind: &dyn Kind,
    st: &mut State,
    key: &str,
    dir: &Path,
    res: Result<Outcome, String>,
) -> Vec<Event> {
    let (mut events, publish) = settle(kind, st, key, res);
    if let Some(mut p) = publish {
        let lines = kind.publish(&p.info, dir, &p.out, &mut p.memo);
        events.extend(conclude(st, key, p, lines));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn item(id: &str, owner: Owner, status: Status) -> Item {
        Item {
            id: id.into(),
            label: id.into(),
            detail: String::new(),
            owner,
            status,
        }
    }

    #[test]
    fn def_override_and_fallback() {
        let dir = std::env::temp_dir().join(format!("agdef-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x")).unwrap();
        // SAFETY: único teste que usa MAESTRO_AGENTS_CONFIG
        unsafe { std::env::set_var("MAESTRO_AGENTS_CONFIG", &dir) };
        let (d, p) = AgentDef::load(r#"{"name":"x","budget_usd":2}"#, "embutido");
        assert_eq!((d.budget_usd, p.as_str()), (2.0, "embutido"));
        std::fs::write(dir.join("x/agent.json"), r#"{"name":"x","budget_usd":5}"#).unwrap();
        assert_eq!(
            AgentDef::load(r#"{"name":"x","budget_usd":2}"#, "")
                .0
                .budget_usd,
            5.0
        );
        std::fs::write(dir.join("x/agent.json"), "{inválido").unwrap();
        assert_eq!(
            AgentDef::load(r#"{"name":"x","budget_usd":2}"#, "")
                .0
                .budget_usd,
            2.0
        );
        assert!(AgentDef::load(r#"{"name":"x"}"#, "").0.mcp_strict);
    }

    #[test]
    fn retain_drops_removed_agents() {
        let mut st = State::default();
        for a in ["atual", "extinto"] {
            let i = Inst {
                agent: a.into(),
                ..Inst::default()
            };
            st.insts.insert(State::key(a, "1"), i);
        }
        st.retain_agents(&["atual"]);
        assert_eq!(st.insts.keys().collect::<Vec<_>>(), ["atual:1"]);
    }

    #[test]
    fn should_run_rules() {
        assert!(!should_run(&[item("a", Owner::Others, Status::Wait)], None));
        assert!(should_run(&[item("a", Owner::Agent, Status::Bad)], None));
        assert!(!should_run(&[item("a", Owner::Agent, Status::Ok)], None));
        assert!(should_run(
            &[item("a", Owner::Agent, Status::Ok)],
            Some("5")
        ));
    }

    #[test]
    fn command_comes_from_def() {
        let (s, m) = (Path::new("/c/s.json"), Path::new("/c/m.json"));
        let r = AgentDef {
            tools: vec!["Read".into(), "Bash".into()],
            ..AgentDef::default()
        };
        let a = r.command(s, m, None);
        assert!(a.contains(&"--restricted".into()) && a.contains(&"--strict-mcp-config".into()));
        assert!(!a.contains(&"--resume".into()));
        let a = r.command(s, m, Some("abc"));
        assert!(a.ends_with(&["--resume".into(), "abc".into()]));
        let u = AgentDef {
            isolation: Isolation::User,
            add_dirs: vec!["/repos".into()],
            output: OutputKind::Schema,
            schema: Some(json!({"type":"object"})),
            system: vec!["skill".into()],
            mcp_strict: false,
            ..AgentDef::default()
        };
        let a = u.command(s, m, None);
        let has = |x: &[&str]| {
            a.windows(x.len())
                .any(|w| w.iter().zip(x).all(|(a, b)| a == b))
        };
        assert!(has(&["--setting-sources", "user"]) && !a.contains(&"--restricted".into()));
        assert!(has(&["--add-dir", "/repos"]) && has(&["--append-system-prompt", "skill"]));
        assert!(has(&["--json-schema", r#"{"type":"object"}"#]));
        assert!(!a.contains(&"--strict-mcp-config".into()));
        assert!(has(&["--permission-mode", "dontAsk"]));
    }

    #[test]
    fn settings_by_repo_file() {
        let dir = std::env::temp_dir().join(format!("agset-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), "{}").unwrap();
        let d = AgentDef {
            allow: vec!["Read".into()],
            allow_by_file: BTreeMap::from([
                ("package.json".into(), vec!["Bash(npm:*)".into()]),
                ("Cargo.toml".into(), vec!["Bash(cargo:*)".into()]),
            ]),
            ..AgentDef::default()
        };
        let s = d.settings(&dir);
        let allow = s["permissions"]["allow"].as_array().unwrap();
        assert!(allow.contains(&json!("Bash(npm:*)")) && !allow.contains(&json!("Bash(cargo:*)")));
        assert!(s.get("hooks").is_none());
        assert_eq!(
            (&s["includeCoAuthoredBy"], &s["attribution"]["commit"]),
            (&json!(false), &json!(""))
        );
        let (m, miss) = AgentDef {
            mcp: vec!["dbx".into(), "x".into()],
            ..AgentDef::default()
        }
        .mcp_config(&json!({"mcpServers":{"dbx":{"command":"dbx"}}}));
        assert_eq!(m, json!({"mcpServers":{"dbx":{"command":"dbx"}}}));
        assert_eq!(miss, vec!["x".to_string()]);
        let (m, _) = AgentDef::default().mcp_config(&Value::Null);
        assert_eq!(m, json!({"mcpServers":{}}));
    }

    #[test]
    fn output_block() {
        let o = Output::parse("feito\n```maestro\n{\"replies\":[{\"thread\":\"t1\",\"body\":\"ok\"}],\"ask\":\"3 ou 5?\"}\n```").unwrap();
        assert_eq!(
            o.replies,
            vec![Reply {
                thread: "t1".into(),
                body: "ok".into()
            }]
        );
        assert_eq!(o.ask.as_deref(), Some("3 ou 5?"));
        assert_eq!(Output::parse("sem bloco").unwrap(), Output::default());
        assert!(Output::parse("```maestro\n{inválido\n```").is_err());
        assert_eq!(
            Output::parse("```maestro\n{\"ask\":\"  \"}\n```")
                .unwrap()
                .ask,
            None
        );
    }

    #[test]
    fn state_loads_without_new_fields() {
        let s: State = serde_json::from_str(r#"{"insts":{"a:b":{"agent":"a"}}}"#).unwrap();
        assert_eq!(s.insts["a:b"].fails.len(), 0);
    }

    #[test]
    fn failures_count_reset_and_stick() {
        let mut e = Inst {
            last_sent: vec!["pipeline:test".into()],
            items: vec![item("pipeline:test", Owner::Agent, Status::Bad)],
            ..Inst::default()
        };
        account(&mut e, 3);
        assert_eq!(e.fails["pipeline:test"], 1);
        e.last_sent = vec!["pipeline:test".into()];
        e.items = vec![item("pipeline", Owner::Others, Status::Wait)];
        account(&mut e, 3);
        assert_eq!(
            e.last_sent,
            vec!["pipeline:test".to_string()],
            "pipeline rodando: espera"
        );
        e.items = vec![item("pipeline:test", Owner::Agent, Status::Bad)];
        account(&mut e, 3);
        e.last_sent = vec!["pipeline:test".into()];
        account(&mut e, 3);
        assert_eq!(e.fails["pipeline:test"], 3);
        assert!(e.stuck.is_some());
        let mut e = Inst {
            last_sent: vec!["pipeline:a".into()],
            ..Inst::default()
        };
        e.fails.insert("pipeline:a".into(), 2);
        e.items = vec![item("pipeline:b", Owner::Agent, Status::Bad)];
        account(&mut e, 3);
        assert!(!e.fails.contains_key("pipeline:a"), "outro job: não soma");
        let mut e = Inst {
            last_sent: vec!["thread:1".into()],
            ..Inst::default()
        };
        e.fails.insert("thread:1".into(), 1);
        e.items = vec![item("thread:1", Owner::Others, Status::Wait)];
        account(&mut e, 3);
        assert!(e.fails.is_empty() && e.last_sent.is_empty());
    }

    struct Fake {
        def: AgentDef,
        insts: Mutex<Vec<Instance>>,
        items: Mutex<Vec<Item>>,
        gone: Mutex<Vec<String>>,
    }

    impl Kind for Fake {
        fn def(&self) -> &AgentDef {
            &self.def
        }
        fn portrait(&self, _: Pose) -> &'static [u8] {
            &[]
        }
        fn template(&self) -> &str {
            "{{ref}}\n{{answer}}{{items}}"
        }
        fn instances(&self) -> Vec<Instance> {
            self.insts.lock().unwrap().clone()
        }
        fn items(&self, _: &Instance, memo: &mut Value) -> Result<Vec<Item>, String> {
            let mut v = self.items.lock().unwrap().clone();
            if memo["reviewed"] == true {
                v.retain(|i| i.id != "review");
            }
            Ok(v)
        }
        fn workspace(&self, _: &Instance) -> Result<PathBuf, String> {
            Ok(std::env::temp_dir())
        }
        fn vars(&self, i: &Instance, _: &Value) -> Vec<(&'static str, String)> {
            vec![("ref", i.reference.clone())]
        }
        fn publish(&self, _: &Instance, _: &Path, out: &Output, memo: &mut Value) -> Vec<String> {
            if memo["sent"] == json!(["review"]) {
                memo["reviewed"] = json!(true);
                memo["notify"] = json!("revisei");
            }
            out.replies
                .iter()
                .map(|r| format!("respondi {}", r.thread))
                .collect()
        }
        fn gone(&self, i: &Instance) {
            self.gone.lock().unwrap().push(i.key.clone());
        }
    }

    fn fake() -> Fake {
        Fake {
            def: AgentDef {
                name: "f".into(),
                ..AgentDef::default()
            },
            insts: Mutex::new(vec![Instance {
                key: "g/p!1".into(),
                reference: "p !1".into(),
                ..Instance::default()
            }]),
            items: Mutex::new(vec![]),
            gone: Mutex::new(vec![]),
        }
    }

    #[test]
    fn resumes_only_to_answer_the_agent() {
        let k = fake();
        let mut st = State::default();
        *k.items.lock().unwrap() = vec![item("review", Owner::Agent, Status::Bad)];
        refresh(&k, &mut st, &HashSet::new());
        let key = "f:g/p!1";
        st.insts.get_mut(key).unwrap().session = Some("s1".into());
        let resumes = |j: &Job| j.args.iter().any(|a| a == "--resume");
        assert!(!resumes(&start(&k, &mut st, key).unwrap()));
        st.insts.get_mut(key).unwrap().answer = Some("5".into());
        assert!(resumes(&start(&k, &mut st, key).unwrap()));
    }

    fn ok(text: &str) -> Result<Outcome, String> {
        Ok(Outcome {
            session: Some("s1".into()),
            cost: 0.5,
            text: text.into(),
            ..Outcome::default()
        })
    }

    #[test]
    fn loop_runs_waits_closes_and_notifies_once() {
        let k = fake();
        let lim = Limits {
            parallel: 3,
            daily_usd: 20.,
        };
        let none = HashSet::new();
        let mut st = State::default();
        *k.items.lock().unwrap() = vec![item("pipeline", Owner::Others, Status::Wait)];
        refresh(&k, &mut st, &none);
        assert!(
            due(&mut st, &none, &none, &lim).is_empty(),
            "só dos outros: não roda"
        );

        *k.items.lock().unwrap() = vec![
            item("review", Owner::Agent, Status::Bad),
            item("ap", Owner::Others, Status::Wait),
        ];
        refresh(&k, &mut st, &none);
        let keys = due(&mut st, &none, &none, &lim);
        assert_eq!(keys, vec!["f:g/p!1".to_string()]);
        let job = start(&k, &mut st, &keys[0]).unwrap();
        assert!(job.prompt.starts_with("p !1") && job.prompt.contains("[review]"));
        let ev = finish(
            &k,
            &mut st,
            &keys[0],
            Path::new("/tmp"),
            ok("```maestro\n{\"replies\":[{\"thread\":\"t\",\"body\":\"b\"}]}\n```"),
        );
        assert_eq!(ev, vec![Event::Notice("f:g/p!1".into(), "revisei".into())]);
        assert_eq!(st.spent_by["f"], 0.5);
        let i = &st.insts["f:g/p!1"];
        assert!(i.memo.get("notify").is_none());
        assert_eq!((i.session.as_deref(), i.cost), (Some("s1"), 0.5));
        assert!(i.history.iter().any(|h| h.1 == "respondi t"));
        refresh(&k, &mut st, &none);
        assert!(
            due(&mut st, &none, &none, &lim).is_empty(),
            "fechado pelo memo: não roda de novo"
        );

        *k.items.lock().unwrap() = vec![item("ap", Owner::Others, Status::Ok)];
        assert_eq!(
            refresh(&k, &mut st, &none),
            vec![Event::Ready("f:g/p!1".into())]
        );
        assert!(refresh(&k, &mut st, &none).is_empty(), "avisa uma vez");
        *k.items.lock().unwrap() = vec![item("thread:1", Owner::Agent, Status::Bad)];
        assert!(refresh(&k, &mut st, &none).is_empty());
        *k.items.lock().unwrap() = vec![item("ap", Owner::Others, Status::Ok)];
        assert_eq!(
            refresh(&k, &mut st, &none),
            vec![Event::Ready("f:g/p!1".into())],
            "reabriu e fechou: avisa de novo"
        );

        k.insts.lock().unwrap().clear();
        assert_eq!(
            refresh(&k, &mut st, &none),
            vec![Event::Gone("f:g/p!1".into())]
        );
        assert_eq!(*k.gone.lock().unwrap(), vec!["g/p!1".to_string()]);
        assert!(st.insts.is_empty());
    }

    #[test]
    fn ask_holds_until_answer() {
        let k = fake();
        let lim = Limits {
            parallel: 3,
            daily_usd: 20.,
        };
        let none = HashSet::new();
        let mut st = State::default();
        *k.items.lock().unwrap() = vec![item("thread:1", Owner::Agent, Status::Bad)];
        refresh(&k, &mut st, &none);
        let key = due(&mut st, &none, &none, &lim).remove(0);
        start(&k, &mut st, &key).unwrap();
        let ev = finish(
            &k,
            &mut st,
            &key,
            Path::new("/tmp"),
            ok("```maestro\n{\"ask\":\"3 ou 5?\"}\n```"),
        );
        assert_eq!(ev, vec![Event::NeedsUser(key.clone())]);
        refresh(&k, &mut st, &none);
        assert!(
            due(&mut st, &none, &none, &lim).is_empty(),
            "esperando o usuário"
        );
        st.insts.get_mut(&key).unwrap().answer = Some("5".into());
        assert_eq!(due(&mut st, &none, &none, &lim), vec![key.clone()]);
        let job = start(&k, &mut st, &key).unwrap();
        assert!(job.prompt.contains("Resposta do usuário") && job.prompt.contains("5"));
        assert!(st.insts[&key].ask.is_none());
    }

    #[test]
    fn user_item_needs_you_without_holding_the_agent() {
        let k = fake();
        let lim = Limits {
            parallel: 3,
            daily_usd: 20.,
        };
        let none = HashSet::new();
        let mut st = State::default();
        *k.items.lock().unwrap() = vec![item("decision", Owner::User, Status::Bad)];
        let key = "f:g/p!1".to_string();
        assert_eq!(
            refresh(&k, &mut st, &none),
            vec![Event::NeedsUser(key.clone())]
        );
        assert!(refresh(&k, &mut st, &none).is_empty(), "avisa uma vez");
        let i = &st.insts[&key];
        assert!(i.needs_user() && Pose::of(i, false) == Pose::Ask);
        *k.items.lock().unwrap() = vec![
            item("decision", Owner::User, Status::Bad),
            item("review:s2", Owner::Agent, Status::Bad),
        ];
        refresh(&k, &mut st, &none);
        assert_eq!(
            due(&mut st, &none, &none, &lim),
            vec![key],
            "commit novo roda mesmo esperando você"
        );
    }

    #[test]
    fn failed_runs_count_and_stick() {
        let k = fake();
        let lim = Limits {
            parallel: 3,
            daily_usd: 20.,
        };
        let none = HashSet::new();
        let mut st = State::default();
        *k.items.lock().unwrap() = vec![item("review:s1", Owner::Agent, Status::Bad)];
        refresh(&k, &mut st, &none);
        for _ in 0..3 {
            let key = due(&mut st, &none, &none, &lim).remove(0);
            start(&k, &mut st, &key).unwrap();
            let failed = Ok(Outcome {
                failed: Some("caiu".into()),
                ..Outcome::default()
            });
            finish(&k, &mut st, &key, Path::new("/tmp"), failed);
            refresh(&k, &mut st, &none);
        }
        assert!(st.insts["f:g/p!1"].stuck.is_some());
        assert!(
            due(&mut st, &none, &none, &lim).is_empty(),
            "travou: não roda de novo"
        );
    }

    #[test]
    fn denied_tool_goes_to_history() {
        let line = json!({"type":"user","message":{"content":[
            {"type":"tool_result","is_error":true,"content":"PreToolUse:mcp__dbx__dbx_execute_query hook error: `update` não é de leitura"},
            {"type":"tool_result","is_error":true,"content":"exit code 1"}]}});
        let d = denial(&line);
        assert_eq!(d.len(), 1);
        assert!(d[0].contains("não é de leitura"));
    }

    #[test]
    fn limits_pause_taken_budget() {
        let k = fake();
        let none = HashSet::new();
        let mut st = State::default();
        *k.items.lock().unwrap() = vec![item("x", Owner::Agent, Status::Bad)];
        refresh(&k, &mut st, &none);
        let key = "f:g/p!1".to_string();
        let lim = Limits {
            parallel: 3,
            daily_usd: 20.,
        };
        assert!(
            due(&mut st, &none, &HashSet::from([key.clone()]), &lim).is_empty(),
            "terminal aberto"
        );
        assert!(
            due(
                &mut st,
                &HashSet::from(["a".into(), "b".into(), "c".into()]),
                &none,
                &lim
            )
            .is_empty(),
            "3 rodando"
        );
        st.insts.get_mut(&key).unwrap().paused = true;
        assert!(due(&mut st, &none, &none, &lim).is_empty(), "pausado");
        st.insts.get_mut(&key).unwrap().paused = false;
        st.spent = 25.;
        assert!(due(&mut st, &none, &none, &lim).is_empty(), "teto diário");
        st.daily_cap = Some(40.);
        assert_eq!(
            due(&mut st, &none, &none, &lim),
            vec![key.clone()],
            "teto do dia aumentado"
        );
        st.daily_cap = None;
        st.insts.get_mut(&key).unwrap().budget = Some(4.);
        let job = start(&k, &mut st, &key).unwrap();
        assert!(
            job.args
                .windows(2)
                .any(|w| w[0] == "--max-budget-usd" && w[1] == "4.00"),
            "teto da instância"
        );
        st.spent = 0.;
        start(&k, &mut st, &key).unwrap();
        let ev = finish(
            &k,
            &mut st,
            &key,
            Path::new("/tmp"),
            Ok(Outcome {
                cost: 2.0,
                budget: true,
                failed: Some("budget".into()),
                ..Outcome::default()
            }),
        );
        assert_eq!(ev, vec![Event::NeedsUser(key.clone())]);
        assert!(st.insts[&key].stuck.as_deref().unwrap().contains("teto"));
    }

    fn script(name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, format!("#!/bin/sh\ncat >/dev/null\n{body}\n")).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        // renomear: um fork de outro teste com o arquivo aberto para escrita daria ETXTBSY
        std::fs::rename(&tmp, &p).unwrap();
        p
    }

    fn job(args: Vec<String>) -> Job {
        Job {
            dir: std::env::temp_dir(),
            prompt: "oi".into(),
            args,
            env: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn execute_reads_stream_and_errors() {
        let ok = script(
            "fake-claude-ok",
            r#"printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"npm test"}}]}}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s9","total_cost_usd":0.25,"result":"feito\n```maestro\n{\"ask\":\"x?\"}\n```"}'"#,
        );
        let steps = Mutex::new(vec![]);
        let o = execute(&job(vec![]), ok.to_str().unwrap(), &|s| {
            steps.lock().unwrap().push(s)
        })
        .unwrap();
        assert_eq!((o.session.as_deref(), o.cost), (Some("s9"), 0.25));
        assert_eq!(Output::parse(&o.text).unwrap().ask.as_deref(), Some("x?"));
        assert_eq!(*steps.lock().unwrap(), vec!["Bash npm test".to_string()]);
        let bad = script("fake-claude-bad", "echo 'quebrou' >&2\nexit 1");
        assert_eq!(
            execute(&job(vec![]), bad.to_str().unwrap(), &|_| {}).unwrap_err(),
            "quebrou"
        );
        let lost = script(
            "fake-claude-lost",
            r#"case "$*" in *--resume*) echo 'No conversation found with session ID: x' >&2; exit 1;; esac
printf '%s\n' '{"type":"result","subtype":"success","session_id":"novo","total_cost_usd":0,"result":""}'"#,
        );
        let o = execute(
            &job(vec!["--resume".into(), "x".into()]),
            lost.to_str().unwrap(),
            &|_| {},
        )
        .unwrap();
        assert_eq!(o.session.as_deref(), Some("novo"));
    }
}
