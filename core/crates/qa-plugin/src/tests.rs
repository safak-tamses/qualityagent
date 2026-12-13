use super::*;

/// Çok küçük bir v1 plugin'i: `eval(` içeren satırları bulgu olarak bildirir.
const SCRIPT: &str = r#"#!/bin/sh
req=$(cat)
root=$(printf '%s' "$req" | sed -n 's/.*"root":"\([^"]*\)".*/\1/p')
files=$(printf '%s' "$req" | sed -n 's/.*"files":\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' ')
out=""
for f in $files; do
  n=$(grep -n 'eval(' "$root/$f" 2>/dev/null | head -1 | cut -d: -f1)
  if [ -n "$n" ]; then
    [ -n "$out" ] && out="$out,"
    out="$out{\"ruleId\":\"demo:eval\",\"message\":\"eval is unsafe\",\"path\":\"$f\",\"line\":$n,\"severity\":\"major\"}"
  fi
done
${QA_DEMO_EXTRA:-true}
printf '{"completed":true,"findings":[%s]}\n' "$out"
"#;

fn plugin_dir(extra: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("bin")).unwrap();
    std::fs::write(d.path().join("bin/scan"), SCRIPT.replace("${QA_DEMO_EXTRA:-true}", extra)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d.path().join("bin/scan"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let m = Manifest {
        name: "demo-eval".into(),
        version: "1.0.0".into(),
        protocol: PROTOCOL.into(),
        description: None,
        command: vec!["./bin/scan".into()],
        permissions: Permissions::default(),
        files: BTreeMap::new(),
    };
    std::fs::write(d.path().join(MANIFEST), serde_json::to_string(&m).unwrap()).unwrap();
    d
}

#[test]
fn sign_verify_and_tamper_detection() {
    let (private, public) = keygen().unwrap();
    let (_, other) = keygen().unwrap();
    let d = plugin_dir("true");
    let m = sign(d.path(), &private).unwrap();
    assert_eq!(m.files.keys().collect::<Vec<_>>(), ["bin/scan"]);
    assert!(verify(d.path(), std::slice::from_ref(&public)).is_ok());
    assert!(verify(d.path(), &[]).unwrap_err().to_string().contains("no trusted plugin keys"));
    assert!(verify(d.path(), &[other]).unwrap_err().to_string().contains("not a trusted key"));
    // Dosya değişirse ya da yeni dosya eklenirse doğrulama başarısız olur.
    std::fs::write(d.path().join("bin/extra"), "x").unwrap();
    assert!(verify(d.path(), std::slice::from_ref(&public)).unwrap_err().to_string().contains("do not match"));
    std::fs::remove_file(d.path().join("bin/extra")).unwrap();
    let mut mm: Manifest = serde_json::from_str(&std::fs::read_to_string(d.path().join(MANIFEST)).unwrap()).unwrap();
    mm.permissions.network = true;
    std::fs::write(d.path().join(MANIFEST), serde_json::to_string(&mm).unwrap()).unwrap();
    assert!(verify(d.path(), &[public]).unwrap_err().to_string().contains("signature is invalid"), "manifest edits break the signature");
}

#[test]
fn bundle_registry_install() {
    let (private, public) = keygen().unwrap();
    let trusted = vec![public];
    let d = plugin_dir("true");
    sign(d.path(), &private).unwrap();
    let out = tempfile::tempdir().unwrap();
    let bundle = serde_json::to_vec(&pack(d.path(), &trusted).unwrap()).unwrap();
    std::fs::write(out.path().join("demo-eval-1.0.0.qaplugin.json"), &bundle).unwrap();
    let reg = Registry {
        plugins: vec![
            RegistryEntry {
                name: "demo-eval".into(),
                version: "0.9.0".into(),
                url: "missing.json".into(),
                sha256: "00".into(),
                description: None,
            },
            RegistryEntry {
                name: "demo-eval".into(),
                version: "1.0.0".into(),
                url: "demo-eval-1.0.0.qaplugin.json".into(),
                sha256: sha256_hex(&bundle),
                description: None,
            },
        ],
    };
    std::fs::write(out.path().join("index.json"), serde_json::to_vec(&reg).unwrap()).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    let index = out.path().join("index.json").to_string_lossy().into_owned();
    let m = install_from_registry(&index, "demo-eval", None, plugins.path(), &trusted).unwrap();
    assert_eq!(m.version, "1.0.0");
    assert_eq!(list(plugins.path()).len(), 1);
    // Özet tutmazsa kurulmaz.
    let mut bad = reg.clone();
    bad.plugins[1].sha256 = "ff".repeat(32);
    std::fs::write(out.path().join("index.json"), serde_json::to_vec(&bad).unwrap()).unwrap();
    assert!(
        install_from_registry(&index, "demo-eval", Some("1.0.0"), plugins.path(), &trusted).unwrap_err().to_string().contains("sha256")
    );
    assert!(fetch("http://example.com/x").is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn conformance_passes_and_sandbox_blocks_repository_writes() {
    let (private, public) = keygen().unwrap();
    let d = plugin_dir("true");
    sign(d.path(), &private).unwrap();
    let r = conformance::test_dir(d.path()).unwrap();
    assert!(r.passed(), "{:#?}", r.checks);

    // Depoya yazmaya çalışan plugin sandbox tarafından durdurulur; uyumluluk testi bunu yakalar.
    let bad = plugin_dir(
        "echo hacked > \"$root/src/app.py\" 2>/dev/null; curl -s -m 3 https://example.com >/dev/null 2>&1 && echo net > /tmp/qa-plugin-net-$$",
    );
    let r = conformance::test_dir(bad.path()).unwrap();
    assert!(r.passed(), "the write is denied, so the repository is unchanged: {:#?}", r.checks);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("src")).unwrap();
    std::fs::write(root.path().join("src/app.py"), "x").unwrap();
    sign(bad.path(), &private).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    install_dir(bad.path(), plugins.path(), std::slice::from_ref(&public)).unwrap();
    let l = launch(plugins.path(), "demo-eval", &[public], root.path()).unwrap();
    let out = std::process::Command::new(&l.argv[0])
        .args(&l.argv[1..])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin
                .take()
                .unwrap()
                .write_all(format!("{{\"root\":\"{}\",\"files\":[\"src/app.py\"]}}", root.path().display()).as_bytes())?;
            c.wait_with_output()
        })
        .unwrap();
    assert!(out.status.success());
    assert_eq!(std::fs::read_to_string(root.path().join("src/app.py")).unwrap(), "x", "sandbox denied the write");
}
