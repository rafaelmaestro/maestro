//! O ritmo de MRs: quantos o usuário abriu na semana, no mês e em média, contra a meta semanal.

use serde_json::{Value, json};

use crate::{mrs, news, session::civil};

/// As semanas completas da média e das barras; a atual vem depois delas.
const PAST: usize = 8;

const MONTHS: [&str; 12] = [
    "Janeiro",
    "Fevereiro",
    "Março",
    "Abril",
    "Maio",
    "Junho",
    "Julho",
    "Agosto",
    "Setembro",
    "Outubro",
    "Novembro",
    "Dezembro",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Pace {
    /// o dia local da leitura (`AAAA-MM-DD`)
    pub day: String,
    /// da mais antiga para a atual, sempre `PAST + 1`
    pub weeks: Vec<u64>,
    pub month: u64,
    pub today: u64,
    pub merged: u64,
    pub opened: u64,
    pub closed: u64,
}

impl Pace {
    pub fn week(&self) -> u64 {
        self.weeks[PAST]
    }
    pub fn last_week(&self) -> u64 {
        self.weeks[PAST - 1]
    }
    pub fn average(&self) -> u64 {
        let n = PAST as u64;
        (self.weeks[..PAST].iter().sum::<u64>() + n / 2) / n
    }
    pub fn month_name(&self) -> &'static str {
        self.day
            .get(5..7)
            .and_then(|m| m.parse::<usize>().ok())
            .and_then(|m| MONTHS.get(m.wrapping_sub(1)))
            .copied()
            .unwrap_or("Mês")
    }
    pub fn states(&self) -> String {
        let n = |n: u64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        format!(
            "{} · {} · {}",
            n(self.merged, "mergeado"),
            n(self.opened, "aberto"),
            n(self.closed, "fechado")
        )
    }
}

pub fn goal() -> u64 {
    parse_goal(std::env::var("MAESTRO_MR_GOAL").ok().as_deref())
}

fn parse_goal(v: Option<&str>) -> u64 {
    v.and_then(|v| v.trim().parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(15)
}

/// (nome, argumentos do período) de cada contagem.
/// ponytail: o fuso de hoje vale para as 9 semanas; com horário de verão, a borda das antigas erra 1 h.
fn periods(day: &str, offset: &str) -> Option<Vec<(String, String)>> {
    let today = i64::try_from(news::epoch(day)? / 86_400).ok()?;
    let at = |d: i64| format!("{}T00:00:00{offset}", civil(d));
    // 1970-01-01 foi quinta
    let monday = today - (today + 3) % 7;
    let mut out: Vec<(String, String)> = (0..=PAST)
        .map(|i| {
            let start = monday - 7 * (PAST - i) as i64;
            let range = format!(
                r#"createdAfter:"{}",createdBefore:"{}""#,
                at(start),
                at(start + 7)
            );
            (format!("w{i}"), range)
        })
        .collect();
    let since = |s: String| format!(r#"createdAfter:"{s}""#);
    out.push((
        "month".into(),
        since(format!("{}-01T00:00:00{offset}", day.get(..7)?)),
    ));
    out.push(("today".into(), since(at(today))));
    for s in ["merged", "opened", "closed"] {
        out.push((s.into(), format!("state:{s},{}", since(at(monday)))));
    }
    Some(out)
}

fn query(periods: &[(String, String)]) -> String {
    // sem `includeArchived` a API omite calada os MRs de projeto arquivado
    let counts: String = periods
        .iter()
        .map(|(k, p)| format!(" {k}:authoredMergeRequests(includeArchived:true,{p}){{count}}"))
        .collect();
    format!("{{currentUser{{{counts} }}}}")
}

fn parse(day: &str, v: &Value) -> Result<Pace, String> {
    let me = &v["data"]["currentUser"];
    if !me.is_object() {
        return Err(v["message"]
            .as_str()
            .unwrap_or("o GitLab não disse quem é você: rode glab auth login")
            .into());
    }
    let n = |k: &str| {
        me[k]["count"]
            .as_u64()
            .ok_or_else(|| format!("o GitLab não devolveu a contagem ({k})"))
    };
    Ok(Pace {
        day: day.into(),
        weeks: (0..=PAST)
            .map(|i| n(&format!("w{i}")))
            .collect::<Result<_, _>>()?,
        month: n("month")?,
        today: n("today")?,
        merged: n("merged")?,
        opened: n("opened")?,
        closed: n("closed")?,
    })
}

/// O dia local e a contagem.
pub fn read() -> (String, Result<Pace, String>) {
    let now = std::process::Command::new("date")
        .arg("+%Y-%m-%d %z")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let (day, offset) = now.split_once(' ').unwrap_or_default();
    let pace = periods(day, offset)
        .ok_or_else(|| "não deu para ler a data do sistema".to_string())
        .and_then(|p| mrs::write("POST", "graphql", &json!({ "query": query(&p) })))
        .and_then(|v| parse(day, &v));
    (day.into(), pace)
}

/// Uma falha não apaga a leitura boa do mesmo dia.
pub fn keep(
    old: Option<Result<Pace, String>>,
    today: &str,
    new: Result<Pace, String>,
) -> Result<Pace, String> {
    match (old, new) {
        (Some(Ok(p)), Err(_)) if p.day == today => Ok(p),
        (_, new) => new,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn period(day: &str, key: &str) -> String {
        let all = periods(day, "-0300").unwrap();
        all.into_iter().find(|(k, _)| k == key).unwrap().1
    }

    fn pace(weeks: [u64; 9]) -> Pace {
        Pace {
            day: "2026-12-29".into(),
            weeks: weeks.into(),
            month: 0,
            today: 0,
            merged: 8,
            opened: 3,
            closed: 1,
        }
    }

    #[test]
    fn semana_comeca_na_segunda_no_fuso_local() {
        let week =
            r#"createdAfter:"2026-12-28T00:00:00-0300",createdBefore:"2027-01-04T00:00:00-0300""#;
        // segunda, sexta já em outro mês e ano, domingo
        for day in ["2026-12-28", "2027-01-01", "2027-01-03"] {
            assert_eq!(period(day, "w8"), week, "{day}");
        }
        assert!(period("2027-01-04", "w8").starts_with(r#"createdAfter:"2027-01-04T"#));
        assert!(period("2026-12-28", "w0").starts_with(r#"createdAfter:"2026-11-02T"#));
        assert_eq!(
            period("2027-01-01", "month"),
            r#"createdAfter:"2027-01-01T00:00:00-0300""#
        );
        assert_eq!(
            period("2026-12-29", "today"),
            r#"createdAfter:"2026-12-29T00:00:00-0300""#
        );
        assert_eq!(
            period("2026-12-29", "merged"),
            r#"state:merged,createdAfter:"2026-12-28T00:00:00-0300""#
        );
        assert_eq!(periods("", ""), None);
    }

    #[test]
    fn le_a_resposta_e_nunca_inventa_zero() {
        let all = periods("2026-12-29", "-0300").unwrap();
        let q = query(&all);
        assert_eq!(q.matches("includeArchived:true").count(), all.len());

        let mut me = serde_json::Map::new();
        for (i, (k, _)) in all.iter().enumerate() {
            me.insert(k.clone(), json!({ "count": i }));
        }
        let mut v = json!({ "data": { "currentUser": me } });
        let p = parse("2026-12-29", &v).unwrap();
        assert_eq!(p.weeks, (0..9).collect::<Vec<u64>>());
        assert_eq!((p.last_week(), p.week()), (7, 8));
        assert_eq!((p.month, p.today), (9, 10));
        assert_eq!((p.merged, p.opened, p.closed), (11, 12, 13));

        v["data"]["currentUser"]["w3"] = Value::Null;
        assert!(parse("2026-12-29", &v).unwrap_err().contains("w3"));
        assert!(parse("d", &json!({ "data": { "currentUser": null } })).is_err());
        assert_eq!(
            parse("d", &json!({ "message": "401 Unauthorized" })).unwrap_err(),
            "401 Unauthorized"
        );
    }

    #[test]
    fn media_estados_e_meta() {
        let mut p = pace([11, 17, 0, 16, 19, 14, 21, 18, 0]);
        assert_eq!(p.average(), 15);
        p.weeks[8] = 24;
        assert_eq!(p.average(), 15);
        assert_eq!(p.states(), "8 mergeados · 3 abertos · 1 fechado");
        assert_eq!(p.month_name(), "Dezembro");
        assert_eq!(parse_goal(None), 15);
        assert_eq!(parse_goal(Some("20")), 20);
        for bad in ["0", "abc", "-3", ""] {
            assert_eq!(parse_goal(Some(bad)), 15, "{bad}");
        }
    }

    #[test]
    fn falha_mantem_so_a_leitura_do_dia() {
        let good = pace([1; 9]);
        let old = || Some(Ok(good.clone()));
        let err = || Err("sem rede".to_string());
        assert_eq!(keep(old(), "2026-12-29", err()), Ok(good.clone()));
        assert_eq!(keep(old(), "2026-12-30", err()), err());
        assert_eq!(keep(None, "2026-12-29", err()), err());
        let newer = pace([2; 9]);
        assert_eq!(keep(old(), "2026-12-29", Ok(newer.clone())), Ok(newer));
    }

    /// Só leitura, no GitLab de verdade: `cargo test ritmo_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ritmo_real() {
        println!("{:?}", read().1.unwrap());
    }
}
