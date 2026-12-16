//! Değişiklik etki grafiği ve regresyon seçimi (platform Faz 6).
//!
//! - [`Parser`]: JS/TS, Python, Java/Kotlin/Scala, Go, Rust ve C# import'larını okur.
//! - [`Graph`]: depodaki dosyaların import'larını depo yollarına çözer ve ters bağımlılık grafiği
//!   kurar. Göreli JS/TS import'ları uzantı ve `index` dosyalarıyla, Python modülleri (göreli ve
//!   mutlak) `.py`/`__init__.py` ile, Java/Kotlin sınıfları paket yoluyla, Go paketleri `go.mod`
//!   modül yoluyla çözülür.
//! - [`Graph::impact`]: değişen dosyalardan geriye doğru bütün etkilenen dosyalar ve testler.
//!
//! Çözülemeyen import (paket, dinamik yol) grafiğe girmez: etki analizi bir alt sınırdır. Bu yüzden
//! regresyon seçimi yalnızca hızlandırma içindir; CI'da tam test seti çalıştırılmalıdır.

pub mod consumers;

use globset::{Glob, GlobSet, GlobSetBuilder};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Js,
    Python,
    Jvm,
    Go,
    Rust,
    CSharp,
}

pub fn lang_of(path: &str) -> Option<Lang> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte" => Lang::Js,
        "py" => Lang::Python,
        "java" | "kt" | "kts" | "scala" | "groovy" => Lang::Jvm,
        "go" => Lang::Go,
        "rs" => Lang::Rust,
        "cs" => Lang::CSharp,
        _ => return None,
    })
}

/// `dir` + göreli yol → normalize depo yolu (`..` kökten çıkarsa `None`).
pub fn resolve(dir: &Path, spec: &str) -> Option<String> {
    let mut out = PathBuf::new();
    for c in dir.join(spec).components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::ParentDir if !out.pop() => return None,
            _ => {}
        }
    }
    Some(out.to_string_lossy().replace('\\', "/"))
}

/// Bir import: satır, yazıldığı biçim, depo yolu (göreli ise, uzantısız olabilir).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub line: u32,
    pub spec: String,
    pub path: Option<String>,
}

pub struct Parser {
    patterns: Vec<(Lang, Regex)>,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    #[allow(clippy::unwrap_used)] // sabit, testli kalıplar
    pub fn new() -> Self {
        let re = |s: &str| Regex::new(s).unwrap();
        Self {
            patterns: vec![
                (Lang::Js, re(r#"(?:^|[^\w$.])(?:import|export)\s[^'"`;]*?\bfrom\s*['"]([^'"]+)['"]"#)),
                (Lang::Js, re(r#"(?:^|[^\w$.])import\s*['"]([^'"]+)['"]"#)),
                (Lang::Js, re(r#"(?:^|[^\w$.])(?:require|import)\s*\(\s*['"]([^'"]+)['"]\s*\)"#)),
                (Lang::Python, re(r"^\s*from\s+([.\w]+)\s+import\b")),
                (Lang::Python, re(r"^\s*import\s+([\w.]+(?:\s*,\s*[\w.]+)*)")),
                (Lang::Jvm, re(r"^\s*import\s+(?:static\s+)?([\w.]+(?:\.\*)?)")),
                (Lang::Go, re(r#"^\s*(?:import\s+)?(?:[\w.]+\s+)?"([^"]+)"\s*$"#)),
                (Lang::Rust, re(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([\w:]+)")),
                (Lang::CSharp, re(r"^\s*(?:global\s+)?using\s+(?:static\s+)?([\w.]+)\s*;")),
            ],
        }
    }

    /// Bir dosyanın import'ları.
    pub fn imports(&self, path: &str, text: &str) -> Vec<Import> {
        let Some(lang) = lang_of(path) else { return vec![] };
        let dir = Path::new(path).parent().unwrap_or(Path::new(""));
        let mut out = vec![];
        let mut in_go_block = false;
        for (i, raw) in text.lines().enumerate() {
            let line = (i + 1) as u32;
            let l = raw.trim_end();
            if lang == Lang::Go {
                // Go: `import (` … `)` bloğu dışında tek başına bir dize import değildir.
                let t = l.trim();
                if t.starts_with("import (") {
                    in_go_block = true;
                    continue;
                }
                if in_go_block && t == ")" {
                    in_go_block = false;
                    continue;
                }
                if !in_go_block && !t.starts_with("import ") {
                    continue;
                }
            }
            for (pl, re) in &self.patterns {
                if *pl != lang {
                    continue;
                }
                for c in re.captures_iter(l) {
                    let specs: Vec<String> = if lang == Lang::Python && !c[0].trim_start().starts_with("from") {
                        c[1].split(',').map(|s| s.trim().to_owned()).collect()
                    } else {
                        vec![c[1].to_owned()]
                    };
                    for spec in specs {
                        let path = match lang {
                            Lang::Js if spec.starts_with('.') => resolve(dir, &spec),
                            Lang::Python if spec.starts_with('.') => {
                                // from ..a.b import c → üst dizin sayısı nokta sayısı - 1.
                                let dots = spec.chars().take_while(|c| *c == '.').count();
                                let rest = spec[dots..].replace('.', "/");
                                let up = "../".repeat(dots.saturating_sub(1));
                                resolve(dir, &format!("./{up}{rest}"))
                            }
                            _ => None,
                        };
                        out.push(Import { line, spec, path });
                    }
                }
            }
        }
        out.sort_by(|a, b| (a.line, &a.spec).cmp(&(b.line, &b.spec)));
        out.dedup();
        out
    }
}

/// Varsayılan test dosyası kalıpları.
pub const DEFAULT_TEST_GLOBS: &[&str] = &[
    "**/*.test.*",
    "**/*.spec.*",
    "**/__tests__/**",
    "**/test_*.py",
    "**/*_test.py",
    "**/*_test.go",
    "**/*Test.java",
    "**/*Tests.java",
    "**/*Test.kt",
    "**/*Tests.cs",
    "tests/**",
    "test/**",
];

pub fn test_set(globs: &[String]) -> GlobSet {
    let mut b = GlobSetBuilder::new();
    let defaults: Vec<String> = DEFAULT_TEST_GLOBS.iter().map(|s| (*s).to_owned()).collect();
    for g in if globs.is_empty() { &defaults } else { globs } {
        if let Ok(g) = Glob::new(g) {
            b.add(g);
        }
    }
    b.build().unwrap_or_else(|_| GlobSet::empty())
}

#[derive(Debug, Default)]
pub struct Graph {
    /// Dosya → bağımlı olduğu depo dosyaları.
    pub deps: BTreeMap<String, BTreeSet<String>>,
    /// Dosya → ona bağımlı depo dosyaları.
    pub rdeps: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Impact {
    pub changed: Vec<String>,
    /// Değişen dosyalara doğrudan ya da dolaylı bağımlı dosyalar (değişenler hariç), mesafeyle.
    pub affected: BTreeMap<String, u32>,
    /// Değişen ya da etkilenen test dosyaları.
    pub tests: Vec<String>,
}

const JS_EXT: &[&str] = &["", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts", ".vue", ".svelte"];

impl Graph {
    /// `files` (depo göreli yollar) ve içerik okuyucusundan grafik.
    pub fn build(files: &[String], read: impl Fn(&str) -> Option<String>) -> Self {
        let parser = Parser::new();
        let set: BTreeSet<&str> = files.iter().map(String::as_str).collect();
        // Python: modül yolu (a/b/c) → dosya; kaynak kökü `src/` da denenir.
        let py_mod = |m: &str| -> Option<String> {
            let p = m.replace('.', "/");
            [format!("{p}.py"), format!("{p}/__init__.py"), format!("src/{p}.py"), format!("src/{p}/__init__.py")]
                .into_iter()
                .find(|c| set.contains(c.as_str()))
        };
        // JVM: tam sınıf adı → dosya sonu eşleşmesi.
        let jvm_index: BTreeMap<String, String> = files
            .iter()
            .filter(|f| lang_of(f) == Some(Lang::Jvm))
            .map(|f| (Path::new(f).with_extension("").to_string_lossy().replace('\\', "/"), f.clone()))
            .collect();
        let go_module = read("go.mod").and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("module ").map(|m| m.trim().to_owned())));
        let mut g = Graph::default();
        for f in files {
            let Some(lang) = lang_of(f) else { continue };
            let Some(text) = read(f) else { continue };
            for imp in parser.imports(f, &text) {
                let targets: Vec<String> = match (lang, &imp.path) {
                    (Lang::Js, Some(p)) => JS_EXT
                        .iter()
                        .map(|e| format!("{p}{e}"))
                        .chain(JS_EXT.iter().skip(1).map(|e| format!("{p}/index{e}")))
                        .find(|c| set.contains(c.as_str()))
                        .into_iter()
                        .collect(),
                    (Lang::Python, Some(p)) => {
                        [format!("{p}.py"), format!("{p}/__init__.py")].into_iter().find(|c| set.contains(c.as_str())).into_iter().collect()
                    }
                    (Lang::Python, None) => py_mod(&imp.spec).into_iter().collect(),
                    (Lang::Jvm, None) => {
                        let path = imp.spec.trim_end_matches(".*").replace('.', "/");
                        if imp.spec.ends_with(".*") {
                            jvm_index
                                .iter()
                                .filter(|(k, _)| Path::new(k).parent().is_some_and(|d| d.to_string_lossy().ends_with(&path)))
                                .map(|(_, v)| v.clone())
                                .collect()
                        } else {
                            jvm_index.iter().filter(|(k, _)| k.ends_with(&path)).map(|(_, v)| v.clone()).collect()
                        }
                    }
                    (Lang::Go, None) => match &go_module {
                        Some(m) if imp.spec.starts_with(m.as_str()) => {
                            let dir = imp.spec[m.len()..].trim_start_matches('/').to_owned();
                            files
                                .iter()
                                .filter(|x| {
                                    x.ends_with(".go")
                                        && !x.ends_with("_test.go")
                                        && Path::new(x).parent().map(|d| d.to_string_lossy().replace('\\', "/")) == Some(dir.clone())
                                })
                                .cloned()
                                .collect()
                        }
                        _ => vec![],
                    },
                    _ => vec![],
                };
                for t in targets {
                    if &t != f {
                        g.deps.entry(f.clone()).or_default().insert(t.clone());
                        g.rdeps.entry(t).or_default().insert(f.clone());
                    }
                }
            }
        }
        // Go: aynı paketteki _test.go dosyaları paketin dosyalarına bağlıdır.
        for f in files.iter().filter(|f| f.ends_with("_test.go")) {
            let dir = Path::new(f).parent();
            for x in files.iter().filter(|x| x.ends_with(".go") && !x.ends_with("_test.go") && Path::new(x).parent() == dir) {
                g.deps.entry(f.clone()).or_default().insert(x.clone());
                g.rdeps.entry(x.clone()).or_default().insert(f.clone());
            }
        }
        g
    }

    pub fn impact(&self, changed: &[String], tests: &GlobSet) -> Impact {
        let mut affected: BTreeMap<String, u32> = BTreeMap::new();
        let mut q: VecDeque<(String, u32)> = changed.iter().map(|c| (c.clone(), 0)).collect();
        let changed_set: BTreeSet<&String> = changed.iter().collect();
        while let Some((f, d)) = q.pop_front() {
            for r in self.rdeps.get(&f).into_iter().flatten() {
                if changed_set.contains(r) || affected.contains_key(r) {
                    continue;
                }
                affected.insert(r.clone(), d + 1);
                q.push_back((r.clone(), d + 1));
            }
        }
        let tests: Vec<String> = changed
            .iter()
            .chain(affected.keys())
            .filter(|f| tests.is_match(f.as_str()))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Impact { changed: changed.to_vec(), affected, tests }
    }
}

/// Git'in izlediği ve izlenmeyen (yok sayılmayan) dosyalar.
pub fn repo_files(root: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .output();
    match out {
        Ok(o) if o.status.success() => o
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        _ => vec![],
    }
}

/// Depo kökü için grafik (yalnızca desteklenen diller ve 1 MiB'tan küçük dosyalar okunur).
pub fn graph_of(root: &Path) -> Graph {
    let files = repo_files(root);
    Graph::build(&files, |f| {
        let p = root.join(f);
        if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(true) {
            return None;
        }
        std::fs::read_to_string(p).ok()
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn graph(files: &[(&str, &str)]) -> Graph {
        let names: Vec<String> = files.iter().map(|(f, _)| f.to_string()).collect();
        let map: BTreeMap<String, String> = files.iter().map(|(f, c)| (f.to_string(), c.to_string())).collect();
        Graph::build(&names, |f| map.get(f).cloned())
    }

    #[test]
    fn imports_are_parsed_per_language() {
        let p = Parser::new();
        let i = p.imports(
            "src/domain/order.ts",
            "import { a } from '../infra/db';\nimport x from \"axios\";\nconst y = require('./z');\nawait import('lodash');\n",
        );
        let specs: Vec<(&str, Option<&str>)> = i.iter().map(|x| (x.spec.as_str(), x.path.as_deref())).collect();
        assert_eq!(specs, vec![("../infra/db", Some("src/infra/db")), ("axios", None), ("./z", Some("src/domain/z")), ("lodash", None)]);
        let py = p.imports("app/domain/x.py", "import os, app.infra.db\nfrom ..infra import db\n");
        assert_eq!(py.iter().map(|x| x.spec.as_str()).collect::<Vec<_>>(), ["app.infra.db", "os", "..infra"]);
        assert_eq!(py[2].path.as_deref(), Some("app/infra"));
        let go = p.imports("x.go", "package x\nimport (\n  \"fmt\"\n  db \"acme/infra/db\"\n)\nvar s = \"not an import\"\n");
        assert_eq!(go.iter().map(|x| x.spec.as_str()).collect::<Vec<_>>(), ["fmt", "acme/infra/db"]);
    }

    #[test]
    fn js_impact_reaches_transitive_dependents_and_tests() {
        let g = graph(&[
            ("src/price.ts", "export const price = 1;\n"),
            ("src/cart/index.ts", "import { price } from '../price';\n"),
            ("src/checkout.ts", "import cart from './cart';\n"),
            ("src/unrelated.ts", "export const u = 1;\n"),
            ("src/checkout.test.ts", "import { c } from './checkout';\n"),
            ("src/unrelated.test.ts", "import { u } from './unrelated';\n"),
        ]);
        let i = g.impact(&["src/price.ts".into()], &test_set(&[]));
        assert_eq!(i.affected.get("src/cart/index.ts"), Some(&1));
        assert_eq!(i.affected.get("src/checkout.ts"), Some(&2));
        assert_eq!(i.affected.get("src/checkout.test.ts"), Some(&3));
        assert!(!i.affected.contains_key("src/unrelated.ts"));
        assert_eq!(i.tests, vec!["src/checkout.test.ts".to_string()]);
    }

    #[test]
    fn python_java_and_go_resolution() {
        let g = graph(&[
            ("src/shop/pricing.py", "RATE = 1\n"),
            ("src/shop/__init__.py", ""),
            ("src/shop/cart.py", "from .pricing import RATE\n"),
            ("tests/test_cart.py", "from shop.cart import Cart\n"),
            ("app/src/main/java/com/acme/Price.java", "package com.acme;\n"),
            ("app/src/test/java/com/acme/PriceTest.java", "import com.acme.Price;\n"),
            ("go.mod", "module example.com/shop\n"),
            ("pricing/rate.go", "package pricing\n"),
            ("pricing/rate_test.go", "package pricing\n"),
            ("api/handler.go", "package api\nimport \"example.com/shop/pricing\"\n"),
        ]);
        let t = test_set(&[]);
        assert_eq!(g.impact(&["src/shop/pricing.py".into()], &t).tests, vec!["tests/test_cart.py".to_string()]);
        assert_eq!(
            g.impact(&["app/src/main/java/com/acme/Price.java".into()], &t).tests,
            vec!["app/src/test/java/com/acme/PriceTest.java".to_string()]
        );
        let i = g.impact(&["pricing/rate.go".into()], &t);
        assert!(i.affected.contains_key("api/handler.go"));
        assert_eq!(i.tests, vec!["pricing/rate_test.go".to_string()]);
    }
}
