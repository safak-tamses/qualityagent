use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git çalıştırılamadı: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("git {args} başarısız (çıkış {code:?}): {stderr}")]
    Failed { args: String, code: Option<i32>, stderr: String },
    #[error("git çıktısı UTF-8 değil")]
    Utf8,
}

/// Belirli bir dizinde çalışan git komutu yardımcıları.
#[derive(Clone, Debug)]
pub struct Git {
    dir: PathBuf,
    index_file: Option<PathBuf>,
}

impl Git {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), index_file: None }
    }

    /// Kullanıcının index'ine dokunmadan çalışmak için alternatif index dosyası.
    pub fn with_index(&self, index: impl Into<PathBuf>) -> Self {
        Self { dir: self.dir.clone(), index_file: Some(index.into()) }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new("git");
        c.arg("-C").arg(&self.dir);
        // Kullanıcı konfigürasyonundaki renk/pager/hook davranışlarından bağımsız ol.
        c.args(["-c", "color.ui=false", "-c", "core.quotepath=false", "-c", "core.hooksPath=/dev/null"]);
        c.args(args);
        c.env("GIT_TERMINAL_PROMPT", "0");
        c.env("LC_ALL", "C");
        if let Some(ix) = &self.index_file {
            c.env("GIT_INDEX_FILE", ix);
        }
        c.stdin(Stdio::null());
        c
    }

    /// Komutu çalıştırır ve stdout baytlarını döner.
    pub fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>, GitError> {
        let out = self.command(args).output()?;
        if !out.status.success() {
            return Err(GitError::Failed {
                args: args.join(" "),
                code: out.status.code(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(out.stdout)
    }

    pub fn run(&self, args: &[&str]) -> Result<String, GitError> {
        String::from_utf8(self.run_bytes(args)?).map_err(|_| GitError::Utf8)
    }

    /// stdin'e veri vererek çalıştırır (ör. `git apply`).
    pub fn run_with_stdin(&self, args: &[&str], input: &[u8]) -> Result<String, GitError> {
        use std::io::Write;
        let mut c = self.command(args);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input)?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            return Err(GitError::Failed {
                args: args.join(" "),
                code: out.status.code(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        String::from_utf8(out.stdout).map_err(|_| GitError::Utf8)
    }

    pub fn toplevel(&self) -> Result<PathBuf, GitError> {
        Ok(PathBuf::from(self.run(&["rev-parse", "--show-toplevel"])?.trim()))
    }

    pub fn head(&self) -> Result<String, GitError> {
        Ok(self.run(&["rev-parse", "HEAD"])?.trim().to_owned())
    }

    /// `ref:path` içeriği; dosya o ref'te yoksa `None`.
    pub fn show_file(&self, rev: &str, path: &str) -> Result<Option<Vec<u8>>, GitError> {
        let spec = format!("{rev}:{path}");
        match self.run_bytes(&["show", &spec]) {
            Ok(b) => Ok(Some(b)),
            Err(GitError::Failed { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Çalışma ağacının tamamını (izlenmeyen dosyalar dahil, .gitignore'a uyarak)
    /// geçici bir index'e alır. Kullanıcının index'i değişmez.
    pub fn temp_index_of_worktree(&self) -> Result<TempIndex, GitError> {
        let dir = std::env::temp_dir().join(format!("qa-index-{}-{}", std::process::id(), next_seq()));
        let real = self.run(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
        let real = PathBuf::from(real.trim());
        if real.exists() {
            std::fs::copy(&real, &dir)?;
        }
        let ix = TempIndex { path: dir };
        self.with_index(&ix.path).run(&["add", "-A", "--", "."])?;
        Ok(ix)
    }

    pub fn path_exists_at(&self, rev: &str, path: &str) -> Result<bool, GitError> {
        let spec = format!("{rev}:{path}");
        Ok(self.run(&["cat-file", "-e", &spec]).is_ok())
    }
}

/// Drop'ta silinen geçici index dosyası.
#[derive(Debug)]
pub struct TempIndex {
    pub path: PathBuf,
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn next_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}
