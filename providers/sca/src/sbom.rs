//! Lockfile'lardan bileşen envanteri ve CycloneDX 1.5 SBOM'u.
//!
//! Dış araç gerektirmez: desteklenen lockfile'lar doğrudan ayrıştırılır. Çıktı deterministiktir
//! (bileşenler purl'e göre sıralı); `serialNumber` ve zaman damgası dışında aynı girdi aynı SBOM'u verir.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Component {
    pub ecosystem: &'static str,
    pub name: String,
    pub version: String,
    /// Bileşenin bulunduğu lockfile (köke göre).
    pub source: String,
}

impl Component {
    pub fn purl(&self) -> String {
        let (ty, name) = match self.ecosystem {
            "npm" => ("npm", self.name.replacen('@', "%40", 1)),
            "PyPI" => ("pypi", self.name.to_lowercase().replace('_', "-")),
            "Go" => ("golang", self.name.clone()),
            "crates.io" => ("cargo", self.name.clone()),
            other => (other, self.name.clone()),
        };
        format!("pkg:{ty}/{name}@{}", self.version)
    }
}

/// Lockfile içeriğinden (ad, sürüm) çiftleri.
type Parser = fn(&str) -> Vec<(String, String)>;

/// Desteklenen lockfile adları, ekosistemleri ve ayrıştırıcıları.
const PARSERS: &[(&str, &str, Parser)] = &[
    ("Cargo.lock", "crates.io", cargo_lock),
    ("package-lock.json", "npm", npm_lock),
    ("npm-shrinkwrap.json", "npm", npm_lock),
    ("poetry.lock", "PyPI", toml_packages),
    ("uv.lock", "PyPI", uv_lock),
    ("Pipfile.lock", "PyPI", pipfile_lock),
    ("requirements.txt", "PyPI", requirements),
    ("go.mod", "Go", go_mod),
];

pub fn is_supported(file_name: &str) -> bool {
    PARSERS.iter().any(|(n, ..)| *n == file_name)
}

/// Tek bir lockfile içeriğini ayrıştırır.
pub fn parse_lockfile(rel_path: &str, content: &str) -> Option<Vec<Component>> {
    let name = Path::new(rel_path).file_name()?.to_str()?;
    let (_, eco, parse) = PARSERS.iter().find(|(n, ..)| *n == name)?;
    Some(
        parse(content)
            .into_iter()
            .map(|(name, version)| Component { ecosystem: eco, name, version, source: rel_path.to_owned() })
            .collect(),
    )
}

/// Projenin kendi paketleri (workspace üyeleri) bağımlılık değildir.
fn cargo_lock(s: &str) -> Vec<(String, String)> {
    toml_blocks(s).into_iter().filter(|(_, _, src)| src.is_some()).map(|(n, v, _)| (n, v)).collect()
}

fn uv_lock(s: &str) -> Vec<(String, String)> {
    toml_blocks(s)
        .into_iter()
        .filter(|(_, _, src)| !src.as_deref().is_some_and(|x| x.contains("editable") || x.contains("virtual")))
        .map(|(n, v, _)| (n, v))
        .collect()
}

fn toml_packages(s: &str) -> Vec<(String, String)> {
    toml_blocks(s).into_iter().map(|(n, v, _)| (n, v)).collect()
}

type Block = (Option<String>, Option<String>, Option<String>);

/// `[[package]]` blokları (Cargo.lock, poetry.lock, uv.lock): ad, sürüm, kaynak.
fn toml_blocks(s: &str) -> Vec<(String, String, Option<String>)> {
    let mut out = vec![];
    let mut cur: Block = (None, None, None);
    let mut in_pkg = false;
    let flush = |cur: &mut Block, out: &mut Vec<(String, String, Option<String>)>| {
        if let (Some(n), Some(v)) = (cur.0.take(), cur.1.take()) {
            out.push((n, v, cur.2.take()));
        }
        *cur = (None, None, None);
    };
    for line in s.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            flush(&mut cur, &mut out);
            in_pkg = t == "[[package]]";
            continue;
        }
        if !in_pkg {
            continue;
        }
        let value = |k: &str| {
            t.strip_prefix(k).map(str::trim_start).and_then(|r| r.strip_prefix('=')).map(|r| r.trim().trim_matches('"').to_owned())
        };
        if let Some(v) = value("name") {
            cur.0 = Some(v);
        } else if let Some(v) = value("version") {
            cur.1 = Some(v);
        } else if let Some(v) = value("source") {
            cur.2 = Some(v);
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// package-lock.json v1 (`dependencies`) ve v2/v3 (`packages`).
fn npm_lock(s: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<Value>(s) else { return vec![] };
    let mut out = vec![];
    if let Some(pkgs) = v.get("packages").and_then(Value::as_object) {
        for (k, p) in pkgs {
            // Kök paket ("") ve workspace bağlantıları envanterin parçası değil.
            if k.is_empty() || p.get("link").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| k.rsplit("node_modules/").next().unwrap_or(k).to_owned());
            if let Some(ver) = p.get("version").and_then(Value::as_str) {
                out.push((name, ver.to_owned()));
            }
        }
    } else if let Some(deps) = v.get("dependencies").and_then(Value::as_object) {
        fn walk(deps: &serde_json::Map<String, Value>, out: &mut Vec<(String, String)>) {
            for (name, d) in deps {
                if let Some(ver) = d.get("version").and_then(Value::as_str) {
                    out.push((name.clone(), ver.to_owned()));
                }
                if let Some(sub) = d.get("dependencies").and_then(Value::as_object) {
                    walk(sub, out);
                }
            }
        }
        walk(deps, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn pipfile_lock(s: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<Value>(s) else { return vec![] };
    let mut out = vec![];
    for section in ["default", "develop"] {
        for (name, p) in v.get(section).and_then(Value::as_object).into_iter().flatten() {
            if let Some(ver) = p.get("version").and_then(Value::as_str) {
                out.push((name.clone(), ver.trim_start_matches("==").to_owned()));
            }
        }
    }
    out
}

/// Yalnızca sabitlenmiş (`==`) gereksinimler; aralıklar bir sürüme karşılık gelmez.
fn requirements(s: &str) -> Vec<(String, String)> {
    s.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty() && !l.starts_with('-'))
        .filter_map(|l| {
            let (name, ver) = l.split_once("==")?;
            let name = name.split('[').next().unwrap_or(name).trim();
            let ver = ver.split([';', ' ', ',']).next().unwrap_or("").trim();
            (!name.is_empty() && !ver.is_empty()).then(|| (name.to_owned(), ver.to_owned()))
        })
        .collect()
}

fn go_mod(s: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut in_block = false;
    for line in s.lines() {
        let t = line.split("//").next().unwrap_or("").trim();
        if t == "require (" {
            in_block = true;
            continue;
        }
        if in_block && t == ")" {
            in_block = false;
            continue;
        }
        let spec = if in_block { Some(t) } else { t.strip_prefix("require ") };
        if let Some(spec) = spec {
            let mut it = spec.split_whitespace();
            if let (Some(m), Some(v)) = (it.next(), it.next()) {
                out.push((m.to_owned(), v.to_owned()));
            }
        }
    }
    out
}

/// Depodaki lockfile'lar (git'in izlediği dosyalar; vendor/node_modules hariç).
pub fn lockfiles(root: &Path) -> Vec<String> {
    let Ok(out) = std::process::Command::new("git").args(["ls-files", "-z"]).current_dir(root).output() else { return vec![] };
    let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|p| !p.is_empty())
        .filter(|p| !p.split('/').any(|seg| seg == "node_modules" || seg == "vendor"))
        .filter(|p| Path::new(p).file_name().and_then(|n| n.to_str()).is_some_and(is_supported))
        .map(str::to_owned)
        .collect();
    v.sort();
    v
}

/// Depodaki bütün bileşenler (aynı purl tekilleştirilir; kaynak lockfile'lar birleştirilir).
pub fn inventory(root: &Path) -> Vec<(Component, Vec<String>)> {
    let mut by_purl: BTreeMap<String, (Component, Vec<String>)> = BTreeMap::new();
    for rel in lockfiles(root) {
        let Ok(content) = std::fs::read_to_string(root.join(&rel)) else { continue };
        for c in parse_lockfile(&rel, &content).unwrap_or_default() {
            by_purl.entry(c.purl()).and_modify(|e| e.1.push(rel.clone())).or_insert_with(|| (c, vec![rel.clone()]));
        }
    }
    by_purl.into_values().collect()
}

/// CycloneDX 1.5 JSON.
pub fn cyclonedx(root: &Path, tool_version: &str) -> Value {
    let name = std::fs::canonicalize(root)
        .ok()
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".into());
    let components: Vec<Value> = inventory(root)
        .into_iter()
        .map(|(c, sources)| {
            json!({
                "type": "library",
                "bom-ref": c.purl(),
                "name": c.name,
                "version": c.version,
                "purl": c.purl(),
                "properties": sources.iter().map(|s| json!({"name": "qualityagent:lockfile", "value": s})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let ts = time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default();
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": format!("urn:uuid:{}", uuid::Uuid::new_v4()),
        "version": 1,
        "metadata": {
            "timestamp": ts,
            "tools": { "components": [{ "type": "application", "name": "qualityagent", "version": tool_version }] },
            "component": { "type": "application", "bom-ref": "root", "name": name },
        },
        "components": components,
    })
}

pub fn root_of(path: &Path) -> PathBuf {
    std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .unwrap_or_else(|| path.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_lockfile_format() {
        let cargo = "version = 4\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\nsource = \"registry\"\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n\n[metadata]\nx = 1\n";
        // Workspace üyesi (`source` yok) envantere girmez.
        assert_eq!(
            parse_lockfile("Cargo.lock", cargo).unwrap().iter().map(Component::purl).collect::<Vec<_>>(),
            ["pkg:cargo/serde@1.0.200"]
        );
        let uv = "[[package]]\nname = \"demo\"\nversion = \"0.1.0\"\nsource = { editable = \".\" }\n\n[[package]]\nname = \"Jinja2\"\nversion = \"3.1.2\"\nsource = { registry = \"https://pypi.org/simple\" }\n";
        assert_eq!(parse_lockfile("uv.lock", uv).unwrap().iter().map(Component::purl).collect::<Vec<_>>(), ["pkg:pypi/jinja2@3.1.2"]);

        let npm3 = r#"{"lockfileVersion":3,"packages":{"":{"name":"demo"},"node_modules/@babel/core":{"version":"7.1.0"},"node_modules/a/node_modules/lodash":{"version":"4.17.15"},"packages/x":{"link":true}}}"#;
        let p: Vec<_> = parse_lockfile("web/package-lock.json", npm3).unwrap().iter().map(Component::purl).collect();
        assert_eq!(p, ["pkg:npm/%40babel/core@7.1.0", "pkg:npm/lodash@4.17.15"]);
        let npm1 = r#"{"lockfileVersion":1,"dependencies":{"a":{"version":"1.0.0","dependencies":{"b":{"version":"2.0.0"}}}}}"#;
        assert_eq!(parse_lockfile("package-lock.json", npm1).unwrap().len(), 2);

        let req = "# comment\nDjango==4.2.1  # pinned\nrequests[socks]==2.31.0 ; python_version > '3'\nflask>=2\n-r other.txt\n";
        let p: Vec<_> = parse_lockfile("requirements.txt", req).unwrap().iter().map(Component::purl).collect();
        assert_eq!(p, ["pkg:pypi/django@4.2.1", "pkg:pypi/requests@2.31.0"]);

        let gomod = "module x\n\ngo 1.22\n\nrequire (\n\tgithub.com/a/b v1.2.3\n\tgolang.org/x/net v0.20.0 // indirect\n)\nrequire github.com/c/d v0.1.0\n";
        assert_eq!(parse_lockfile("go.mod", gomod).unwrap().len(), 3);

        let pipfile = r#"{"default":{"urllib3":{"version":"==1.26.5"}},"develop":{"pytest":{"version":"==8.0.0"}}}"#;
        assert_eq!(parse_lockfile("Pipfile.lock", pipfile).unwrap()[0].purl(), "pkg:pypi/urllib3@1.26.5");

        assert!(parse_lockfile("src/main.rs", "").is_none());
    }
}
