//! Bağımlılık manifest'lerinden doğrudan bağımlılık adları. Yalnızca registry'den gelen paketler
//! sayılır; yerel yol, git ve workspace bağımlılıkları kabul kontrolünün konusu değildir.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ecosystem {
    Npm,
    PyPi,
    Crates,
    Go,
}

impl Ecosystem {
    pub fn key(self) -> &'static str {
        match self {
            Ecosystem::Npm => "npm",
            Ecosystem::PyPi => "pypi",
            Ecosystem::Crates => "crates",
            Ecosystem::Go => "go",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ecosystem::Npm => "npm",
            Ecosystem::PyPi => "PyPI",
            Ecosystem::Crates => "crates.io",
            Ecosystem::Go => "the Go module proxy",
        }
    }
}

/// Dosya adına göre manifest türü.
pub fn ecosystem_of(path: &str) -> Option<Ecosystem> {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "package.json" => Some(Ecosystem::Npm),
        "pyproject.toml" => Some(Ecosystem::PyPi),
        "Cargo.toml" => Some(Ecosystem::Crates),
        "go.mod" => Some(Ecosystem::Go),
        n if n.starts_with("requirements") && n.ends_with(".txt") => Some(Ecosystem::PyPi),
        _ => None,
    }
}

/// PEP 503 adı: küçük harf, `-`, `_`, `.` dizileri tek `-`.
pub fn pep503(name: &str) -> String {
    let mut out = String::new();
    let mut sep = false;
    for c in name.trim().chars() {
        if matches!(c, '-' | '_' | '.') {
            sep = true;
        } else {
            if sep && !out.is_empty() {
                out.push('-');
            }
            sep = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

pub fn parse(eco: Ecosystem, path: &str, text: &str) -> BTreeSet<String> {
    match eco {
        Ecosystem::Npm => npm(text),
        Ecosystem::PyPi if path.ends_with(".txt") => requirements(text),
        Ecosystem::PyPi => pyproject(text),
        Ecosystem::Crates => cargo(text),
        Ecosystem::Go => gomod(text),
    }
}

fn npm(text: &str) -> BTreeSet<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return BTreeSet::new() };
    let mut out = BTreeSet::new();
    for section in ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"] {
        let Some(m) = v.get(section).and_then(|d| d.as_object()) else { continue };
        for (name, spec) in m {
            let spec = spec.as_str().unwrap_or("");
            let local =
                ["file:", "link:", "workspace:", "portal:", "git", "github:", "http:", "https:"].iter().any(|p| spec.starts_with(p))
                    || spec.contains("://");
            // `npm:gerçek-ad@sürüm` takma adı gerçek paketi getirir.
            if let Some(alias) = spec.strip_prefix("npm:") {
                let real = alias.rsplit_once('@').filter(|(n, _)| !n.is_empty()).map_or(alias, |(n, _)| n);
                out.insert(real.to_owned());
            } else if !local {
                out.insert(name.clone());
            }
        }
    }
    out
}

/// `ad[extra]>=1; işaret` → `ad`.
fn requirement_name(spec: &str) -> Option<String> {
    let s = spec.trim();
    if s.is_empty() || s.starts_with('-') || s.starts_with('#') || s.contains("://") || s.starts_with('.') || s.starts_with('/') {
        return None;
    }
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).unwrap_or(s.len());
    let name = &s[..end];
    // `ad @ https://…` doğrudan URL bağımlılığıdır.
    if s[end..].trim_start().starts_with('@') {
        return None;
    }
    (!name.is_empty()).then(|| pep503(name))
}

fn requirements(text: &str) -> BTreeSet<String> {
    text.lines().filter_map(|l| requirement_name(l.split(" #").next().unwrap_or(l))).collect()
}

/// Basit TOML okuma: tablo başlığı ve `anahtar = değer` satırları. Manifest'lerdeki bağımlılık
/// listeleri için yeterlidir; tam TOML ayrıştırıcısı değildir.
fn table_of(line: &str) -> Option<String> {
    let t = line.trim();
    (t.starts_with('[') && t.ends_with(']')).then(|| t.trim_matches(|c| c == '[' || c == ']').trim().to_owned())
}

fn key_of(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=')?;
    let k = k.trim().trim_matches('"');
    (!k.is_empty() && !k.starts_with('#')).then_some((k, v.trim()))
}

fn quoted(s: &str) -> Vec<String> {
    s.split(['"', '\'']).skip(1).step_by(2).map(str::to_owned).collect()
}

fn pyproject(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut table = String::new();
    let mut in_array = false;
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("");
        if in_array {
            out.extend(quoted(l).iter().filter_map(|s| requirement_name(s)));
            if l.contains(']') {
                in_array = false;
            }
            continue;
        }
        if let Some(t) = table_of(l) {
            table = t;
            continue;
        }
        let Some((k, v)) = key_of(l) else { continue };
        let pep621 = (table == "project" && k == "dependencies") || table == "project.optional-dependencies";
        let dependency_groups = table == "dependency-groups";
        if (pep621 || dependency_groups) && v.starts_with('[') {
            out.extend(quoted(v).iter().filter_map(|s| requirement_name(s)));
            in_array = !v.contains(']');
        } else if (table == "tool.poetry.dependencies" || (table.starts_with("tool.poetry.group.") && table.ends_with(".dependencies")))
            && k != "python"
            && !v.contains("path")
            && !v.contains("git")
            && !v.contains("url")
        {
            out.insert(pep503(k));
        }
    }
    out
}

fn is_cargo_dep_table(t: &str) -> bool {
    let last = t.rsplit('.').next().unwrap_or(t);
    matches!(last, "dependencies" | "dev-dependencies" | "build-dependencies")
}

fn cargo(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut table = String::new();
    // `[dependencies.ad]` tablosu: ad ve tablo içeriği (yerel mi, yeniden adlandırma var mı).
    let mut sub: Option<(String, String)> = None;
    let flush = |sub: &mut Option<(String, String)>, out: &mut BTreeSet<String>| {
        if let Some((name, body)) = sub.take()
            && let Some(real) = cargo_entry(&name, &body)
        {
            out.insert(real);
        }
    };
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("");
        if let Some(t) = table_of(l) {
            flush(&mut sub, &mut out);
            table = t.clone();
            if let Some((parent, name)) = t.rsplit_once('.')
                && is_cargo_dep_table(parent)
            {
                sub = Some((name.trim_matches('"').to_owned(), String::new()));
            }
            continue;
        }
        if let Some((_, body)) = sub.as_mut() {
            body.push_str(l);
            body.push('\n');
            continue;
        }
        if !is_cargo_dep_table(&table) {
            continue;
        }
        if let Some((k, v)) = key_of(l) {
            // Noktalı anahtar: `ad.workspace = true`, `ad.version = "1"`.
            let (name, spec) = match k.split_once('.') {
                Some((n, sub)) => (n, format!("{sub} = {v}")),
                None => (k, v.to_owned()),
            };
            if let Some(real) = cargo_entry(name, &spec) {
                out.insert(real);
            }
        }
    }
    flush(&mut sub, &mut out);
    out
}

/// Tek bir Cargo bağımlılığı → registry'deki gerçek ad (yerel, git ya da workspace ise `None`).
fn cargo_entry(name: &str, spec: &str) -> Option<String> {
    let has = |k: &str| spec.split([',', '{', '}', '\n']).any(|p| p.split_once('=').is_some_and(|(a, _)| a.trim() == k));
    if has("path") || has("git") || has("workspace") {
        return None;
    }
    let package = spec
        .split([',', '{', '}', '\n'])
        .find_map(|p| p.split_once('=').filter(|(a, _)| a.trim() == "package").map(|(_, b)| b.trim().trim_matches('"').to_owned()));
    Some(package.unwrap_or_else(|| name.to_owned()))
}

fn gomod(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut block = false;
    for line in text.lines() {
        let l = line.split("//").next().unwrap_or("").trim();
        if block {
            if l.starts_with(')') {
                block = false;
            } else if let Some(m) = l.split_whitespace().next() {
                out.insert(m.to_owned());
            }
            continue;
        }
        if l == "require (" || l == "require(" {
            block = true;
        } else if let Some(rest) = l.strip_prefix("require ")
            && let Some(m) = rest.split_whitespace().next()
        {
            out.insert(m.to_owned());
        }
    }
    out
}

/// Manifest'te adın geçtiği ilk satır (1 tabanlı).
pub fn line_of(text: &str, name: &str) -> Option<u32> {
    text.lines().position(|l| l.contains(name)).map(|i| i as u32 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn package_json_counts_registry_packages_only() {
        let t = r#"{"dependencies":{"express":"^4","local":"file:../x","gh":"github:a/b","alias":"npm:left-pad@1.3.0"},
                    "devDependencies":{"@types/node":"20","ws":"workspace:*"}}"#;
        assert_eq!(npm(t), set(&["@types/node", "express", "left-pad"]));
    }

    #[test]
    fn python_manifests() {
        let req = "Requests[socks]>=2 ; python_version>'3'\n-r base.txt\n# c\nflask_cors==1\npkg @ https://x/y.whl\n./local\n";
        assert_eq!(requirements(req), set(&["flask-cors", "requests"]));
        let py = "[project]\nname = \"x\"\ndependencies = [\n  \"httpx>=0.27\",\n  'pydantic',\n]\n[project.optional-dependencies]\ndev = [\"pytest\"]\n[tool.poetry.dependencies]\npython = \"^3.11\"\nDjango = \"^5\"\nmine = { path = \"../mine\" }\n";
        assert_eq!(pyproject(py), set(&["django", "httpx", "pydantic", "pytest"]));
    }

    #[test]
    fn cargo_toml_tables_renames_and_local_paths() {
        let t = "[package]\nname = \"x\"\n[dependencies]\nserde = \"1\"\nmine = { path = \"../mine\" }\nshared.workspace = true\nyaml = { package = \"serde_yaml\", version = \"0.9\" }\n[dev-dependencies.tempfile]\nversion = \"3\"\n[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n[workspace.dependencies]\nanyhow = \"1\"\n";
        assert_eq!(cargo(t), set(&["anyhow", "libc", "serde", "serde_yaml", "tempfile"]));
    }

    #[test]
    fn go_mod_requires() {
        let t = "module x\n\nrequire github.com/pkg/errors v0.9.1\nrequire (\n\tgolang.org/x/sync v0.7.0 // indirect\n\tgithub.com/Masterminds/semver/v3 v3.2.1\n)\n";
        assert_eq!(gomod(t), set(&["github.com/Masterminds/semver/v3", "github.com/pkg/errors", "golang.org/x/sync"]));
    }

    #[test]
    fn manifest_detection() {
        assert_eq!(ecosystem_of("web/package.json"), Some(Ecosystem::Npm));
        assert_eq!(ecosystem_of("requirements-dev.txt"), Some(Ecosystem::PyPi));
        assert_eq!(ecosystem_of("package-lock.json"), None);
        assert_eq!(pep503("Flask__Cors.x"), "flask-cors-x");
    }
}
