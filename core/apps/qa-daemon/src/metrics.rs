//! `qualityagent metrics`: audit kayıtlarından ürün ölçütleri (bkz. `qa_domain::metrics`).

use anyhow::Result;
use qa_domain::Metrics;
use std::path::Path;

/// `days` gün öncesinin RFC 3339 zamanı.
fn dur(secs: u64) -> String {
    if secs < 120 { format!("{secs}s") } else { format!("{}m{:02}s", secs / 60, secs % 60) }
}

pub fn since_days(days: u32) -> String {
    let t = time::OffsetDateTime::now_utc() - time::Duration::days(i64::from(days));
    qa_domain::Timestamp::from_datetime(t).0
}

pub fn load(home: &Path, days: u32) -> Result<Metrics> {
    let q = if days == 0 { String::new() } else { format!("?days={days}") };
    // Daemon çalışıyorsa onun üzerinden; değilse audit veritabanı doğrudan okunur.
    if let Ok(c) = crate::client::Client::connect(home)
        && let Ok(m) = c.get::<Metrics>(&format!("/metrics{q}"))
    {
        return Ok(m);
    }
    let db = home.join("qualityagent.db");
    anyhow::ensure!(db.exists(), "no audit data yet ({} does not exist)", db.display());
    let since = (days > 0).then(|| since_days(days));
    Ok(qa_audit::Store::open(&db)?.metrics(since.as_deref())?)
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

pub fn run(home: &Path, days: u32, json: bool) -> Result<()> {
    let m = load(home, days)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&m)?);
        return Ok(());
    }
    let period = if days == 0 { "all time".to_owned() } else { format!("last {days} days") };
    println!("QualityAgent metrics ({period})");
    println!("  sessions            {} ({} promoted)", m.sessions, m.promoted_sessions);
    let o = &m.outcomes;
    println!(
        "  verified turns      {} (PASS {} · FAIL {} · UNKNOWN {} · WAIVED {})",
        m.verified_turns, o.pass, o.fail, o.unknown, o.waived
    );
    println!("  catch rate          {}  (turns the gate blocked)", pct(m.catch_rate));
    println!(
        "  auto-fix rate       {}  ({} of {} blocked sessions reached PASS without a human)",
        pct(m.auto_fix_rate),
        m.auto_fixed_sessions,
        m.sessions_with_fail
    );
    println!("  avg repair rounds   {:.1}", m.avg_repair_rounds);
    println!("  first-turn clean    {}  (sessions whose first verdict was PASS)", pct(m.first_turn_clean_rate));
    if m.prompt_to_clean_p50_secs > 0 {
        println!("  prompt to clean     {} median · {} average", dur(m.prompt_to_clean_p50_secs), dur(m.prompt_to_clean_avg_secs));
    }
    println!("  waiver rate         {}", pct(m.waiver_rate));
    println!("  strict coverage     {}  (sessions run in strict mode)", pct(m.strict_coverage));
    if m.tokens.turns > 0 {
        let t = &m.tokens;
        println!(
            "  tokens (gateway)    {} in {} turn(s) · {} repair ({} of the total)",
            t.total(),
            t.turns,
            t.repair_tokens,
            pct(t.repair_share)
        );
    }
    if !m.report_only_rules.is_empty() {
        let v: Vec<String> = m.report_only_rules.iter().map(|(k, n)| format!("{k} {n}")).collect();
        println!("  report-only         {} turn(s) would have been blocked · {}", m.report_only_turns, v.join(" · "));
    }
    if !m.top_rules.is_empty() {
        println!("  top blocking rules");
        for r in &m.top_rules {
            println!("    {:>4}  {} ({})", r.count, r.rule, r.provider);
        }
    }
    if !m.unknown_reasons.is_empty() {
        let v: Vec<String> = m.unknown_reasons.iter().map(|(k, n)| format!("{k} {n}")).collect();
        println!("  UNKNOWN reasons     {}", v.join(" · "));
    }
    if !m.by_adapter.is_empty() {
        println!("  by agent");
        for (a, c) in &m.by_adapter {
            println!("    {a:<18} {} turns, {} blocked", c.total(), c.fail);
        }
    }
    if !m.providers.is_empty() {
        println!("  validator latency   p50 / p95 / max");
        for (p, l) in &m.providers {
            println!("    {p:<18} {} / {} / {} ms ({} analyses)", l.p50_ms, l.p95_ms, l.max_ms, l.analyses);
        }
    }
    Ok(())
}
