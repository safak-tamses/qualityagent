//! Typosquat: popüler bir paketten tek bir düzenleme (ekleme, silme, değiştirme, yer değiştirme)
//! ya da yalnızca ayraç farkıyla ayrılan adlar. Liste kasıtlı olarak kısa ve yerleşiktir; ağ
//! gerektirmez. Kurum `deny` ve `allow` listeleriyle genişletir.

use crate::manifest::{Ecosystem, pep503};

const NPM: &[&str] = &[
    "react",
    "react-dom",
    "lodash",
    "express",
    "axios",
    "chalk",
    "commander",
    "debug",
    "moment",
    "request",
    "typescript",
    "webpack",
    "vue",
    "next",
    "jquery",
    "underscore",
    "async",
    "uuid",
    "dotenv",
    "body-parser",
    "cors",
    "jsonwebtoken",
    "bcrypt",
    "bcryptjs",
    "mongoose",
    "mysql",
    "mysql2",
    "pg",
    "redis",
    "socket.io",
    "ws",
    "yargs",
    "glob",
    "minimist",
    "rimraf",
    "mkdirp",
    "semver",
    "colors",
    "inquirer",
    "eslint",
    "prettier",
    "jest",
    "mocha",
    "chai",
    "sinon",
    "babel-core",
    "@babel/core",
    "rxjs",
    "zod",
    "dayjs",
    "date-fns",
    "cheerio",
    "puppeteer",
    "playwright",
    "electron",
    "nodemon",
    "passport",
    "helmet",
    "morgan",
    "multer",
    "sequelize",
    "prisma",
    "knex",
    "graphql",
    "apollo-server",
    "node-fetch",
    "cross-env",
    "classnames",
    "styled-components",
    "tailwindcss",
    "postcss",
    "autoprefixer",
    "vite",
    "esbuild",
    "rollup",
    "svelte",
    "angular",
    "@angular/core",
    "redux",
    "react-redux",
    "react-router",
    "react-router-dom",
    "immer",
    "bluebird",
    "q",
    "nanoid",
    "fs-extra",
    "js-yaml",
    "yaml",
    "xml2js",
    "qs",
    "crypto-js",
    "openai",
    "@anthropic-ai/sdk",
    "langchain",
];

const PYPI: &[&str] = &[
    "requests",
    "urllib3",
    "numpy",
    "pandas",
    "scipy",
    "matplotlib",
    "django",
    "flask",
    "fastapi",
    "pydantic",
    "sqlalchemy",
    "boto3",
    "botocore",
    "setuptools",
    "wheel",
    "pip",
    "six",
    "python-dateutil",
    "pytz",
    "pyyaml",
    "jinja2",
    "click",
    "attrs",
    "certifi",
    "idna",
    "charset-normalizer",
    "cryptography",
    "pyjwt",
    "bcrypt",
    "paramiko",
    "psycopg2",
    "psycopg2-binary",
    "pymysql",
    "redis",
    "celery",
    "httpx",
    "aiohttp",
    "beautifulsoup4",
    "lxml",
    "pillow",
    "scikit-learn",
    "tensorflow",
    "torch",
    "transformers",
    "openai",
    "anthropic",
    "langchain",
    "pytest",
    "black",
    "flake8",
    "mypy",
    "tqdm",
    "colorama",
    "rich",
    "typer",
    "uvicorn",
    "gunicorn",
    "selenium",
    "playwright",
    "pyopenssl",
    "jsonschema",
    "toml",
    "python-dotenv",
    "marshmallow",
    "werkzeug",
    "itsdangerous",
    "markupsafe",
    "protobuf",
    "grpcio",
];

const CRATES: &[&str] = &[
    "serde",
    "serde_json",
    "serde_yaml",
    "tokio",
    "rand",
    "regex",
    "clap",
    "anyhow",
    "thiserror",
    "log",
    "env_logger",
    "tracing",
    "tracing-subscriber",
    "reqwest",
    "hyper",
    "axum",
    "actix-web",
    "futures",
    "chrono",
    "time",
    "uuid",
    "lazy_static",
    "once_cell",
    "itertools",
    "bytes",
    "base64",
    "hex",
    "sha2",
    "ring",
    "rustls",
    "openssl",
    "libc",
    "syn",
    "quote",
    "proc-macro2",
    "rayon",
    "crossbeam",
    "parking_lot",
    "async-trait",
    "diesel",
    "sqlx",
    "rusqlite",
    "toml",
    "url",
    "tempfile",
    "walkdir",
    "glob",
    "ureq",
    "tonic",
    "prost",
    "num",
    "bitflags",
    "memchr",
    "smallvec",
    "indexmap",
    "hashbrown",
];

const GO: &[&str] = &[
    "github.com/gin-gonic/gin",
    "github.com/gorilla/mux",
    "github.com/sirupsen/logrus",
    "github.com/spf13/cobra",
    "github.com/spf13/viper",
    "github.com/stretchr/testify",
    "github.com/pkg/errors",
    "github.com/google/uuid",
    "github.com/go-sql-driver/mysql",
    "github.com/lib/pq",
    "github.com/jackc/pgx",
    "github.com/redis/go-redis",
    "github.com/golang-jwt/jwt",
    "github.com/labstack/echo",
    "github.com/gofiber/fiber",
    "go.uber.org/zap",
    "golang.org/x/crypto",
    "golang.org/x/net",
    "golang.org/x/sync",
    "google.golang.org/grpc",
    "gopkg.in/yaml.v3",
];

pub fn popular(eco: Ecosystem) -> &'static [&'static str] {
    match eco {
        Ecosystem::Npm => NPM,
        Ecosystem::PyPi => PYPI,
        Ecosystem::Crates => CRATES,
        Ecosystem::Go => GO,
    }
}

/// Optimal string alignment uzaklığı (komşu yer değiştirme 1 sayılır).
fn osa(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

fn normal(eco: Ecosystem, name: &str) -> String {
    match eco {
        Ecosystem::PyPi => pep503(name),
        Ecosystem::Crates => name.to_ascii_lowercase().replace('_', "-"),
        _ => name.to_ascii_lowercase(),
    }
}

/// Ayraçlar atılmış biçim: `reactdom` ile `react-dom`, `python_dateutil` ile `python-dateutil`.
fn bare(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '-' | '_' | '.')).collect()
}

/// `name` bir popüler paketin taklidiyse o paket.
pub fn imitates(eco: Ecosystem, name: &str) -> Option<&'static str> {
    let n = normal(eco, name);
    let list = popular(eco);
    if list.iter().any(|p| normal(eco, p) == n) {
        return None;
    }
    let nc: Vec<char> = n.chars().collect();
    list.iter().copied().find(|p| {
        let pn = normal(eco, p);
        // Kısa adlarda tek karakter farkı çok sayıda meşru paketi yakalar.
        if pn.chars().count() < 5 {
            return false;
        }
        bare(&pn) == bare(&n) || osa(&nc, &pn.chars().collect::<Vec<_>>()) == 1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_edit_and_separator_tricks_are_caught() {
        assert_eq!(imitates(Ecosystem::PyPi, "reqeusts"), Some("requests"));
        assert_eq!(imitates(Ecosystem::PyPi, "request"), Some("requests"));
        assert_eq!(imitates(Ecosystem::Npm, "lodahs"), Some("lodash"));
        assert_eq!(imitates(Ecosystem::Npm, "expresss"), Some("express"));
        assert_eq!(imitates(Ecosystem::Npm, "reactdom"), Some("react-dom"));
        assert_eq!(imitates(Ecosystem::Crates, "serde-json"), None, "crates.io treats - and _ as the same name");
        assert_eq!(imitates(Ecosystem::Crates, "sedre"), Some("serde"));
        assert_eq!(imitates(Ecosystem::Go, "github.com/sirupsen/logruss"), Some("github.com/sirupsen/logrus"));
    }

    #[test]
    fn popular_and_unrelated_names_pass() {
        assert_eq!(imitates(Ecosystem::PyPi, "Requests"), None);
        assert_eq!(imitates(Ecosystem::PyPi, "python_dateutil"), None);
        assert_eq!(imitates(Ecosystem::Npm, "ws"), None);
        assert_eq!(imitates(Ecosystem::Npm, "vitest"), None);
        assert_eq!(imitates(Ecosystem::Npm, "pq"), None, "short names are not compared");
        assert_eq!(imitates(Ecosystem::Crates, "serde_with"), None);
    }
}
