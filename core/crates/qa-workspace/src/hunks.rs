use qa_domain::LineRange;

/// `git diff -U0` çıktısındaki `@@ -a,b +c,d @@` satırlarından yeni sürümdeki
/// değişen satır aralıklarını çıkarır. Yalnızca silme içeren hunk'lar (d=0)
/// silme noktasındaki satırı işaretler: o bölgedeki bir bulgu "değişen bölgede"
/// sayılmalıdır.
pub fn parse_unified_zero(diff: &str) -> Vec<LineRange> {
    let mut out = vec![];
    for line in diff.lines() {
        let Some(rest) = line.strip_prefix("@@ ") else { continue };
        let Some(plus) = rest.split_whitespace().find(|t| t.starts_with('+')) else { continue };
        let spec = &plus[1..];
        let (start, count) = match spec.split_once(',') {
            Some((s, c)) => (s.parse::<u32>().unwrap_or(0), c.parse::<u32>().unwrap_or(0)),
            None => (spec.parse::<u32>().unwrap_or(0), 1),
        };
        if count == 0 {
            let at = start.max(1);
            out.push(LineRange { start: at, end: at });
        } else {
            out.push(LineRange { start, end: start + count - 1 });
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_added_modified_and_deleted_hunks() {
        let d = "\
diff --git a/x b/x
@@ -1,0 +1,3 @@ fn
+a
@@ -10 +12 @@
-x
+y
@@ -20,2 +22,0 @@
";
        assert_eq!(
            parse_unified_zero(d),
            vec![LineRange { start: 1, end: 3 }, LineRange { start: 12, end: 12 }, LineRange { start: 22, end: 22 },]
        );
    }
}
