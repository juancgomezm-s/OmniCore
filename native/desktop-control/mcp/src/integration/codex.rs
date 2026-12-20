//! Only add and remove our own block. Keep unrelated TOML byte-for-byte.
use super::{backup, normalized, write_atomic_bytes};
use crate::branding::SERVER_ID;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use toml_edit::DocumentMut;

const SKILL: &str = include_str!("../../packaging/codex/SKILL.md");
const MARKER: &str = "# OmniDesktop Control (Codex MCP)";

struct Profile {
    config: PathBuf,
    skill: PathBuf,
}

fn profile() -> Result<Profile> {
    let home = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("No se encontró USERPROFILE para Codex")?;
    let root = env::var_os("CODEX_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    if !root.is_absolute() {
        bail!("CODEX_HOME debe ser una ruta absoluta");
    }
    Ok(Profile {
        config: root.join("config.toml"),
        skill: home.join(".agents/skills").join(SERVER_ID).join("SKILL.md"),
    })
}

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("No se pudo leer {}", path.display())),
    }
}

fn parse(raw: &str) -> Result<DocumentMut> {
    // TOML parser errors can include secrets from the offending line.
    raw.trim_start_matches('\u{feff}')
        .parse()
        .map_err(|_| anyhow::anyhow!("El config.toml de Codex no es válido. Revisa la sintaxis."))
}

fn block(binary: &Path, newline: &str) -> Result<String> {
    let command = toml_edit::Value::from(binary.to_str().context("Ruta de instalación no válida")?);
    Ok(format!("{MARKER}\n[mcp_servers.{SERVER_ID}]\ncommand = {command}\nargs = [\"mcp\", \"--compact\"]\ntool_timeout_sec = 90\n")
        .replace('\n', newline))
}

fn registration(doc: &DocumentMut, binary: &Path) -> Result<(bool, bool)> {
    let Some(servers) = doc.get("mcp_servers") else {
        return Ok((false, false));
    };
    let servers = servers
        .as_table_like()
        .context("mcp_servers no es una tabla TOML")?;
    let Some(entry) = servers.get(SERVER_ID) else {
        return Ok((false, false));
    };
    let matches = entry
        .get("command")
        .and_then(|x| x.as_str())
        .is_some_and(|s| normalized(s) == normalized(&binary.to_string_lossy()))
        && entry
            .get("args")
            .and_then(|x| x.as_array())
            .is_some_and(|a| {
                a.len() == 2
                    && a.get(0).and_then(|v| v.as_str()) == Some("mcp")
                    && a.get(1).and_then(|v| v.as_str()) == Some("--compact")
            })
        && entry
            .get("enabled")
            .is_none_or(|x| x.as_bool() == Some(true));
    Ok((true, matches))
}

pub(super) fn status(binary: &Path) -> Result<Value> {
    let p = profile()?;
    let raw = read(&p.config)?.unwrap_or_default();
    let (_, configured) = registration(&parse(&raw)?, binary)?;
    let skill = read(&p.skill)?.as_deref() == Some(SKILL);
    Ok(
        json!({"config":p.config,"configured":configured,"skill":p.skill,
        "skill_current":skill,"ready":configured && skill}),
    )
}

pub(super) fn configure(binary: &Path, remove: bool) -> Result<Value> {
    let p = profile()?;
    let original = read(&p.config)?;
    let raw = original.as_deref().unwrap_or_default();
    if remove && !raw.contains(MARKER) {
        return Ok(json!({"changed":false}));
    }
    let doc = parse(raw)?;
    let (exists, ours) = registration(&doc, binary)?;
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let section = block(binary, nl)?;
    let skip = || Ok(json!({"changed":false,"preserved":true}));
    let next = if remove {
        if !ours || raw.matches(&section).count() != 1 {
            return skip();
        }
        let Some((before, after)) = raw.split_once(&section) else {
            return skip();
        };
        // A later edit may have attached extra keys or subtables. Never reparent them.
        if doc["mcp_servers"][SERVER_ID]
            .as_table()
            .is_none_or(|t| t.len() != 3)
            || (!after.trim().is_empty() && !after.trim_start().starts_with('['))
        {
            return skip();
        }
        let candidate = format!("{before}{after}");
        if registration(&parse(&candidate)?, binary)?.0 {
            return skip();
        }
        candidate
    } else if exists {
        if !ours {
            bail!(
                "Ya hay una entrada distinta o desactivada de omnidesktop-control en Codex. Se conservó."
            );
        }
        raw.to_owned()
    } else {
        let sep = if raw.is_empty() || raw.ends_with('\n') {
            ""
        } else {
            nl
        };
        let candidate = format!("{raw}{sep}{section}");
        if !registration(&parse(&candidate)?, binary)?.1 {
            bail!("No se pudo verificar la entrada MCP de Codex");
        }
        candidate
    };
    let old_skill = read(&p.skill)?;
    if !remove && old_skill.as_deref().is_some_and(|s| s != SKILL) {
        bail!(
            "Ya existe una skill personalizada en {}. Se conservó.",
            p.skill.display()
        );
    }
    let update_config = next != raw;
    let update_skill = if remove {
        old_skill.as_deref() == Some(SKILL)
    } else {
        old_skill.is_none()
    };
    let saved = if update_config {
        backup(&p.config)?
    } else {
        None
    };
    if read(&p.config)? != original || read(&p.skill)? != old_skill {
        bail!("La configuración de Codex cambió. Revisa el perfil e inténtalo de nuevo.");
    }
    if !remove && update_skill {
        write_atomic_bytes(&p.skill, SKILL.as_bytes())?;
    }
    if update_config && let Err(e) = write_atomic_bytes(&p.config, next.as_bytes()) {
        if !remove && update_skill && read(&p.skill)?.as_deref() == Some(SKILL) {
            let _ = fs::remove_file(&p.skill);
        }
        return Err(e);
    }
    if remove && update_skill {
        fs::remove_file(&p.skill)?;
    }
    Ok(
        json!({"client":"codex","server":SERVER_ID,"changed":update_config||update_skill,
        "config":p.config,"skill":p.skill,"backup":saved,"removed":remove}),
    )
}
