//! SQLite ve PostgreSQL için ortak, küçük bir erişim katmanı.
//!
//! SQL bir kez yazılır: yer tutucular `?1, ?2…` biçimindedir (PostgreSQL için `$1, $2…`'ye
//! çevrilir) ve iki veritabanında da geçerli sözdizimi kullanılır (`ON CONFLICT`, `CASE WHEN`,
//! `CAST(… AS DOUBLE PRECISION)`). Tamsayı kolonları PostgreSQL'de `BIGINT`'tir; sonuçlar
//! yalnızca metin, tamsayı, ondalık ya da boş olarak okunur.
//!
//! Çağrılar bloklayıcıdır; sunucu bunları `spawn_blocking` içinde çalıştırır. PostgreSQL
//! istemcisi kendi iş parçacığında çalışır (bkz. [`Pg`]).

use anyhow::{Context, Result, bail};
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub enum P {
    T(String),
    I(i64),
    NullT,
    NullI,
}

impl From<&str> for P {
    fn from(s: &str) -> Self {
        P::T(s.to_owned())
    }
}
impl From<String> for P {
    fn from(s: String) -> Self {
        P::T(s)
    }
}
impl From<&String> for P {
    fn from(s: &String) -> Self {
        P::T(s.clone())
    }
}
impl From<i64> for P {
    fn from(i: i64) -> Self {
        P::I(i)
    }
}
impl From<Option<&str>> for P {
    fn from(s: Option<&str>) -> Self {
        s.map_or(P::NullT, P::from)
    }
}
impl From<Option<i64>> for P {
    fn from(i: Option<i64>) -> Self {
        i.map_or(P::NullI, P::I)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    T(String),
    I(i64),
    F(f64),
    Null,
}

#[derive(Clone, Debug)]
pub struct Row(pub Vec<Cell>);

impl Row {
    pub fn s(&self, i: usize) -> String {
        match self.0.get(i) {
            Some(Cell::T(s)) => s.clone(),
            Some(Cell::I(n)) => n.to_string(),
            Some(Cell::F(f)) => f.to_string(),
            _ => String::new(),
        }
    }
    pub fn os(&self, i: usize) -> Option<String> {
        match self.0.get(i) {
            Some(Cell::Null) | None => None,
            _ => Some(self.s(i)),
        }
    }
    pub fn i(&self, i: usize) -> i64 {
        self.oi(i).unwrap_or(0)
    }
    pub fn oi(&self, i: usize) -> Option<i64> {
        match self.0.get(i) {
            Some(Cell::I(n)) => Some(*n),
            Some(Cell::F(f)) => Some(*f as i64),
            Some(Cell::T(s)) => s.parse().ok(),
            _ => None,
        }
    }
    pub fn f(&self, i: usize) -> f64 {
        match self.0.get(i) {
            Some(Cell::F(f)) => *f,
            Some(Cell::I(n)) => *n as f64,
            _ => 0.0,
        }
    }
}

pub enum Db {
    Sqlite(Mutex<rusqlite::Connection>),
    Postgres(Pg),
}

type Job = Box<dyn FnOnce(&mut postgres::Client) + Send>;

/// PostgreSQL istemcisi kendi iş parçacığında yaşar. Eşzamanlı `postgres` istemcisi içeride bir
/// tokio runtime'ı kullanır ve async bağlamda çağrılır ya da düşürülürse panikler; istekler bu
/// yüzden bir kanal üzerinden o iş parçacığına gönderilir.
pub struct Pg {
    tx: Mutex<std::sync::mpsc::Sender<Job>>,
}

impl Pg {
    fn connect(url: &str) -> Result<Self> {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<()>>();
        let url = url.to_owned();
        std::thread::Builder::new().name("qacp-postgres".into()).spawn(move || {
            let mut c = match postgres::Client::connect(&url, postgres::NoTls).context("connect to PostgreSQL").and_then(|mut c| {
                c.batch_execute(&pg_schema())?;
                Ok(c)
            }) {
                Ok(c) => {
                    let _ = ready_tx.send(Ok(()));
                    c
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            while let Ok(job) = rx.recv() {
                job(&mut c);
            }
        })?;
        ready_rx.recv().context("PostgreSQL thread exited")??;
        Ok(Self { tx: Mutex::new(tx) })
    }

    fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut postgres::Client) -> Result<T> + Send + 'static) -> Result<T> {
        let (rtx, rrx) = std::sync::mpsc::channel();
        self.tx
            .lock()
            .map_err(|_| anyhow::anyhow!("database lock poisoned"))?
            .send(Box::new(move |c| {
                let _ = rtx.send(f(c));
            }))
            .map_err(|_| anyhow::anyhow!("PostgreSQL connection thread has stopped"))?;
        rrx.recv().context("PostgreSQL connection thread has stopped")?
    }
}

const SQLITE_SCHEMA: &str = include_str!("schema.sql");

/// `?N` → `$N`.
fn pg_sql(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '?' && chars.peek().is_some_and(char::is_ascii_digit) {
            out.push('$');
        } else {
            out.push(c);
        }
    }
    out
}

fn pg_schema() -> String {
    SQLITE_SCHEMA
        .replace("INTEGER PRIMARY KEY AUTOINCREMENT", "BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY")
        .replace("INTEGER", "BIGINT")
}

impl Db {
    /// `postgres://…` ya da `postgresql://…` bir PostgreSQL bağlantısıdır; başka her değer SQLite dosya yoludur.
    pub fn open(target: &str) -> Result<Self> {
        if target.starts_with("postgres://") || target.starts_with("postgresql://") {
            if target.contains("sslmode=require") || target.contains("sslmode=verify") {
                bail!(
                    "TLS to PostgreSQL is not built in: connect through a local socket, a sidecar proxy (e.g. Cloud SQL Auth Proxy, pgbouncer with TLS) or a private network"
                );
            }
            return Ok(Db::Postgres(Pg::connect(target)?));
        }
        let c = rusqlite::Connection::open(target).with_context(|| target.to_owned())?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "busy_timeout", 5000)?;
        c.execute_batch(SQLITE_SCHEMA)?;
        Ok(Db::Sqlite(Mutex::new(c)))
    }

    pub fn sqlite_in_memory() -> Result<Self> {
        let c = rusqlite::Connection::open_in_memory()?;
        c.execute_batch(SQLITE_SCHEMA)?;
        Ok(Db::Sqlite(Mutex::new(c)))
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Db::Sqlite(_) => "sqlite",
            Db::Postgres(_) => "postgres",
        }
    }

    pub fn exec(&self, sql: &str, params: &[P]) -> Result<u64> {
        self.batch(&[(sql, params.to_vec())])
    }

    /// İfadeleri tek bir işlemde çalıştırır; dönüş: etkilenen satır toplamı.
    pub fn batch(&self, stmts: &[(&str, Vec<P>)]) -> Result<u64> {
        match self {
            Db::Sqlite(m) => {
                let mut c = m.lock().map_err(|_| anyhow::anyhow!("database lock poisoned"))?;
                let tx = c.transaction()?;
                let mut n = 0u64;
                for (sql, ps) in stmts {
                    n += tx.execute(sql, rusqlite::params_from_iter(ps.iter().map(sqlite_value)))? as u64;
                }
                tx.commit()?;
                Ok(n)
            }
            Db::Postgres(pg) => {
                let stmts: Vec<(String, Vec<P>)> = stmts.iter().map(|(sql, ps)| (pg_sql(sql), ps.clone())).collect();
                pg.call(move |c| {
                    let mut tx = c.transaction()?;
                    let mut n = 0u64;
                    for (sql, ps) in &stmts {
                        let boxed = pg_params(ps);
                        let refs: Vec<&(dyn postgres::types::ToSql + Sync)> =
                            boxed.iter().map(|b| b.as_ref() as &(dyn postgres::types::ToSql + Sync)).collect();
                        n += tx.execute(sql.as_str(), &refs)?;
                    }
                    tx.commit()?;
                    Ok(n)
                })
            }
        }
    }

    pub fn rows(&self, sql: &str, params: &[P]) -> Result<Vec<Row>> {
        match self {
            Db::Sqlite(m) => {
                let c = m.lock().map_err(|_| anyhow::anyhow!("database lock poisoned"))?;
                let mut st = c.prepare(sql)?;
                let n = st.column_count();
                let rows = st.query_map(rusqlite::params_from_iter(params.iter().map(sqlite_value)), |r| {
                    let mut v = Vec::with_capacity(n);
                    for i in 0..n {
                        v.push(match r.get_ref(i)? {
                            rusqlite::types::ValueRef::Null => Cell::Null,
                            rusqlite::types::ValueRef::Integer(x) => Cell::I(x),
                            rusqlite::types::ValueRef::Real(x) => Cell::F(x),
                            rusqlite::types::ValueRef::Text(t) | rusqlite::types::ValueRef::Blob(t) => {
                                Cell::T(String::from_utf8_lossy(t).into_owned())
                            }
                        });
                    }
                    Ok(Row(v))
                })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            }
            Db::Postgres(pg) => {
                let (sql, params) = (pg_sql(sql), params.to_vec());
                pg.call(move |c| {
                    let boxed = pg_params(&params);
                    let refs: Vec<&(dyn postgres::types::ToSql + Sync)> =
                        boxed.iter().map(|b| b.as_ref() as &(dyn postgres::types::ToSql + Sync)).collect();
                    let rows = c.query(sql.as_str(), &refs)?;
                    let mut out = vec![];
                    for r in rows {
                        let mut v = vec![];
                        for (i, col) in r.columns().iter().enumerate() {
                            use postgres::types::Type;
                            let t = col.type_();
                            v.push(if *t == Type::INT8 {
                                r.get::<_, Option<i64>>(i).map_or(Cell::Null, Cell::I)
                            } else if *t == Type::INT4 {
                                r.get::<_, Option<i32>>(i).map_or(Cell::Null, |x| Cell::I(x.into()))
                            } else if *t == Type::FLOAT8 {
                                r.get::<_, Option<f64>>(i).map_or(Cell::Null, Cell::F)
                            } else if *t == Type::BOOL {
                                r.get::<_, Option<bool>>(i).map_or(Cell::Null, |b| Cell::I(b.into()))
                            } else if *t == Type::TEXT || *t == Type::VARCHAR {
                                r.get::<_, Option<String>>(i).map_or(Cell::Null, Cell::T)
                            } else {
                                bail!("unsupported PostgreSQL column type {t} in `{sql}`");
                            });
                        }
                        out.push(Row(v));
                    }
                    Ok(out)
                })
            }
        }
    }

    pub fn one(&self, sql: &str, params: &[P]) -> Result<Option<Row>> {
        Ok(self.rows(sql, params)?.into_iter().next())
    }
}

fn sqlite_value(p: &P) -> rusqlite::types::Value {
    match p {
        P::T(s) => rusqlite::types::Value::Text(s.clone()),
        P::I(i) => rusqlite::types::Value::Integer(*i),
        P::NullT | P::NullI => rusqlite::types::Value::Null,
    }
}

fn pg_params(ps: &[P]) -> Vec<Box<dyn postgres::types::ToSql + Sync>> {
    ps.iter()
        .map(|p| -> Box<dyn postgres::types::ToSql + Sync> {
            match p {
                P::T(s) => Box::new(s.clone()),
                P::I(i) => Box::new(*i),
                P::NullT => Box::new(None::<String>),
                P::NullI => Box::new(None::<i64>),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_and_schema_translate() {
        assert_eq!(pg_sql("SELECT ?1, '?', ?12 WHERE a = ?2"), "SELECT $1, '?', $12 WHERE a = $2");
        let s = pg_schema();
        assert!(s.contains("seq BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY") && !s.contains("INTEGER"), "{s}");
    }
}
