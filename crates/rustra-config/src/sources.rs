use super::{Error, Profile, Server, Settings};
use std::{collections::BTreeMap, fs, io, path::Path};
use toml::{Table, Value};

/// Sources are collected independently. CLI overrides environment even when supplied first.
#[derive(Default)]
pub struct Config {
    files: Table,
    env: BTreeMap<String, String>,
    args: Vec<(String, String)>,
}

impl Config {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_dir(directory: impl AsRef<Path>, profile: Profile) -> Result<Self, Error> {
        let file = match profile {
            Profile::Dev => "application-dev.toml",
            Profile::Test => "application-test.toml",
            Profile::Prod => "application-prod.toml",
        };
        let mut builder = Self::new();
        for name in ["application.toml", file] {
            let path = directory.as_ref().join(name);
            match fs::read_to_string(&path) {
                Ok(data) => builder = builder.overlay(&data)?,
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(Error::Read(path)),
            }
        }
        Ok(builder)
    }

    pub fn overlay(mut self, data: &str) -> Result<Self, Error> {
        merge(
            &mut self.files,
            toml::from_str(data).map_err(|_| Error::Syntax)?,
        );
        Ok(self)
    }

    pub fn env(
        mut self,
        entries: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>,
    ) -> Self {
        self.env
            .extend(entries.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    pub fn args(mut self, args: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self, Error> {
        for arg in args {
            let (path, value) = arg
                .as_ref()
                .strip_prefix("--")
                .and_then(|a| a.split_once('='))
                .ok_or(Error::Argument)?;
            self.args.push((path.to_owned(), value.to_owned()));
        }
        Ok(self)
    }

    pub fn resolve(mut self) -> Result<Settings, Error> {
        for (k, v) in &self.env {
            if let Some(path) = k.strip_prefix("RUSTRA__") {
                assign(
                    &mut self.files,
                    &path.to_ascii_lowercase().replace("__", "."),
                    v,
                )?;
            }
        }
        for (path, v) in self.args {
            assign(&mut self.files, &path, &v)?;
        }
        let mut values = Value::Table(self.files);
        interpolate(&mut values, &self.env)?;
        let server: Server = match values.get("server") {
            Some(val) => val
                .clone()
                .try_into()
                .map_err(|_| Error::Invalid("server"))?,
            None => Server::default(),
        };
        if server.port == 0 {
            return Err(Error::Invalid("server.port"));
        }
        if !(1..=86_400_000).contains(&server.shutdown_ms) {
            return Err(Error::Invalid("server.shutdown_ms"));
        }
        Ok(Settings { server, values })
    }
}

fn merge(target: &mut Table, overlay: Table) {
    for (key, value) in overlay {
        match (target.get_mut(&key), value) {
            (Some(Value::Table(current)), Value::Table(incoming)) => merge(current, incoming),
            (_, value) => {
                target.insert(key, value);
            }
        }
    }
}

fn assign(mut table: &mut Table, path: &str, raw: &str) -> Result<(), Error> {
    let mut keys = path.split('.').peekable();
    while let Some(k) = keys.next() {
        if k.is_empty() || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err(Error::Argument);
        }
        if keys.peek().is_none() {
            let v = raw
                .parse::<i64>()
                .map(Value::Integer)
                .or_else(|_| raw.parse::<bool>().map(Value::Boolean))
                .unwrap_or_else(|_| Value::String(raw.to_owned()));
            table.insert(k.into(), v);
            break;
        }
        table = table
            .entry(k)
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .ok_or(Error::Argument)?;
    }
    Ok(())
}

fn interpolate(value: &mut Value, env: &BTreeMap<String, String>) -> Result<(), Error> {
    match value {
        Value::Table(t) => {
            for (_, v) in t.iter_mut() {
                interpolate(v, env)?;
            }
        }
        Value::Array(a) => {
            for v in a.iter_mut() {
                interpolate(v, env)?;
            }
        }
        Value::String(s) if s.contains("${") => {
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some((head, tail)) = rest.split_once("${") {
                let (name, after) = tail.split_once('}').ok_or(Error::Syntax)?;
                if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return Err(Error::Syntax);
                }
                out.push_str(head);
                out.push_str(
                    env.get(name)
                        .ok_or_else(|| Error::MissingVariable(name.into()))?,
                );
                rest = after;
            }
            out.push_str(rest);
            *s = out;
        }
        _ => {}
    }
    Ok(())
}
