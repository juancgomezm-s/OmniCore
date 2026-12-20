//! Per-user client registration. No changes to desktop input or MCP permissions.
mod codex;
use crate::branding::{LEGACY_BINARY_NAME, LEGACY_SERVER_ID, SERVER_ID};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
    },
    core::{PCWSTR, w},
};

fn unique() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
fn normalized(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
fn read_config(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let raw = fs::read_to_string(path).context("No se pudo leer la configuración")?;
    let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .context("El JSON existente no es válido; no se modificó")?;
    if !value.is_object() {
        bail!("La configuración debe ser un objeto JSON; no se modificó");
    }
    Ok(value)
}
fn backup(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let dest = path.with_file_name(format!(
        "{}.bak-{}",
        path.file_name().unwrap().to_string_lossy(),
        unique()
    ));
    fs::copy(path, &dest).context("No se pudo crear la copia de seguridad")?;
    Ok(Some(dest))
}
fn write_atomic(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    write_atomic_bytes(path, &bytes)
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("La ruta no tiene carpeta padre")?;
    fs::create_dir_all(parent)?;
    // MoveFileExW must receive extended-length Windows paths when a deeply
    // nested Claude profile or backup directory exceeds MAX_PATH.
    let parent =
        fs::canonicalize(parent).context("No se pudo resolver la carpeta de configuración")?;
    let path = parent.join(
        path.file_name()
            .context("La ruta no tiene nombre de archivo")?,
    );
    let temp = path.with_file_name(format!(".omnidesktop-control-{}.tmp", unique()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1 | 8) } == 0 {
        let error = std::io::Error::last_os_error();
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

fn claude_skill_root() -> Result<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".claude")))
        .context("No se encontró el perfil de Claude Code")
}

pub fn install_skill() -> Result<Value> {
    let root = claude_skill_root()?;
    let dir = root.join("skills/omnidesktop-control");
    let path = dir.join("SKILL.md");
    let reference = dir.join("references/progress-webclient.md");
    let controls = dir.join("references/controles.md");
    let diagnostics = dir.join("references/diagnostico.md");
    let bundled = include_str!("../packaging/skills/omnidesktop-control/SKILL.md");
    let mut changes = Vec::new();
    for (file, relative, source) in [
        (&path, "SKILL.md", bundled),
        (
            &reference,
            "references/progress-webclient.md",
            include_str!(
                "../packaging/skills/omnidesktop-control/references/progress-webclient.md"
            ),
        ),
        (
            &controls,
            "references/controles.md",
            include_str!("../packaging/skills/omnidesktop-control/references/controles.md"),
        ),
        (
            &diagnostics,
            "references/diagnostico.md",
            include_str!("../packaging/skills/omnidesktop-control/references/diagnostico.md"),
        ),
    ] {
        let mut updated = source.to_owned();
        let previous = match fs::read(file) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        if file == &path
            && let Some(bytes) = &previous
        {
            let text =
                std::str::from_utf8(bytes).context("La skill existente debe estar en UTF-8")?;
            let start = "<!-- usuario -->";
            let end = "<!-- /usuario -->";
            if text.contains(start) || text.contains(end) {
                let custom = text
                    .split_once(start)
                    .and_then(|(_, after)| after.split_once(end));
                if text.matches(start).count() != 1
                    || text.matches(end).count() != 1
                    || custom.is_none()
                {
                    bail!(
                        "Revisa los marcadores de la sección de usuario en {}",
                        path.display()
                    );
                }
                let (before, after) = bundled.split_once(start).unwrap();
                let (_, after) = after.split_once(end).unwrap();
                updated = format!("{before}{start}{}{end}{after}", custom.unwrap().0);
            }
        }
        let bytes = updated.into_bytes();
        if previous.as_deref() != Some(bytes.as_slice()) {
            changes.push((file, relative, bytes, previous));
        }
    }
    let backup_root = root.join("omnidesktop-control-backups").join(unique());
    let mut backups = Vec::new();
    for (_, relative, _, previous) in &changes {
        if let Some(previous) = previous {
            let dest = backup_root.join(relative);
            write_atomic_bytes(&dest, previous)?;
            backups.push(dest);
        }
    }
    // Publish the entry point only after all referenced guides are in place.
    for (file, _, bytes, _) in changes.iter().rev() {
        write_atomic_bytes(file, bytes)?;
    }
    Ok(
        json!({"changed":!changes.is_empty(),"skill":path,"reference":reference,
        "backup":backups.iter().find(|p| p.ends_with("SKILL.md")),"backups":backups}),
    )
}
fn same_binary(entry: &Value, binary: &Path) -> bool {
    entry
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(|p| normalized(p) == normalized(&binary.to_string_lossy()))
}
fn text_only_registration(entry: &Value) -> bool {
    entry["args"] == json!(["mcp", "--text-only"])
}
fn supported_mcp_registration(entry: &Value) -> bool {
    entry["args"] == json!(["mcp"]) || text_only_registration(entry)
}
fn previous_product_location(entry: &Value) -> bool {
    if !supported_mcp_registration(entry) {
        return false;
    }
    std::env::var_os("LOCALAPPDATA").is_some_and(|p| {
        let base = PathBuf::from(p);
        [
            "Programs/DesktopAgentRust",
            "Programs/OmniDesktopControl-Portable",
        ]
        .into_iter()
        .any(|folder| {
            [LEGACY_BINARY_NAME, crate::branding::BINARY_NAME]
                .into_iter()
                .any(|name| same_binary(entry, &base.join(folder).join(name)))
        })
    })
}
fn legacy_owned(entry: &Value, binary: &Path) -> bool {
    if entry.get("args") != Some(&json!(["mcp"])) {
        return false;
    }
    if same_binary(entry, binary) {
        return true;
    }
    let sibling = binary.with_file_name(LEGACY_BINARY_NAME);
    if same_binary(entry, &sibling) {
        return true;
    }
    // Only this product's published install locations are eligible for relocation.
    std::env::var_os("LOCALAPPDATA").is_some_and(|p| {
        let base = PathBuf::from(p);
        [
            "Programs/DesktopAgentRust",
            "Programs/OmniDesktopControl-Portable",
        ]
        .into_iter()
        .any(|folder| same_binary(entry, &base.join(folder).join(LEGACY_BINARY_NAME)))
    })
}
pub fn desktop(path: &Path, binary: &Path, remove: bool) -> Result<Value> {
    let mut config = read_config(path)?;
    if let Some(servers) = config.get("mcpServers")
        && !servers.is_object()
    {
        bail!("mcpServers no es un objeto; no se modificó");
    }
    let existing = config
        .get("mcpServers")
        .and_then(|v| v.get(SERVER_ID))
        .cloned();
    let legacy = config
        .get("mcpServers")
        .and_then(|v| v.get(LEGACY_SERVER_ID))
        .cloned();
    let relocated = !remove
        && existing
            .as_ref()
            .is_some_and(|e| !same_binary(e, binary) && previous_product_location(e));
    let ours = existing.as_ref().is_some_and(|e| same_binary(e, binary)) || relocated;
    let migrate = legacy.as_ref().is_some_and(|e| legacy_owned(e, binary));
    if remove {
        if !ours && !migrate {
            return Ok(
                json!({"changed":false,"reason":"La entrada pertenece a otra instalación."}),
            );
        }
        let saved = backup(path)?;
        let servers = config["mcpServers"].as_object_mut().unwrap();
        if ours {
            servers.remove(SERVER_ID);
        }
        if migrate {
            servers.remove(LEGACY_SERVER_ID);
        }
        write_atomic(path, &config)?;
        return Ok(json!({"changed":true,"backup":saved}));
    }
    if existing.is_some() && !ours {
        bail!("Ya existe {SERVER_ID} para otro programa o carpeta. Se conservó sin cambios.");
    }
    let mut entry = existing
        .clone()
        .or_else(|| if migrate { legacy.clone() } else { None })
        .unwrap_or(json!({}));
    entry["command"] = json!(binary.to_string_lossy());
    if !supported_mcp_registration(&entry) {
        entry["args"] = json!(["mcp"]);
    }
    if existing.as_ref() == Some(&entry) && !migrate {
        return Ok(json!({"changed":false,"reason":"Ya está configurado"}));
    }
    let saved = backup(path)?;
    if config.get("mcpServers").is_none() {
        config["mcpServers"] = json!({});
    }
    config["mcpServers"][SERVER_ID] = entry;
    if migrate {
        config["mcpServers"]
            .as_object_mut()
            .unwrap()
            .remove(LEGACY_SERVER_ID);
    }
    write_atomic(path, &config)?;
    Ok(
        json!({"changed":true,"server":SERVER_ID,"config":path,"backup":saved,"relocated":relocated,"migrated_legacy":migrate,"preserved_foreign_legacy":legacy.is_some() && !migrate}),
    )
}
fn claude_exe() -> Result<PathBuf> {
    let mut folders: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = std::env::var_os("USERPROFILE") {
        folders.push(PathBuf::from(home).join(".local/bin"));
    }
    folders.into_iter().map(|d|d.join("claude.exe")).find(|p|p.is_file()).context("No se encontró Claude Code nativo (claude.exe). Instálalo y ejecuta de nuevo Configurar Claude Code.")
}
fn claude_command(
    exe: &Path,
    args: &[&str],
    binary: Option<&Path>,
    environment: Option<&Value>,
) -> Result<()> {
    let mut command = Command::new(exe);
    command.args(args);
    if let Some(environment) = environment
        .map(|v| v.as_object().context("El entorno MCP debe ser un objeto"))
        .transpose()?
    {
        for (key, value) in environment {
            let value = value
                .as_str()
                .context("El entorno MCP debe contener valores de texto")?;
            if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
                bail!("Variable de entorno MCP inválida; no se modificó la entrada antigua");
            }
            command.arg("--env").arg(format!("{key}={value}"));
        }
    }
    if let Some(binary) = binary {
        command.arg("--").arg(binary).arg("mcp");
    }
    let output = command
        .output()
        .context("No se pudo ejecutar Claude Code")?;
    if !output.status.success() {
        // Do not print stdout/stderr: the CLI can echo MCP environment secrets.
        bail!(
            "Claude Code no completó la configuración de {SERVER_ID} (salida {}). La copia de seguridad se conserva. Revisa claude mcp get {SERVER_ID}.",
            output.status
        );
    }
    Ok(())
}
pub fn code(binary: &Path, remove: bool) -> Result<Value> {
    let home =
        PathBuf::from(std::env::var_os("USERPROFILE").context("USERPROFILE no está definido")?);
    let path = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(|p| PathBuf::from(p).join(".claude.json"))
        .unwrap_or_else(|| home.join(".claude.json"));
    let config = read_config(&path)?;
    if config.get("mcpServers").is_some_and(|s| !s.is_object()) {
        bail!("mcpServers no es un objeto; no se modificó");
    }
    let existing = config.get("mcpServers").and_then(|v| v.get(SERVER_ID));
    let legacy = config
        .get("mcpServers")
        .and_then(|v| v.get(LEGACY_SERVER_ID));
    let ours = existing.is_some_and(|e| same_binary(e, binary));
    if !remove && existing.is_some_and(|e| !same_binary(e, binary) && previous_product_location(e))
    {
        return desktop(&path, binary, false);
    }
    let migrate = legacy.is_some_and(|e| legacy_owned(e, binary));
    if !remove && existing.is_some() && !ours {
        bail!("Ya existe {SERVER_ID} en Claude Code para otra carpeta. Se conservó sin cambios.");
    }
    if !remove && ours && existing.is_some_and(|e| !supported_mcp_registration(e)) {
        bail!("La entrada {SERVER_ID} usa argumentos distintos de mcp; se conservó sin cambios");
    }
    if (!remove && ours && !migrate) || (remove && !ours && !migrate) {
        return Ok(json!({"changed":false,"server":SERVER_ID}));
    }
    let exe = match claude_exe() {
        Ok(exe) => exe,
        Err(_) if remove => return desktop(&path, binary, true),
        Err(e) => return Err(e),
    };
    let saved = backup(&path)?;
    if remove {
        if ours {
            claude_command(
                &exe,
                &["mcp", "remove", "--scope", "user", SERVER_ID],
                None,
                None,
            )?;
        }
    } else if !ours {
        let env = legacy.filter(|_| migrate).and_then(|e| e.get("env"));
        claude_command(
            &exe,
            &[
                "mcp",
                "add",
                "--transport",
                "stdio",
                "--scope",
                "user",
                SERVER_ID,
            ],
            Some(binary),
            env,
        )?;
        let registered = read_config(&path)?;
        if !registered
            .get("mcpServers")
            .and_then(|v| v.get(SERVER_ID))
            .is_some_and(|e| same_binary(e, binary) && supported_mcp_registration(e))
        {
            bail!(
                "Claude Code no confirmó el nuevo registro; se conserva la entrada anterior y la copia de seguridad"
            );
        }
    }
    // Register and verify the branded server before removing the old alias.
    if migrate {
        claude_command(
            &exe,
            &["mcp", "remove", "--scope", "user", LEGACY_SERVER_ID],
            None,
            None,
        )?;
    }
    Ok(
        json!({"changed":true,"server":SERVER_ID,"backup":saved,"migrated_legacy":migrate,"preserved_foreign_legacy":legacy.is_some() && !migrate}),
    )
}
fn protocol_doctor() -> Result<Value> {
    let os = crate::compatibility::WindowsVersion::current()?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{},\"clientInfo\":{\"name\":\"installer-check\",\"version\":\"1\"}}}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n")?;
    drop(input);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "El proceso MCP falló: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let rows: Vec<Value> = String::from_utf8(output.stdout)?
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let tools = rows
        .iter()
        .find(|r| r["id"] == 2)
        .and_then(|r| r["result"]["tools"].as_array())
        .context("No se recibió tools/list")?;
    if tools.len() != crate::protocol::tools().len() {
        bail!("Cantidad de herramientas inesperada: {}", tools.len());
    }
    Ok(
        json!({"ok":true,"product":crate::branding::PRODUCT_NAME,"server":SERVER_ID,"version":env!("CARGO_PKG_VERSION"),"protocol":"2025-11-25","tools":tools.len(),"windows_version":os,"session":crate::session::inspect(),"minimum_windows_build":crate::compatibility::MINIMUM_BUILD,"default_capture_backend":os.capture_backend(None)?,"message":"Conexión MCP correcta. No se envió teclado ni ratón."}),
    )
}
fn registration_status(path: &Path, binary: &Path) -> Value {
    match read_config(path) {
        Ok(config) => {
            let servers = &config["mcpServers"];
            let entry = servers.get(SERVER_ID);
            let legacy = &servers[LEGACY_SERVER_ID];
            json!({"path":path,"exists":path.exists(),"registered":entry.is_some(),
                "command":servers[SERVER_ID]["command"].as_str(),
                "legacy_command":legacy["command"].as_str(),
                "command_matches":entry.is_some_and(|e|same_binary(e,binary)),
                "configured":entry.is_some_and(|e|same_binary(e,binary)&&supported_mcp_registration(e)),
                "text_only":entry.is_some_and(text_only_registration)})
        }
        Err(_) => {
            json!({"path":path,"configured":false,"error":"La configuración del cliente es inválida o ilegible. Se conservó el archivo."})
        }
    }
}

fn install_registry_value(name: PCWSTR) -> Option<String> {
    // Same production AppId as packaging/desktop-agent.iss, scoped to this user.
    let key = w!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{D4BF1460-05A2-4C71-AE80-4E508E3EF2ED}_is1"
    );
    let mut buffer = [0u16; 4096];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let value = String::from_utf16_lossy(&buffer[..bytes as usize / 2]);
    let value = value.trim_end_matches('\0');
    (!value.is_empty()).then(|| value.to_owned())
}

fn installation_status(binary: &Path) -> Value {
    let directory = install_registry_value(w!("InstallLocation"));
    let version = install_registry_value(w!("DisplayVersion"));
    let legacy: Vec<_> = std::env::var_os("LOCALAPPDATA")
        .into_iter()
        .flat_map(|path| {
            let directory = PathBuf::from(path).join("Programs/DesktopAgentRust");
            [LEGACY_BINARY_NAME, crate::branding::BINARY_NAME].map(|name| directory.join(name))
        })
        .filter(|path| {
            path.is_file()
                && normalized(&path.to_string_lossy()) != normalized(&binary.to_string_lossy())
        })
        .collect();
    let running_from_registered_directory = directory
        .as_deref()
        .zip(binary.parent())
        .map(|(dir, actual)| normalized(dir) == normalized(&actual.to_string_lossy()));
    let legacy_uninstallers: Vec<_> = std::env::var_os("LOCALAPPDATA")
        .into_iter()
        .map(|path| PathBuf::from(path).join("Programs/DesktopAgentRust"))
        .filter(|path| {
            binary.parent().is_none_or(|current| {
                normalized(&path.to_string_lossy()) != normalized(&current.to_string_lossy())
            })
        })
        .flat_map(|path| {
            fs::read_dir(path)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok())
        })
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy().to_ascii_lowercase();
                    name.starts_with("unins") && name.ends_with(".exe")
                })
        })
        .collect();
    let mut status = json!({"registered_directory":directory,"registered_version":version,
        "running_from_registered_directory":running_from_registered_directory,
        "legacy_executables":legacy,"legacy_uninstallers":legacy_uninstallers});
    if status["legacy_uninstallers"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
    {
        status["warning"] = json!(
            "No ejecutes los desinstaladores de DesktopAgentRust. Comparten el registro de la instalación actual. Usa la opción Desactivar desinstaladores antiguos del instalador nuevo."
        );
    }
    status
}

pub fn doctor() -> Result<Value> {
    doctor_with_checks(false)
}
pub fn doctor_with_checks(check_claude: bool) -> Result<Value> {
    doctor_clients(check_claude, false)
}
pub fn doctor_clients(check_claude: bool, check_codex: bool) -> Result<Value> {
    let mut value = match protocol_doctor() {
        Ok(value) => value,
        Err(e) => {
            return Ok(
                json!({"ok":false,"exit_code":10,"product":crate::branding::PRODUCT_NAME,"error":crate::errors::value(&e)}),
            );
        }
    };
    let session = crate::session::inspect();
    let mut exit = if session["ready"] == true { 0 } else { 20 };
    value["session"] = session;
    value["ocr"] = crate::ocr::status();
    let binary = std::env::current_exe()?;
    value["executable"] = json!(binary);
    if check_claude {
        value["installation"] = installation_status(&binary);
        let home =
            PathBuf::from(std::env::var_os("USERPROFILE").context("USERPROFILE no está definido")?);
        let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        let code = config_dir
            .as_ref()
            .map(|p| p.join(".claude.json"))
            .unwrap_or_else(|| home.join(".claude.json"));
        let desktop = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
            .join("Claude/claude_desktop_config.json");
        let skill = config_dir
            .unwrap_or_else(|| home.join(".claude"))
            .join("skills/omnidesktop-control/SKILL.md");
        let skill_valid = fs::read_to_string(&skill).ok().is_some_and(|s| {
            s.starts_with("---")
                && s.lines()
                    .skip(1)
                    .take_while(|line| line.trim() != "---")
                    .any(|line| {
                        line.trim()
                            .strip_prefix("name:")
                            .is_some_and(|name| name.trim().trim_matches(['\'', '"']) == SERVER_ID)
                    })
        });
        let code_status = registration_status(&code, &binary);
        let desktop_status = registration_status(&desktop, &binary);
        let ready = (code_status["configured"] == true || desktop_status["configured"] == true)
            && skill_valid;
        value["claude"] = json!({"claude_code":code_status,"claude_desktop":desktop_status,"native_cli_found":claude_exe().is_ok(),"skill":{"path":skill,"present":skill.exists(),"name_valid":skill_valid},"ready":ready});
        if !ready && exit == 0 {
            exit = 30;
        }
    }
    if check_codex {
        let status = codex::status(&binary)?;
        if status["ready"] != true && exit == 0 {
            exit = 31;
        }
        value["codex"] = status;
    }
    value["ok"] = json!(exit == 0);
    value["exit_code"] = json!(exit);
    if exit == 20 {
        value["message"] = json!(
            "La sesión no está lista para entrada: comprueba bloqueo, conexión RDP y ventana en primer plano. No se envió teclado ni ratón."
        );
    } else if exit == 31 {
        value["message"] = json!("Revisa el servidor MCP y la skill de Codex. Usa Configurar Codex desde Inicio.");
    } else if exit == 30 {
        value["message"] = json!(
            "MCP funciona, pero falta un registro válido de Claude o la skill omnidesktop-control."
        );
    }
    Ok(value)
}

/// Update only existing product entries; unselected clients are never registered.
pub fn migrate_existing(args: &[String]) -> Result<Value> {
    let binary = std::env::current_exe()?;
    let home = PathBuf::from(std::env::var_os("USERPROFILE").context("Falta USERPROFILE.")?);
    let desktop = if let Some(index) = args.iter().position(|a| a == "--config") {
        PathBuf::from(args.get(index + 1).context("Falta la ruta de --config.")?)
    } else {
        PathBuf::from(std::env::var_os("APPDATA").context("Falta APPDATA.")?)
            .join("Claude/claude_desktop_config.json")
    };
    let code = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(|p| PathBuf::from(p).join(".claude.json"))
        .unwrap_or_else(|| home.join(".claude.json"));
    let mut clients = serde_json::Map::new();
    for (name, path) in [("claude_desktop", desktop), ("claude_code", code)] {
        let config = read_config(&path)?;
        let servers = config.get("mcpServers");
        let branded = servers.and_then(|v| v.get(SERVER_ID));
        let legacy = servers.and_then(|v| v.get(LEGACY_SERVER_ID));
        let eligible = branded
            .is_some_and(|e| same_binary(e, &binary) || previous_product_location(e))
            || legacy.is_some_and(|e| legacy_owned(e, &binary));
        let result = if eligible {
            self::desktop(&path, &binary, false)?
        } else {
            json!({"changed":false,"reason":"No hay una entrada de OmniDesktop Control para actualizar."})
        };
        clients.insert(name.into(), result);
    }
    let skill = if claude_skill_root()?
        .join("skills/omnidesktop-control/SKILL.md")
        .try_exists()?
    {
        Some(install_skill()?)
    } else {
        None
    };
    Ok(json!({"clients":clients,"skill":skill,"server":SERVER_ID}))
}
pub fn run(args: &[String]) -> Result<Value> {
    let remove = args[0] == "remove-integration";
    let client = args
        .get(1)
        .map(String::as_str)
        .context("Especifica claude-desktop, claude-code o codex")?;
    let binary = std::env::current_exe()?;
    match client {
        "claude-desktop" => {
            let path = if let Some(index) = args.iter().position(|a| a == "--config") {
                PathBuf::from(args.get(index + 1).context("Falta la ruta de --config")?)
            } else {
                PathBuf::from(std::env::var_os("APPDATA").context("APPDATA no está definido")?)
                    .join("Claude/claude_desktop_config.json")
            };
            desktop(&path, &binary, remove)
        }
        "claude-code" => code(&binary, remove),
        "codex" => codex::configure(&binary, remove),
        _ => bail!("Cliente no reconocido: {client}"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("desktop-integration-{}", unique()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            for entry in fs::read_dir(&self.0).unwrap() {
                let _ = fs::remove_file(entry.unwrap().path());
            }
            let _ = fs::remove_dir(&self.0);
        }
    }
    #[test]
    fn atomic_skill_write_replaces_file_in_long_windows_path() {
        let temporary = Temp::new();
        let first = temporary.0.join("profile".repeat(18));
        let parent = first.join("backup".repeat(24));
        let path = parent.join("SKILL.md");
        assert!(path.as_os_str().to_string_lossy().len() > 260);
        write_atomic_bytes(&path, b"previous").unwrap();
        write_atomic_bytes(&path, b"updated").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"updated");
        fs::remove_file(path).unwrap();
        fs::remove_dir(parent).unwrap();
        fs::remove_dir(first).unwrap();
    }
    #[test]
    fn merge_backup_idempotent_and_remove_preserve_other_servers() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let original =
            json!({"preferences":{"locale":"es"},"mcpServers":{"other":{"command":"keep.exe"}}});
        fs::write(&p, serde_json::to_vec(&original).unwrap()).unwrap();
        let exe = t.0.join("omnidesktop-control.exe");
        let r = desktop(&p, &exe, false).unwrap();
        assert!(r["changed"].as_bool().unwrap());
        assert_eq!(
            read_config(Path::new(r["backup"].as_str().unwrap())).unwrap(),
            original
        );
        assert_eq!(
            read_config(&p).unwrap()["mcpServers"]["other"],
            original["mcpServers"]["other"]
        );
        assert_eq!(desktop(&p, &exe, false).unwrap()["changed"], false);
        desktop(&p, &exe, true).unwrap();
        assert_eq!(read_config(&p).unwrap(), original);
    }
    #[test]
    fn text_only_registration_is_recognized_and_preserved() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let exe = t.0.join("omnidesktop-control.exe");
        let config = json!({"mcpServers":{SERVER_ID:{"command":exe,"args":["mcp","--text-only"]}}});
        fs::write(&p, serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(desktop(&p, &exe, false).unwrap()["changed"], false);
        let status = registration_status(&p, &exe);
        assert_eq!(status["configured"], true);
        assert_eq!(status["text_only"], true);
        assert_eq!(read_config(&p).unwrap(), config);
    }
    #[test]
    fn invalid_json_is_not_overwritten() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        fs::write(&p, "not json").unwrap();
        assert!(desktop(&p, &t.0.join("agent.exe"), false).is_err());
        assert_eq!(fs::read_to_string(p).unwrap(), "not json");
    }
    #[test]
    fn collisions_and_changed_entries_are_preserved() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let value =
            json!({"mcpServers":{"omnidesktop-control":{"command":"another.exe","args":["mcp"]}}});
        fs::write(&p, serde_json::to_vec(&value).unwrap()).unwrap();
        let exe = t.0.join("agent.exe");
        assert!(desktop(&p, &exe, false).is_err());
        assert_eq!(desktop(&p, &exe, true).unwrap()["changed"], false);
        assert_eq!(read_config(&p).unwrap(), value);
    }
    #[test]
    fn missing_config_is_created_and_malformed_servers_are_preserved() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let exe = t.0.join("agent.exe");
        desktop(&p, &exe, false).unwrap();
        assert_eq!(
            read_config(&p).unwrap()["mcpServers"]["omnidesktop-control"]["args"],
            json!(["mcp"])
        );
        fs::write(&p, "{\"mcpServers\":[]}").unwrap();
        assert!(desktop(&p, &exe, false).is_err());
        assert_eq!(fs::read_to_string(p).unwrap(), "{\"mcpServers\":[]}");
    }
    #[test]
    fn migrates_owned_legacy_alias_and_preserves_environment() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let exe = t.0.join("omnidesktop-control.exe");
        let original = json!({"mcpServers":{LEGACY_SERVER_ID:{"command":t.0.join(LEGACY_BINARY_NAME),"args":["mcp"],"env":{"CUSTOM":"preserved"}},"other":{"command":"other.exe"}}});
        fs::write(&p, serde_json::to_vec(&original).unwrap()).unwrap();
        let result = desktop(&p, &exe, false).unwrap();
        assert_eq!(result["migrated_legacy"], true);
        let config = read_config(&p).unwrap();
        assert!(config["mcpServers"].get(LEGACY_SERVER_ID).is_none());
        assert_eq!(config["mcpServers"][SERVER_ID]["command"], json!(exe));
        assert_eq!(
            config["mcpServers"][SERVER_ID]["env"]["CUSTOM"],
            "preserved"
        );
        assert_eq!(
            read_config(Path::new(result["backup"].as_str().unwrap())).unwrap(),
            original
        );
        assert_eq!(desktop(&p, &exe, false).unwrap()["changed"], false);
    }
    #[test]
    fn foreign_legacy_alias_is_preserved() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let exe = t.0.join("omnidesktop-control.exe");
        let foreign = json!({"command":"C:\\OtherProduct\\different.exe","args":["mcp"]});
        fs::write(
            &p,
            serde_json::to_vec(&json!({"mcpServers":{LEGACY_SERVER_ID:foreign}})).unwrap(),
        )
        .unwrap();
        desktop(&p, &exe, false).unwrap();
        desktop(&p, &exe, true).unwrap();
        assert_eq!(
            read_config(&p).unwrap()["mcpServers"][LEGACY_SERVER_ID],
            foreign
        );
    }
    #[test]
    fn branded_collision_does_not_remove_owned_legacy() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let exe = t.0.join("omnidesktop-control.exe");
        let original = json!({"mcpServers":{SERVER_ID:{"command":"foreign.exe"},LEGACY_SERVER_ID:{"command":exe,"args":["mcp"]}}});
        fs::write(&p, serde_json::to_vec(&original).unwrap()).unwrap();
        assert!(desktop(&p, &exe, false).is_err());
        assert_eq!(read_config(&p).unwrap(), original);
    }
    #[test]
    fn removes_duplicate_owned_alias_even_when_branded_entry_is_current() {
        let t = Temp::new();
        let p = t.0.join("config.json");
        let exe = t.0.join("omnidesktop-control.exe");
        let entry = json!({"command":exe,"args":["mcp"]});
        fs::write(
            &p,
            serde_json::to_vec(&json!({"mcpServers":{SERVER_ID:entry,LEGACY_SERVER_ID:entry}}))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(desktop(&p, &exe, false).unwrap()["migrated_legacy"], true);
        assert!(
            read_config(&p).unwrap()["mcpServers"]
                .get(LEGACY_SERVER_ID)
                .is_none()
        );
    }
    #[test]
    fn published_legacy_portable_location_is_recognized_for_relocation() {
        let t = Temp::new();
        let old = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Programs/OmniDesktopControl-Portable/desktop-agent.exe");
        assert!(legacy_owned(
            &json!({"command":old,"args":["mcp"]}),
            &t.0.join("omnidesktop-control.exe")
        ));
    }
    #[test]
    fn upgrade_relocates_branded_entry_from_former_install_folder() {
        let t = Temp::new();
        let path = t.0.join("config.json");
        let old = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Programs/DesktopAgentRust/omnidesktop-control.exe");
        let original = json!({"mcpServers":{SERVER_ID:{"command":old,"args":["mcp"],"env":{"PRESERVE":"yes"}},"other":{"command":"other.exe"}}});
        fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
        let new = t.0.join("omnidesktop-control.exe");
        let result = desktop(&path, &new, false).unwrap();
        assert_eq!(result["relocated"], true);
        let config = read_config(&path).unwrap();
        assert_eq!(config["mcpServers"][SERVER_ID]["command"], json!(new));
        assert_eq!(
            config["mcpServers"][SERVER_ID]["env"],
            original["mcpServers"][SERVER_ID]["env"]
        );
        assert_eq!(
            config["mcpServers"]["other"],
            original["mcpServers"]["other"]
        );
    }
}
