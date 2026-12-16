//! Depolar arası etki (platform §6.1.4): bir kütüphane deposundaki değişiklik, onu kullanan diğer
//! depolarda hangi dosyaları etkiler?
//!
//! 1. Kütüphanenin yayımlanan kimliği manifestlerden okunur: `package.json` `name` (npm),
//!    `pyproject.toml` proje adı (Python import adı), `go.mod` `module`, `Cargo.toml` paket adı.
//! 2. Değişen dosyalar o kimliğin modül yollarına çevrilir (ör. `src/pay/card.ts` →
//!    `@acme/pay/pay/card`, `acme_pay/card.py` → `acme_pay.card`, `card/card.go` → `<module>/card`).
//! 3. Tüketici depolardaki import'lar okunur: değişen modülü doğrudan import eden dosya **doğrudan**,
//!    yalnızca paketi import eden dosya **paket** düzeyinde etkilenmiş sayılır.
//!
//! Eşleme sözdizimseldir (import yolları); yeniden dışa aktarma ve dinamik import görülmez. Sonuç
//! bir alt sınırdır ve tavsiye niteliğindedir: gate kararına girmez.

use crate::{Parser, lang_of, repo_files};
use regex::Regex;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    /// `npm`, `python`, `go`, `cargo`.
    pub ecosystem: &'static str,
    /// Import'larda görünen ad (`@acme/pay`, `acme_pay`, `github.com/acme/pay`, `acme_pay`).
    pub import_name: String,
    /// Değişen dosyalara karşılık gelen tam modül yolları.
    pub changed_modules: Vec<String>,
}

impl Package {
    fn sep(&self) -> &'static str {
        match self.ecosystem {
            "python" => ".",
            "cargo" => "::",
            _ => "/",
        }
    }

    /// Import bu pakete mi ait; aitse doğrudan (değişen modül) mi.
    fn matches(&self, spec: &str) -> Option<bool> {
        let sep = self.sep();
        let own = spec == self.import_name || spec.starts_with(&format!("{}{sep}", self.import_name));
        if !own {
            return None;
        }
        Some(self.changed_modules.iter().any(|m| spec == m || spec.starts_with(&format!("{m}{sep}"))))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Use {
    pub file: String,
    pub line: u32,
    pub import: String,
    /// Değişen modülü doğrudan import ediyor.
    pub direct: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsumerImpact {
    pub repo: String,
    pub uses: Vec<Use>,
}

fn field(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    #[allow(clippy::unwrap_used)] // sabit kalıp
    let kv = Regex::new(&format!(r#"^\s*{key}\s*=\s*["']([^"']+)["']"#)).unwrap();
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            inside = t == format!("[{section}]");
            continue;
        }
        if inside && let Some(c) = kv.captures(l) {
            return Some(c[1].to_owned());
        }
    }
    None
}

fn strip_ext(p: &str) -> &str {
    p.rsplit_once('.').map_or(p, |(a, _)| a)
}

/// Kütüphane deposunun paketleri ve değişen dosyalara karşılık gelen modüller.
pub fn packages(root: &Path, changed: &[String]) -> Vec<Package> {
    let read = |f: &str| std::fs::read_to_string(root.join(f)).ok();
    let mut out = vec![];
    if let Some(name) = read("package.json")
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["name"].as_str().map(str::to_owned))
    {
        let modules = changed
            .iter()
            .filter(|c| lang_of(c) == Some(crate::Lang::Js) && !c.contains("test"))
            .map(|c| {
                let rel = ["src/", "lib/", "dist/"].iter().find_map(|p| c.strip_prefix(p)).unwrap_or(c);
                let m = strip_ext(rel);
                let m = m.strip_suffix("/index").unwrap_or(m);
                if m == "index" { name.clone() } else { format!("{name}/{m}") }
            })
            .collect();
        out.push(Package { ecosystem: "npm", import_name: name, changed_modules: modules });
    }
    if let Some(t) = read("pyproject.toml")
        && let Some(name) = field(&t, "project", "name").or_else(|| field(&t, "tool.poetry", "name"))
    {
        let import = name.to_ascii_lowercase().replace(['-', '.'], "_");
        let modules = changed
            .iter()
            .filter(|c| c.ends_with(".py"))
            .filter_map(|c| {
                let rel = c.strip_prefix("src/").unwrap_or(c);
                let m = strip_ext(rel).replace('/', ".");
                let m = m.strip_suffix(".__init__").map(str::to_owned).unwrap_or(m);
                (m == import || m.starts_with(&format!("{import}."))).then_some(m)
            })
            .collect();
        out.push(Package { ecosystem: "python", import_name: import, changed_modules: modules });
    }
    if let Some(t) = read("go.mod")
        && let Some(module) = t.lines().find_map(|l| l.trim().strip_prefix("module ").map(|m| m.trim().to_owned()))
    {
        let mut modules: Vec<String> = changed
            .iter()
            .filter(|c| c.ends_with(".go") && !c.ends_with("_test.go"))
            .map(|c| match Path::new(c).parent().map(|p| p.to_string_lossy().replace('\\', "/")) {
                Some(d) if !d.is_empty() => format!("{module}/{d}"),
                _ => module.clone(),
            })
            .collect();
        modules.dedup();
        out.push(Package { ecosystem: "go", import_name: module, changed_modules: modules });
    }
    if let Some(t) = read("Cargo.toml")
        && let Some(name) = field(&t, "package", "name")
    {
        let krate = name.replace('-', "_");
        let modules = changed
            .iter()
            .filter_map(|c| c.strip_prefix("src/").filter(|r| r.ends_with(".rs")))
            .map(|r| {
                let m = strip_ext(r);
                let m = m.strip_suffix("/mod").unwrap_or(m);
                if m == "lib" { krate.clone() } else { format!("{krate}::{}", m.replace('/', "::")) }
            })
            .collect();
        out.push(Package { ecosystem: "cargo", import_name: krate, changed_modules: modules });
    }
    out
}

/// Tüketici deposunda paketleri import eden dosyalar.
pub fn consumer_impact(pkgs: &[Package], consumer: &Path) -> ConsumerImpact {
    let parser = Parser::new();
    let mut uses = vec![];
    for f in repo_files(consumer).iter().filter(|f| lang_of(f).is_some()) {
        let p = consumer.join(f);
        if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(true) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for i in parser.imports(f, &text) {
            if let Some(direct) = pkgs.iter().find_map(|k| k.matches(&i.spec)) {
                uses.push(Use { file: f.clone(), line: i.line, import: i.spec.clone(), direct });
            }
        }
    }
    uses.sort_by(|a, b| b.direct.cmp(&a.direct).then(a.file.cmp(&b.file)).then(a.line.cmp(&b.line)));
    ConsumerImpact { repo: consumer.to_string_lossy().into_owned(), uses }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (p, c) in files {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, c).unwrap();
        }
        assert!(std::process::Command::new("git").arg("-C").arg(d.path()).args(["init", "-q"]).status().unwrap().success());
        d
    }

    #[test]
    fn library_changes_are_traced_into_consumer_repositories() {
        let lib = repo(&[
            ("package.json", r#"{"name": "@acme/pay"}"#),
            ("pyproject.toml", "[project]\nname = \"acme-pay\"\n"),
            ("go.mod", "module github.com/acme/pay\n\ngo 1.22\n"),
            ("Cargo.toml", "[package]\nname = \"acme-pay\"\nversion = \"0.1.0\"\n"),
        ]);
        let changed: Vec<String> = ["src/card.ts", "src/index.ts", "acme_pay/card.py", "card/card.go", "card/card_test.go", "src/card.rs"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let pkgs = packages(lib.path(), &changed);
        let by = |e: &str| pkgs.iter().find(|p| p.ecosystem == e).unwrap();
        assert_eq!(by("npm").changed_modules, ["@acme/pay/card", "@acme/pay"]);
        assert_eq!(by("python").changed_modules, ["acme_pay.card"]);
        assert_eq!(by("go").changed_modules, ["github.com/acme/pay/card"]);
        assert_eq!(by("cargo").changed_modules, ["acme_pay::card"]);

        let app = repo(&[
            ("web/checkout.ts", "import { charge } from '@acme/pay/card';\nimport x from 'lodash';\n"),
            ("web/util.ts", "import { fmt } from '@acme/payments';\n"),
            ("api/billing.py", "from acme_pay.card import charge\nimport acme_pay\n"),
            ("svc/main.go", "package main\n\nimport (\n\t\"fmt\"\n\t\"github.com/acme/pay/ledger\"\n)\n"),
            ("rs/src/main.rs", "use acme_pay::card::Card;\nuse serde::Serialize;\n"),
        ]);
        let only_card = vec![Package { changed_modules: vec!["@acme/pay/card".into()], ..by("npm").clone() }];
        let c = consumer_impact(&only_card, app.path());
        assert_eq!(c.uses.len(), 1, "@acme/payments is a different package");
        assert!(c.uses[0].direct);

        let c = consumer_impact(&pkgs, app.path());
        let seen: Vec<(&str, bool)> = c.uses.iter().map(|u| (u.file.as_str(), u.direct)).collect();
        assert_eq!(
            seen,
            [
                ("api/billing.py", true),
                ("rs/src/main.rs", true),
                ("web/checkout.ts", true),
                ("api/billing.py", false),
                ("svc/main.go", false)
            ]
        );
    }
}
