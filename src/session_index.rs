use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Muda quando a leitura muda: índice de outra versão é remontado do zero.
const VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub offset: u64,
    pub mtime: u64,
    pub cwd: Option<String>,
    pub sdk: bool,
    pub custom: Option<String>,
    pub agent: Option<String>,
    pub ai: Option<String>,
    pub first: Option<String>,
    pub said: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Index {
    v: u32,
    entries: Vec<Entry>,
}

#[derive(Clone, Debug)]
pub struct Recent {
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    pub untitled: bool,
    pub mtime: u64,
    pub said: Arc<Said>,
}

#[derive(Debug, Default)]
pub struct Said {
    pub orig: String,
    pub lc: String,
}

impl Said {
    pub fn new(orig: String) -> Self {
        let lc = orig
            .lines()
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
            .join("\n");
        Self { orig, lc }
    }

    pub fn hit(&self, q: &str) -> Option<&str> {
        let i = self.lc.lines().position(|l| l.contains(q))?;
        self.orig.lines().nth(i)
    }
}

/// `~/.claude/projects`, ou `MAESTRO_CLAUDE_PROJECTS` (testes, sem tocar as sessões reais).
pub fn projects_dir() -> PathBuf {
    std::env::var_os("MAESTRO_CLAUDE_PROJECTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".claude/projects"))
}

pub fn index_file() -> PathBuf {
    let name = if std::env::var_os("MAESTRO_CLAUDE_PROJECTS").is_some() {
        "sessions-index-test.json"
    } else {
        "sessions-index.json"
    };
    home().join(".local/share/maestro").join(name)
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn mangle(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Index {
    pub fn load(f: &Path) -> Self {
        std::fs::read_to_string(f)
            .ok()
            .and_then(|s| serde_json::from_str::<Index>(&s).ok())
            .filter(|i| i.v == VERSION)
            .unwrap_or_default()
    }

    /// `0600`: guarda o que o usuário digitou.
    pub fn save(&self, f: &Path) -> std::io::Result<()> {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let tmp = f.with_extension("json.tmp");
        if let Some(p) = f.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut o = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        o.write_all(&serde_json::to_vec(&Index {
            v: VERSION,
            entries: self.entries.clone(),
        })?)?;
        std::fs::rename(&tmp, f)
    }

    /// As sessões só crescem: do arquivo que cresceu basta ler o acréscimo.
    pub fn refresh(&mut self, dir: &Path, done: &AtomicUsize, total: &AtomicUsize) -> bool {
        let mut old: HashMap<PathBuf, Entry> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|e| (e.path.clone(), e))
            .collect();
        let mut keep = Vec::new();
        let mut todo = Vec::new();
        for f in sessions_in(dir) {
            let Ok(m) = f.metadata() else { continue };
            let (len, mtime) = (m.len(), m.modified().map_or(0, secs));
            match old.remove(&f) {
                Some(e) if e.offset == len => keep.push(e),
                Some(e) if e.offset < len && e.mtime <= mtime => todo.push(e),
                _ => todo.push(Entry {
                    path: f,
                    ..Entry::default()
                }),
            }
        }
        let changed = !todo.is_empty() || !old.is_empty();
        total.store(todo.len(), Ordering::Relaxed);
        let n = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = todo.len().div_ceil(n).max(1);
        std::thread::scope(|s| {
            for part in todo.chunks_mut(chunk) {
                s.spawn(move || {
                    for e in part {
                        read_from(e);
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });
        keep.extend(todo);
        self.entries = keep;
        changed
    }

    pub fn recent(&self) -> Vec<Recent> {
        let mut out: Vec<Recent> = self.entries.iter().filter_map(recent).collect();
        out.sort_by_key(|r| std::cmp::Reverse(r.mtime));
        out
    }
}

/// Os `*.jsonl` do primeiro nível de cada pasta de projeto (subagentes ficam em subpasta).
fn sessions_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(projects) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    projects
        .flatten()
        .filter_map(|p| std::fs::read_dir(p.path()).ok())
        .flat_map(|d| d.flatten().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect()
}

fn recent(e: &Entry) -> Option<Recent> {
    let cwd = e.cwd.as_deref()?;
    let folder = e.path.parent()?.file_name()?.to_str()?;
    // `claude --resume` só acha a sessão se ela estiver na pasta de projeto deste cwd
    if e.sdk || folder != mangle(cwd) || !Path::new(cwd).is_dir() {
        return None;
    }
    let titled = e.custom.as_ref().or(e.agent.as_ref()).or(e.ai.as_ref());
    let title = titled.or(e.first.as_ref())?.clone();
    Some(Recent {
        id: e.path.file_stem()?.to_str()?.to_string(),
        cwd: PathBuf::from(cwd),
        untitled: titled.is_none(),
        title,
        mtime: e.mtime,
        said: Arc::new(Said::new(e.said.clone())),
    })
}

/// Lê do `offset` até a última linha completa. Linha de assistente e de saída de ferramenta,
/// que é quase todo o volume, sai no teste de substring sem passar pelo JSON.
fn read_from(e: &mut Entry) {
    let Ok(mut f) = File::open(&e.path) else {
        return;
    };
    if let Ok(m) = f.metadata() {
        e.mtime = m.modified().map_or(0, secs);
    }
    if e.offset > 0 && f.seek(SeekFrom::Start(e.offset)).is_err() {
        return;
    }
    let mut r = BufReader::with_capacity(1 << 16, f);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) if buf.last() != Some(&b'\n') => break,
            Ok(n) => {
                e.offset += n as u64;
                if let Ok(line) = std::str::from_utf8(&buf) {
                    take(e, line);
                }
            }
        }
    }
}

fn take(e: &mut Entry, line: &str) {
    let user = line.contains(r#""type":"user""#);
    let typed = user
        && if line.contains(r#""origin":"#) {
            line.contains(r#""kind":"human""#)
        } else {
            !line.contains("tool_result")
        };
    let wanted = typed
        || (e.cwd.is_none() && line.contains(r#""cwd":""#))
        || line.contains(r#""type":"custom-title""#)
        || line.contains(r#""type":"ai-title""#)
        || line.contains(r#""agentName":""#);
    if !wanted {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let s = |k: &str| v[k].as_str().map(String::from);
    if e.cwd.is_none()
        && let Some(c) = s("cwd")
    {
        e.cwd = Some(c);
        e.sdk = v["entrypoint"] == "sdk-cli";
    }
    match v["type"].as_str() {
        Some("custom-title") => e.custom = s("customTitle").or(e.custom.take()),
        Some("ai-title") => e.ai = s("aiTitle").or(e.ai.take()),
        _ => {}
    }
    if let Some(a) = s("agentName") {
        e.agent = Some(a);
    }
    if typed && v["isMeta"] != true {
        let text = typed_text(&v["message"]["content"]);
        if !text.is_empty() {
            if e.first.is_none() {
                e.first = Some(one_line(&text));
            }
            if !e.said.is_empty() {
                e.said.push('\n');
            }
            e.said.push_str(&text.replace('\n', " "));
        }
    }
}

fn typed_text(c: &Value) -> String {
    let raw = match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let t = raw.trim();
    if t.contains("<command-name>") {
        return between(t, "<command-args>", "</command-args>")
            .unwrap_or_default()
            .trim()
            .to_string();
    }
    if t.starts_with('<') {
        return String::new();
    }
    t.to_string()
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    Some(&s[i..i + s[i..].find(b)?])
}

fn one_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or_default().trim();
    match l.char_indices().nth(80) {
        Some((i, _)) => format!("{}…", &l[..i]),
        None => l.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Index, Said, mangle};
    use std::{io::Write, path::Path, sync::atomic::AtomicUsize};

    fn line(v: serde_json::Value) -> String {
        format!("{v}\n")
    }

    fn user(cwd: &str, text: &str) -> String {
        line(
            serde_json::json!({"type":"user","cwd":cwd,"entrypoint":"cli",
            "origin":{"kind":"human"},"message":{"role":"user","content":text}}),
        )
    }

    fn write(dir: &Path, cwd: &str, id: &str, lines: &[String]) -> std::path::PathBuf {
        let d = dir.join(mangle(cwd));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join(format!("{id}.jsonl"));
        std::fs::write(&f, lines.concat()).unwrap();
        f
    }

    fn refresh(ix: &mut Index, dir: &Path) -> bool {
        ix.refresh(dir, &AtomicUsize::new(0), &AtomicUsize::new(0))
    }

    #[test]
    fn le_titulo_pedidos_e_filtra() {
        let root = std::env::temp_dir().join(format!("maestro-six-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, repo) = (root.join("projects"), root.join("repo"));
        std::fs::create_dir_all(&repo).unwrap();
        let cwd = repo.to_str().unwrap();
        let tool = line(serde_json::json!({"type":"user","cwd":cwd,
            "message":{"content":[{"type":"tool_result","content":"segredo do tool"}]}}));
        let hook = line(serde_json::json!({"type":"user","cwd":cwd,"isMeta":true,
            "origin":{"kind":"human"},"message":{"content":"<system-reminder>x</system-reminder>"}}));
        let assistant = line(serde_json::json!({"type":"assistant","cwd":cwd,
            "message":{"content":[{"type":"text","text":"resposta do claude"}]}}));
        let cmd = user(
            cwd,
            "<command-message>x</command-message><command-name>/x</command-name><command-args>marca o pane</command-args>",
        );
        write(
            &dir,
            cwd,
            "titulada",
            &[
                user(cwd, "cria o healthcheck\ncom redis"),
                tool,
                hook,
                assistant,
                cmd,
                line(serde_json::json!({"type":"ai-title","aiTitle":"Healthcheck"})),
                line(serde_json::json!({"type":"custom-title","customTitle":"refin-contato"})),
            ],
        );
        write(
            &dir,
            cwd,
            "sem-titulo",
            &[user(cwd, "olha esse erro de CORS")],
        );
        write(
            &dir,
            cwd,
            "sdk",
            &[line(
                serde_json::json!({"type":"user","cwd":cwd,"entrypoint":"sdk-cli",
                "origin":{"kind":"human"},"message":{"content":"Você é o Mergeável"}}),
            )],
        );
        let gone = root.join("apagada");
        write(
            &dir,
            gone.to_str().unwrap(),
            "pasta-sumiu",
            &[user(gone.to_str().unwrap(), "x")],
        );
        let sub = dir.join(mangle(cwd)).join("titulada/subagents");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("agent-x.jsonl"), user(cwd, "subagente")).unwrap();

        let mut ix = Index::default();
        assert!(refresh(&mut ix, &dir));
        let mut r = ix.recent();
        r.sort_by(|a, b| a.id.cmp(&b.id));
        let ids: Vec<_> = r.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["sem-titulo", "titulada"]);
        assert_eq!(
            (r[0].title.as_str(), r[0].untitled),
            ("olha esse erro de CORS", true)
        );
        assert_eq!(
            (r[1].title.as_str(), r[1].untitled),
            ("refin-contato", false)
        );
        assert_eq!(r[1].said.orig, "cria o healthcheck com redis\nmarca o pane");
        assert_eq!(r[1].said.hit("marca"), Some("marca o pane"));
        assert_eq!(r[1].said.hit("resposta"), None);
        assert_eq!(r[1].said.hit("segredo"), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn so_rele_o_que_mudou() {
        let root = std::env::temp_dir().join(format!("maestro-six2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, repo) = (root.join("projects"), root.join("repo"));
        std::fs::create_dir_all(&repo).unwrap();
        let cwd = repo.to_str().unwrap();
        let a = write(&dir, cwd, "a", &[user(cwd, "primeiro")]);
        let b = write(&dir, cwd, "b", &[user(cwd, "outro")]);
        let mut ix = Index::default();
        refresh(&mut ix, &dir);
        let off = |ix: &Index, p: &Path| ix.entries.iter().find(|e| e.path == p).unwrap().offset;
        let a0 = off(&ix, &a);
        assert!(!refresh(&mut ix, &dir), "nada mudou");

        std::fs::OpenOptions::new()
            .append(true)
            .open(&a)
            .unwrap()
            .write_all(user(cwd, "segundo").as_bytes())
            .unwrap();
        let (done, total) = (AtomicUsize::new(0), AtomicUsize::new(0));
        assert!(ix.refresh(&dir, &done, &total));
        assert_eq!(total.into_inner(), 1, "só a sessão que cresceu");
        assert!(off(&ix, &a) > a0);
        let said = |ix: &Index| ix.recent().into_iter().find(|r| r.id == "a").unwrap().said;
        assert_eq!(said(&ix).orig, "primeiro\nsegundo");

        std::fs::remove_file(&b).unwrap();
        assert!(refresh(&mut ix, &dir));
        assert_eq!(ix.recent().len(), 1);

        let f = root.join("index.json");
        ix.save(&f).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let back = Index::load(&f);
        assert_eq!(back.entries, ix.entries);
        std::fs::write(&f, "{corrompido").unwrap();
        assert!(Index::load(&f).entries.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// `cargo test --release mede_no_real -- --ignored --nocapture`: lê `~/.claude/projects` sem gravar nada.
    #[test]
    #[ignore]
    fn mede_no_real() {
        let dir = super::home().join(".claude/projects");
        let mut ix = Index::default();
        let t = std::time::Instant::now();
        refresh(&mut ix, &dir);
        let first = t.elapsed();
        let t = std::time::Instant::now();
        refresh(&mut ix, &dir);
        let again = t.elapsed();
        let r = ix.recent();
        let bytes: usize = r.iter().map(|x| x.said.lc.len()).sum();
        let t = std::time::Instant::now();
        let n = r.iter().filter(|x| x.said.hit("webhook").is_some()).count();
        let search = t.elapsed();
        println!(
            "{} arquivos, {} reabríveis, {} KB digitados · montar {first:?} · atualizar {again:?} · buscar {search:?} ({n} casam)",
            ix.entries.len(),
            r.len(),
            bytes / 1024
        );
    }

    #[test]
    fn trecho_casado_vem_como_foi_escrito() {
        let s = Said::new("Olá Mundo\nTesta o 4815162342".into());
        assert_eq!(s.hit("4815162342"), Some("Testa o 4815162342"));
        assert_eq!(s.hit("mundo"), Some("Olá Mundo"));
    }
}
