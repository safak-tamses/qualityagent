//! Phase 0 deney aracı (MVP §17). Üretim yoluna girmeden önce varsayımları
//! gerçek ortamda doğrular ve ham çıktıyı kaydeder:
//!
//! 1. `ports`            — SonarQube for IDE köprü portları (64120–64130).
//! 2. `tools`            — MCP server'ın sunduğu araçlar (`analyze_file_list` var mı? Vortex modu?).
//! 3. `analyze FILE..`   — ham MCP çıktısı + toleranslı normalizer sonucu.
//! 4. `worktree-matrix`  — GO/NO-GO: candidate worktree dosyaları analiz ediliyor mu?
//!    (a) ana workspace, (b) workspace içindeki candidate worktree, (c) workspace dışı worktree.
//! 5. `buffer-test FILE` — analiz diski mi IDE buffer'ını mı okuyor? (MVP §6.4)
//! 6. `auto-analysis on|off` — IDE otomatik analizini aç/kapat.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use qa_domain::{AnalysisRequest, SnapshotId};
use qa_provider::AnalyzerProvider;
use qa_provider_sonar::{ANALYZE_PARAM, ANALYZE_TOOL, SonarIdeProvider, SonarProviderConfig, TOGGLE_TOOL, discovery, to_analysis_result};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "qa-spike", about = "QualityAgent Phase 0 experiments")]
struct Cli {
    /// SonarQube for IDE portu (verilmezse keşif).
    #[arg(long, global = true)]
    port: Option<u16>,
    /// MCP server komutu (varsayılan docker).
    #[arg(long, global = true)]
    command: Option<String>,
    /// MCP server argümanları (boşlukla ayrılmış).
    #[arg(long, global = true, allow_hyphen_values = true)]
    args: Option<String>,
    /// Ham çıktıların yazılacağı dizin.
    #[arg(long, global = true, default_value = "spike-out")]
    out: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    Ports,
    Tools,
    Analyze {
        files: Vec<PathBuf>,
    },
    WorktreeMatrix {
        /// Git deposu (IDE'de açık workspace).
        repo: PathBuf,
        /// Depoya göre analiz edilecek dosya (bilinen bir kural ihlali içermeli).
        file: String,
    },
    BufferTest {
        file: PathBuf,
    },
    AutoAnalysis {
        state: String,
    },
}

fn provider(cli: &Cli) -> SonarIdeProvider {
    let mut c = SonarProviderConfig::default();
    if let Some(cmd) = &cli.command {
        c.command = cmd.clone();
    }
    if let Some(a) = &cli.args {
        c.args = a.split_whitespace().map(str::to_owned).collect();
    }
    c.ide_port = cli.port;
    SonarIdeProvider::new(c)
}

fn save(out: &Path, name: &str, v: &serde_json::Value) -> Result<PathBuf> {
    std::fs::create_dir_all(out)?;
    let p = out.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(v)?)?;
    Ok(p)
}

async fn analyze_abs(p: &SonarIdeProvider, root: &Path, rel: &[String], out: &Path, tag: &str) -> Result<qa_domain::AnalysisResult> {
    let abs: Vec<String> = rel.iter().map(|f| root.join(f).to_string_lossy().into_owned()).collect();
    let res = p.call_raw(Some(root), ANALYZE_TOOL, serde_json::json!({ ANALYZE_PARAM: abs })).await?;
    let raw = serde_json::to_value(&res)?;
    let path = save(out, &format!("{tag}.raw.json"), &raw)?;
    let texts: Vec<String> = res.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
    let req = AnalysisRequest {
        session_id: None,
        snapshot_id: SnapshotId("spike".into()),
        root: root.to_string_lossy().into(),
        files: rel.to_vec(),
        base_ref: None,
    };
    let r = to_analysis_result(
        &req,
        p.config().assurance,
        res.is_error.unwrap_or(false),
        res.structured_content.as_ref(),
        &texts,
        qa_domain::Timestamp::now(),
    );
    save(out, &format!("{tag}.normalized.json"), &serde_json::to_value(&r)?)?;
    println!("[{tag}] raw: {}  recognized/completed: {}  findings: {}", path.display(), r.completed, r.findings.len());
    for f in &r.findings {
        println!("    {}:{} {} ({})", f.location.path, f.location.start_line.unwrap_or(0), f.message, f.source.rule_id);
    }
    Ok(r)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.cmd {
        Cmd::Ports => {
            let found = discovery::discover().await;
            if found.is_empty() {
                println!("no SonarQube for IDE bridge found in 64120-64130");
            }
            for i in found {
                println!("{}  {}  {}", i.port, i.ide_name.unwrap_or_default(), i.description.unwrap_or_default());
            }
        }
        Cmd::Tools => {
            let p = provider(&cli);
            let names = p.tool_names(None).await?;
            for n in &names {
                println!("{n}");
            }
            let has = names.iter().any(|n| n == ANALYZE_TOOL);
            println!(
                "\n{ANALYZE_TOOL}: {}",
                if has { "AVAILABLE" } else { "MISSING (Vortex mode or toolset filter?) → NO-GO for IDE bridge" }
            );
            p.shutdown().await;
        }
        Cmd::Analyze { files } => {
            let p = provider(&cli);
            let cwd = std::env::current_dir()?;
            let abs: Vec<PathBuf> = files.iter().map(|f| if f.is_absolute() { f.clone() } else { cwd.join(f) }).collect();
            let root = qa_workspace::Git::new(abs.first().and_then(|f| f.parent()).unwrap_or(&cwd)).toplevel().unwrap_or(cwd.clone());
            let rel: Vec<String> = abs.iter().map(|f| f.strip_prefix(&root).unwrap_or(f).to_string_lossy().into_owned()).collect();
            analyze_abs(&p, &root, &rel, &cli.out, "analyze").await?;
            p.shutdown().await;
        }
        Cmd::WorktreeMatrix { repo, file } => {
            let p = provider(&cli);
            let repo = std::fs::canonicalize(repo)?;
            let inside = repo.join(".qualityagent/spike/candidate");
            let outside = std::env::temp_dir().join(format!("qa-spike-{}", std::process::id()));
            let _ = qa_workspace::remove_worktree(&repo, &inside, None);
            qa_workspace::materialize_ref(&repo, &inside, "HEAD").context("inside worktree")?;
            qa_workspace::materialize_ref(&repo, &outside, "HEAD").context("outside worktree")?;
            // Aynı içeriğin üç konumda bulunduğundan emin ol (çalışma ağacındaki hali).
            let content = std::fs::read(repo.join(file))?;
            for d in [&inside, &outside] {
                if let Some(parent) = d.join(file).parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(d.join(file), &content)?;
            }
            let files = vec![file.clone()];
            let a = analyze_abs(&p, &repo, &files, &cli.out, "a-main-workspace").await;
            let b = analyze_abs(&p, &inside, &files, &cli.out, "b-worktree-inside-workspace").await;
            let c = analyze_abs(&p, &outside, &files, &cli.out, "c-worktree-outside-workspace").await;
            let n = |r: &Result<qa_domain::AnalysisResult>| r.as_ref().ok().filter(|x| x.completed).map(|x| x.findings.len());
            println!("\nmatrix: main={:?} inside={:?} outside={:?}", n(&a), n(&b), n(&c));
            let verdict = match (n(&a), n(&b), n(&c)) {
                (Some(x), Some(y), _) if x > 0 && x == y => {
                    "GO: candidate worktree inside the workspace is analyzed (Worktree isolation usable; add it as a multi-root folder if needed)"
                }
                (Some(x), _, Some(z)) if x > 0 && x == z => "GO (outside): worktree outside the workspace is analyzed",
                (Some(0), _, _) => "INCONCLUSIVE: the file has no issues in the main workspace; pick a file with a known issue",
                _ => "NO-GO for Worktree+IDE bridge: use SnapshotRevert (Assisted) or a separate IDE window",
            };
            println!("{verdict}");
            let _ = qa_workspace::remove_worktree(&repo, &inside, None);
            let _ = qa_workspace::remove_worktree(&repo, &outside, None);
            p.shutdown().await;
        }
        Cmd::BufferTest { file } => {
            let p = provider(&cli);
            let file = std::fs::canonicalize(file)?;
            let root = qa_workspace::Git::new(file.parent().unwrap_or(Path::new("."))).toplevel()?;
            let rel = file.strip_prefix(&root)?.to_string_lossy().into_owned();
            println!("1) Open {rel} in VS Code and type an obvious issue WITHOUT saving; press Enter when ready.");
            let mut s = String::new();
            std::io::stdin().read_line(&mut s)?;
            let r = analyze_abs(&p, &root, std::slice::from_ref(&rel), &cli.out, "buffer-unsaved").await?;
            println!(
                "Disk content has no such issue. If the unsaved issue appears above, the bridge reads IDE buffers → keep dirty-buffer blocking (AT-22) ON. findings={}",
                r.findings.len()
            );
            p.shutdown().await;
        }
        Cmd::AutoAnalysis { state } => {
            let p = provider(&cli);
            let res = p.call_raw(None, TOGGLE_TOOL, serde_json::json!({"enabled": state == "on"})).await?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            p.shutdown().await;
        }
    }
    Ok(())
}
