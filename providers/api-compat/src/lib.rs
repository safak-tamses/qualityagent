//! API sözleşmelerinde geriye uyumluluk (platform Faz 4 "API uyumluluğu").
//!
//! Değişen sözleşme dosyaları (`apiCompatibility.specs`) değişikliğin tabanındaki sürümleriyle
//! (`git show <baseRef>:<yol>`) karşılaştırılır. Kırıcı değişiklikler bulgudur:
//!
//! - **OpenAPI / Swagger**: silinen path ya da işlem, silinen başarılı yanıt, yeni zorunlu
//!   parametre ya da isteğe bağlıyken zorunlu olan parametre, parametre tipi değişikliği, istek
//!   gövdesinde yeni zorunlu alan, yanıttan kaldırılan alan ya da değişen alan tipi.
//! - **Protobuf**: silinen mesaj, `reserved` edilmeden silinen alan numarası, alan numarasının tipi
//!   değişmesi, silinen servis ya da rpc.
//!
//! `info.version`'ın major numarası artırıldıysa (ve `allowMajorVersionBump`) kırıcı değişikliğe
//! izin verilir. Bilinçli bir kırıcı değişiklik waiver ile de kabul edilebilir.

use async_trait::async_trait;
use globset::{Glob, GlobSet, GlobSetBuilder};
use qa_domain::*;
use qa_policy::ApiCompatConfig;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const PROVIDER_ID: &str = "api-compat";

/// Bir kırıcı değişiklik.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Break {
    pub rule: &'static str,
    pub message: String,
    /// Aday dosyada konumu bulmak için aranacak metin.
    pub anchor: Option<String>,
}

fn brk(rule: &'static str, message: String, anchor: Option<&str>) -> Break {
    Break { rule, message, anchor: anchor.map(str::to_owned) }
}

// ------------------------------------------------------------------------------------ OpenAPI

const METHODS: &[&str] = &["get", "put", "post", "delete", "options", "head", "patch", "trace"];

fn parse_doc(text: &str, path: &str) -> Option<Value> {
    if path.ends_with(".json") { serde_json::from_str(text).ok() } else { serde_yaml::from_str::<Value>(text).ok() }
}

pub fn is_openapi(v: &Value) -> bool {
    v.get("openapi").is_some() || v.get("swagger").is_some()
}

/// `#/a/b` yerel referansını çözer (derinlik sınırlı).
fn deref<'a>(doc: &'a Value, v: &'a Value, depth: u8) -> &'a Value {
    if depth > 16 {
        return v;
    }
    match v.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/")) {
        Some(ptr) => {
            let target = ptr.split('/').try_fold(doc, |cur, k| cur.get(k.replace("~1", "/").replace("~0", "~")));
            target.map_or(v, |t| deref(doc, t, depth + 1))
        }
        None => v,
    }
}

fn major(v: &Value) -> Option<u64> {
    let s = v.get("info")?.get("version")?.as_str()?;
    s.trim_start_matches('v').split('.').next()?.parse().ok()
}

fn ty(doc: &Value, s: &Value) -> Option<String> {
    let s = deref(doc, s, 0);
    let t = s.get("type")?;
    Some(match t {
        Value::String(x) => match s.get("format").and_then(Value::as_str) {
            Some(f) => format!("{x}({f})"),
            None => x.clone(),
        },
        other => other.to_string(),
    })
}

fn required_set(doc: &Value, s: &Value) -> BTreeSet<String> {
    let s = deref(doc, s, 0);
    let mut out: BTreeSet<String> = s
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    for part in s.get("allOf").and_then(Value::as_array).into_iter().flatten() {
        out.extend(required_set(doc, part));
    }
    out
}

fn properties(doc: &Value, s: &Value) -> BTreeMap<String, Value> {
    let s = deref(doc, s, 0);
    let mut out: BTreeMap<String, Value> =
        s.get("properties").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    for part in s.get("allOf").and_then(Value::as_array).into_iter().flatten() {
        out.extend(properties(doc, part));
    }
    out
}

/// Yanıt şeması değişiklikleri: istemcinin okuduğu alanlar kaldırılamaz, tipleri değişemez.
#[allow(clippy::too_many_arguments)]
fn response_schema(old_doc: &Value, new_doc: &Value, a: &Value, b: &Value, at: &str, anchor: &str, out: &mut Vec<Break>, depth: u8) {
    if depth > 8 {
        return;
    }
    let (a, b) = (deref(old_doc, a, 0), deref(new_doc, b, 0));
    if let (Some(ta), Some(tb)) = (ty(old_doc, a), ty(new_doc, b))
        && ta != tb
    {
        out.push(brk("api:response-type-changed", format!("{at}: type changed from {ta} to {tb}"), Some(anchor)));
        return;
    }
    let (pa, pb) = (properties(old_doc, a), properties(new_doc, b));
    for (name, sa) in &pa {
        match pb.get(name) {
            None => out.push(brk("api:response-property-removed", format!("{at}: property `{name}` was removed"), Some(anchor))),
            Some(sb) => response_schema(old_doc, new_doc, sa, sb, &format!("{at}.{name}"), anchor, out, depth + 1),
        }
    }
    if let (Some(ia), Some(ib)) = (a.get("items"), b.get("items")) {
        response_schema(old_doc, new_doc, ia, ib, &format!("{at}[]"), anchor, out, depth + 1);
    }
}

fn param_key(doc: &Value, p: &Value) -> Option<(String, String)> {
    let p = deref(doc, p, 0);
    Some((p.get("in")?.as_str()?.to_owned(), p.get("name")?.as_str()?.to_owned()))
}

fn params(doc: &Value, path_item: &Value, op: &Value) -> BTreeMap<(String, String), Value> {
    let mut out = BTreeMap::new();
    for list in [path_item.get("parameters"), op.get("parameters")].into_iter().flatten() {
        for p in list.as_array().into_iter().flatten() {
            if let Some(k) = param_key(doc, p) {
                out.insert(k, deref(doc, p, 0).clone());
            }
        }
    }
    out
}

fn param_type(doc: &Value, p: &Value) -> Option<String> {
    p.get("schema").and_then(|s| ty(doc, s)).or_else(|| ty(doc, p))
}

fn json_body<'a>(doc: &'a Value, holder: &'a Value) -> Option<&'a Value> {
    let h = deref(doc, holder, 0);
    // OpenAPI 3: content."application/json".schema; Swagger 2: schema.
    h.get("content")
        .and_then(Value::as_object)
        .and_then(|c| c.iter().find(|(k, _)| k.contains("json")).or_else(|| c.iter().next()).map(|(_, v)| v))
        .and_then(|m| m.get("schema"))
        .or_else(|| h.get("schema"))
}

pub fn openapi_breaks(old: &Value, new: &Value, allow_major_bump: bool) -> Vec<Break> {
    if allow_major_bump
        && let (Some(a), Some(b)) = (major(old), major(new))
        && b > a
    {
        return vec![];
    }
    let mut out = vec![];
    let empty = serde_json::Map::new();
    let paths_old = old.get("paths").and_then(Value::as_object).unwrap_or(&empty);
    let paths_new = new.get("paths").and_then(Value::as_object).unwrap_or(&empty);
    for (path, item_old) in paths_old {
        let Some(item_new) = paths_new.get(path) else {
            out.push(brk("api:path-removed", format!("path `{path}` was removed"), None));
            continue;
        };
        for m in METHODS {
            let Some(op_old) = item_old.get(*m) else { continue };
            let at = format!("{} {path}", m.to_uppercase());
            let Some(op_new) = item_new.get(*m) else {
                out.push(brk("api:operation-removed", format!("operation `{at}` was removed"), Some(path)));
                continue;
            };
            // Parametreler.
            let (pa, pb) = (params(old, item_old, op_old), params(new, item_new, op_new));
            for ((loc, name), p) in &pb {
                let req = p.get("required").and_then(Value::as_bool).unwrap_or(false);
                match pa.get(&(loc.clone(), name.clone())) {
                    None if req => {
                        out.push(brk("api:required-parameter-added", format!("{at}: new required {loc} parameter `{name}`"), Some(path)))
                    }
                    Some(old_p) if req && !old_p.get("required").and_then(Value::as_bool).unwrap_or(false) => out.push(brk(
                        "api:parameter-became-required",
                        format!("{at}: {loc} parameter `{name}` is now required"),
                        Some(path),
                    )),
                    _ => {}
                }
                if let Some(old_p) = pa.get(&(loc.clone(), name.clone()))
                    && let (Some(ta), Some(tb)) = (param_type(old, old_p), param_type(new, p))
                    && ta != tb
                {
                    out.push(brk(
                        "api:parameter-type-changed",
                        format!("{at}: {loc} parameter `{name}` changed from {ta} to {tb}"),
                        Some(path),
                    ));
                }
            }
            // İstek gövdesi.
            let body_req = |doc: &Value, op: &Value| {
                op.get("requestBody").map(|b| deref(doc, b, 0)).and_then(|b| b.get("required")).and_then(Value::as_bool).unwrap_or(false)
            };
            if body_req(new, op_new) && !body_req(old, op_old) && op_new.get("requestBody").is_some() {
                out.push(brk("api:request-body-required", format!("{at}: request body is now required"), Some(path)));
            }
            if let (Some(sa), Some(sb)) =
                (op_old.get("requestBody").and_then(|b| json_body(old, b)), op_new.get("requestBody").and_then(|b| json_body(new, b)))
            {
                let (ra, rb) = (required_set(old, sa), required_set(new, sb));
                for f in rb.difference(&ra) {
                    out.push(brk("api:request-property-required", format!("{at}: request property `{f}` is now required"), Some(path)));
                }
            }
            // Başarılı yanıtlar.
            let (ra, rb) = (op_old.get("responses").and_then(Value::as_object), op_new.get("responses").and_then(Value::as_object));
            for (code, resp_old) in ra.into_iter().flatten().filter(|(c, _)| c.starts_with('2')) {
                match rb.and_then(|r| r.get(code)) {
                    None => out.push(brk("api:response-removed", format!("{at}: response {code} was removed"), Some(path))),
                    Some(resp_new) => {
                        if let (Some(sa), Some(sb)) = (json_body(old, resp_old), json_body(new, resp_new)) {
                            response_schema(old, new, sa, sb, &format!("{at} {code}"), path, &mut out, 0);
                        }
                    }
                }
            }
        }
    }
    out
}

// ----------------------------------------------------------------------------------- Protobuf

#[derive(Debug, Default)]
pub struct Proto {
    /// Mesaj adı (nokta ile nitelikli) → alan numarası → (tip, ad).
    pub messages: BTreeMap<String, BTreeMap<u32, (String, String)>>,
    /// Mesaj → reserved numaralar.
    pub reserved: BTreeMap<String, BTreeSet<u32>>,
    /// `Servis.Rpc`.
    pub rpcs: BTreeSet<String>,
}

fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut in_block = false;
    for l in text.lines() {
        let mut l = l.to_owned();
        if in_block {
            match l.find("*/") {
                Some(i) => {
                    l = l[i + 2..].to_owned();
                    in_block = false;
                }
                None => {
                    out.push('\n');
                    continue;
                }
            }
        }
        if let Some(i) = l.find("/*") {
            if let Some(j) = l[i..].find("*/") {
                l = format!("{}{}", &l[..i], &l[i + j + 2..]);
            } else {
                l.truncate(i);
                in_block = true;
            }
        }
        if let Some(i) = l.find("//") {
            l.truncate(i);
        }
        out.push_str(&l);
        out.push('\n');
    }
    out
}

pub fn parse_proto(text: &str) -> Proto {
    let mut p = Proto::default();
    let text = strip_comments(text);
    // Basit belirteç akışı: `{`, `}`, `;` sınırlarıyla ifadeler.
    let mut stack: Vec<(String, String)> = vec![]; // (tür, ad)
    let mut stmt = String::new();
    let flush = |stmt: &str, stack: &Vec<(String, String)>, p: &mut Proto| {
        let s = stmt.trim();
        let Some((kind, name)) = stack.last() else { return };
        let words: Vec<&str> = s.split_whitespace().collect();
        if kind == "service" {
            if words.first() == Some(&"rpc")
                && let Some(n) = words.get(1)
            {
                let n = n.split('(').next().unwrap_or(n);
                p.rpcs.insert(format!("{name}.{n}"));
            }
            return;
        }
        if kind != "message" {
            return;
        }
        let msg = stack.iter().filter(|(k, _)| k == "message").map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(".");
        if words.first() == Some(&"reserved") {
            for part in s["reserved".len()..].split(',') {
                let part = part.trim();
                if let Some((a, b)) = part.split_once(" to ") {
                    if let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                        p.reserved.entry(msg.clone()).or_default().extend(a..=b.min(a + 10_000));
                    }
                } else if let Ok(n) = part.parse::<u32>() {
                    p.reserved.entry(msg.clone()).or_default().insert(n);
                }
            }
            return;
        }
        // [repeated|optional|required] tip ad = N [opsiyonlar];  ya da map<K,V> ad = N;
        if let Some((lhs, rhs)) = s.split_once('=') {
            let num = rhs.trim().split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<u32>().ok());
            let lw: Vec<&str> = lhs.split_whitespace().filter(|w| !matches!(*w, "optional" | "required")).collect();
            if let (Some(n), true) = (num, lw.len() >= 2) {
                let name = lw[lw.len() - 1].to_owned();
                let ty = lw[..lw.len() - 1].join(" ");
                p.messages.entry(msg).or_default().insert(n, (ty, name));
            }
        }
    };
    for ch in text.chars() {
        match ch {
            '{' => {
                let words: Vec<&str> = stmt.split_whitespace().collect();
                let (kind, name) = match words.as_slice() {
                    [k @ ("message" | "service" | "enum" | "oneof"), n, ..] => ((*k).to_owned(), (*n).to_owned()),
                    _ => ("other".into(), String::new()),
                };
                if kind == "message" {
                    let full = stack
                        .iter()
                        .filter(|(k, _)| k == "message")
                        .map(|(_, n)| n.clone())
                        .chain([name.clone()])
                        .collect::<Vec<_>>()
                        .join(".");
                    p.messages.entry(full).or_default();
                }
                // oneof alanları üst mesaja aittir.
                if kind == "oneof" {
                    stack.push(("oneof".into(), name));
                } else {
                    stack.push((kind, name));
                }
                stmt.clear();
            }
            '}' => {
                if !stmt.trim().is_empty() {
                    flush(&stmt, &stack, &mut p);
                }
                stack.pop();
                stmt.clear();
            }
            ';' => {
                // oneof içindeki alanlar: en yakın mesaj bağlamında.
                let ctx: Vec<(String, String)> = if stack.last().is_some_and(|(k, _)| k == "oneof") {
                    stack.iter().filter(|(k, _)| k != "oneof").cloned().collect()
                } else {
                    stack.clone()
                };
                flush(&stmt, &ctx, &mut p);
                stmt.clear();
            }
            c => stmt.push(c),
        }
    }
    p
}

pub fn proto_breaks(old: &Proto, new: &Proto) -> Vec<Break> {
    let mut out = vec![];
    for (msg, fields) in &old.messages {
        let Some(nf) = new.messages.get(msg) else {
            out.push(brk("api:proto-message-removed", format!("message `{msg}` was removed"), None));
            continue;
        };
        let short = msg.rsplit('.').next().unwrap_or(msg);
        for (n, (t, name)) in fields {
            match nf.get(n) {
                None if !new.reserved.get(msg).is_some_and(|r| r.contains(n)) => out.push(brk(
                    "api:proto-field-removed",
                    format!("{msg}: field {n} (`{name}`) was removed without `reserved {n};`"),
                    Some(short),
                )),
                Some((t2, _)) if t2 != t => out.push(brk(
                    "api:proto-field-type-changed",
                    format!("{msg}: field {n} (`{name}`) changed type from {t} to {t2}"),
                    Some(short),
                )),
                _ => {}
            }
        }
    }
    for rpc in old.rpcs.difference(&new.rpcs) {
        out.push(brk("api:proto-rpc-removed", format!("rpc `{rpc}` was removed"), None));
    }
    out
}

// ----------------------------------------------------------------------------------- Provider

pub struct ApiCompatProvider {
    specs: GlobSet,
    allow_major_bump: bool,
}

impl ApiCompatProvider {
    pub fn new(cfg: &ApiCompatConfig) -> Result<Self, ProviderError> {
        let mut b = GlobSetBuilder::new();
        for g in &cfg.specs {
            b.add(Glob::new(g).map_err(|e| ProviderError::Config(format!("apiCompatibility.specs {g}: {e}")))?);
        }
        Ok(Self { specs: b.build().map_err(|e| ProviderError::Config(e.to_string()))?, allow_major_bump: cfg.allow_major_version_bump })
    }

    async fn base_text(root: &Path, base: &str, file: &str) -> Result<Option<String>, ProviderError> {
        let out = tokio::process::Command::new("git").arg("-C").arg(root).args(["show", &format!("{base}:{file}")]).output().await?;
        Ok(out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
    }

    /// İki sürüm arasındaki kırıcı değişiklikler. Sözleşme olarak tanınmayan dosya `None`.
    pub fn compare(&self, file: &str, old: &str, new: &str) -> Result<Option<Vec<Break>>, String> {
        if file.ends_with(".proto") {
            return Ok(Some(proto_breaks(&parse_proto(old), &parse_proto(new))));
        }
        let Some(o) = parse_doc(old, file) else { return Ok(None) };
        if !is_openapi(&o) {
            return Ok(None);
        }
        let n = parse_doc(new, file).ok_or_else(|| format!("{file} is no longer valid JSON/YAML"))?;
        Ok(Some(openapi_breaks(&o, &n, self.allow_major_bump)))
    }
}

fn line_of(text: &str, anchor: Option<&str>) -> Option<u32> {
    let a = anchor?;
    text.lines().position(|l| l.contains(a)).map(|i| (i + 1) as u32)
}

#[async_trait]
impl AnalyzerProvider for ApiCompatProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        // Bulgular tanımı gereği tabana göredir: baseline karşılaştırması yapılmaz.
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "API compatibility".into(),
            tool: "qualityagent-api-compat".into(),
            category: "project-check".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["openapi".into(), "proto".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let (mut analyzed, mut skipped, mut findings) = (vec![], vec![], vec![]);
        for f in &req.files {
            if !self.specs.is_match(f) {
                skipped.push(SkippedFile {
                    path: f.clone(),
                    reason: "not an API contract (apiCompatibility.specs)".into(),
                    not_applicable: true,
                });
                continue;
            }
            let Some(base) = &req.base_ref else {
                skipped.push(SkippedFile { path: f.clone(), reason: "no base revision to compare with".into(), not_applicable: true });
                continue;
            };
            let Some(old) = Self::base_text(root, base, f).await? else {
                // Yeni sözleşme: kırılacak istemci yok.
                analyzed.push(f.clone());
                continue;
            };
            let new = std::fs::read_to_string(root.join(f)).unwrap_or_default();
            let breaks = match self.compare(f, &old, &new) {
                Ok(Some(b)) => b,
                Ok(None) => {
                    skipped.push(SkippedFile {
                        path: f.clone(),
                        reason: "not an OpenAPI or Protobuf document".into(),
                        not_applicable: true,
                    });
                    continue;
                }
                Err(e) => vec![brk("api:invalid-contract", e, None)],
            };
            analyzed.push(f.clone());
            for b in breaks {
                let line = line_of(&new, b.anchor.as_deref()).or(Some(1));
                findings.push(Finding {
                    id: String::new(),
                    source: FindingSource { provider: PROVIDER_ID.into(), tool: "qualityagent-api-compat".into(), engine_version: None, rule_id: b.rule.into() },
                    category: FindingCategory::Bug,
                    severity: Severity::Critical,
                    confidence: Confidence::High,
                    status: FindingStatus::Open,
                    is_new: true,
                    baseline_match: BaselineMatch::Unknown,
                    location: Location { path: f.clone(), start_line: line, end_line: line },
                    message: format!("Breaking API change: {}.", b.message),
                    snapshot_id: Some(req.snapshot_id.clone()),
                    provider_issue_id: None,
                    remediation: RemediationHint {
                        allowed: true,
                        scope: "api-contract-and-implementation".into(),
                        guidance: Some(
                            "Keep the contract backward compatible: add instead of remove, make new inputs optional, deprecate before removing. An intentional break needs a major version bump or an approved waiver."
                                .into(),
                        ),
                    },
                    raw: None,
                });
            }
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: analyzed,
            skipped_files: skipped,
            findings,
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        })
    }
}

/// Konfigürasyon geçersizse her analiz hata verir (fail-closed).
struct Invalid(String);

#[async_trait]
impl AnalyzerProvider for Invalid {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "API compatibility".into(),
            tool: "qualityagent-api-compat".into(),
            category: "project-check".into(),
        }
    }
    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Unhealthy { reason: self.0.clone() }
    }
    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Err(ProviderError::Config(self.0.clone()))
    }
    async fn analyze(&self, _req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        Err(ProviderError::Config(self.0.clone()))
    }
}

pub fn build(cfg: &ApiCompatConfig) -> std::sync::Arc<dyn AnalyzerProvider> {
    match ApiCompatProvider::new(cfg) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => std::sync::Arc::new(Invalid(e.to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const OLD: &str = r##"
openapi: 3.0.3
info: { title: Orders, version: 1.4.0 }
paths:
  /orders:
    get:
      parameters:
        - { name: limit, in: query, schema: { type: integer } }
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema: { type: array, items: { $ref: "#/components/schemas/Order" } }
    post:
      requestBody:
        content:
          application/json:
            schema: { type: object, required: [item], properties: { item: { type: string }, note: { type: string } } }
      responses: { "201": { description: created } }
  /orders/{id}:
    delete:
      responses: { "204": { description: gone } }
components:
  schemas:
    Order:
      type: object
      properties: { id: { type: string }, total: { type: number }, status: { type: string } }
"##;

    fn rules(old: &str, new: &str) -> Vec<&'static str> {
        let p = ApiCompatProvider::new(&ApiCompatConfig { specs: vec!["**".into()], allow_major_version_bump: true }).unwrap();
        p.compare("openapi.yaml", old, new).unwrap().unwrap().into_iter().map(|b| b.rule).collect()
    }

    #[test]
    fn compatible_additions_are_fine() {
        let new = OLD.replace("status: { type: string } }", "status: { type: string }, currency: { type: string } }").replace(
            "- { name: limit, in: query, schema: { type: integer } }",
            "- { name: limit, in: query, schema: { type: integer } }\n        - { name: cursor, in: query, schema: { type: string } }",
        );
        assert!(rules(OLD, &new).is_empty(), "{:?}", rules(OLD, &new));
    }

    #[test]
    fn openapi_breaking_changes_are_found() {
        let new = OLD
            .replace("total: { type: number }, ", "")
            .replace(
                "{ name: limit, in: query, schema: { type: integer } }",
                "{ name: limit, in: query, required: true, schema: { type: string } }",
            )
            .replace("required: [item]", "required: [item, note]")
            .replace("  /orders/{id}:\n    delete:\n      responses: { \"204\": { description: gone } }\n", "");
        let r = rules(OLD, &new);
        for want in [
            "api:response-property-removed",
            "api:parameter-became-required",
            "api:parameter-type-changed",
            "api:request-property-required",
            "api:path-removed",
        ] {
            assert!(r.contains(&want), "{want} not in {r:?}");
        }
        // Major sürüm artışı kırıcı değişikliğe izin verir.
        assert!(rules(OLD, &new.replace("version: 1.4.0", "version: 2.0.0")).is_empty());
    }

    #[test]
    fn protobuf_breaking_changes_are_found() {
        let old = "syntax = \"proto3\";\nmessage Order {\n  string id = 1; // id\n  double total = 2;\n  oneof pay { string card = 3; string iban = 4; }\n  message Line { string sku = 1; }\n}\nservice Orders {\n  rpc Get(GetReq) returns (Order);\n  rpc Cancel(CancelReq) returns (Order);\n}\n";
        let ok = old.replace("  double total = 2;\n", "  reserved 2;\n");
        assert!(proto_breaks(&parse_proto(old), &parse_proto(&ok)).is_empty());
        let bad = old
            .replace("double total = 2;", "")
            .replace("string iban = 4;", "int64 iban = 4;")
            .replace("  rpc Cancel(CancelReq) returns (Order);\n", "")
            .replace("message Line { string sku = 1; }", "");
        let r: Vec<&str> = proto_breaks(&parse_proto(old), &parse_proto(&bad)).into_iter().map(|b| b.rule).collect();
        assert_eq!(
            r,
            vec!["api:proto-field-removed", "api:proto-field-type-changed", "api:proto-message-removed", "api:proto-rpc-removed"]
        );
    }
}
