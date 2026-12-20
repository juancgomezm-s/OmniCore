use anyhow::{Context, Result, bail};
use desktop_agent::{desktop::Desktop, protocol};
use serde_json::Value;

fn main() -> Result<()> {
    if desktop_engine::run_worker() {
        return Ok(());
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| {
        matches!(
            s.as_str(),
            "integrate" | "remove-integration" | "doctor" | "migrate-existing" | "install-skill"
        )
    }) {
        let result = if args[0] == "doctor" {
            desktop_agent::integration::doctor_clients(
                args.iter().any(|s| s == "--check-claude"),
                args.iter().any(|s| s == "--check-codex"),
            )
        } else if args[0] == "install-skill" {
            desktop_agent::integration::install_skill()
        } else if args[0] == "migrate-existing" {
            desktop_agent::integration::migrate_existing(&args)
        } else {
            desktop_agent::integration::run(&args)
        };
        if args.iter().any(|a| a == "--ui")
            && !(args[0] == "doctor" && result.as_ref().is_ok_and(|v| v["exit_code"] == 20))
        {
            use windows::{
                Win32::UI::WindowsAndMessaging::{
                    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW,
                },
                core::HSTRING,
            };
            let message = match &result {
                Ok(v) => {
                    if args[0] == "doctor" && v["ok"] == false {
                        format!(
                            "Comprobación incompleta (código {}).\n{}",
                            v["exit_code"],
                            v["message"]
                                .as_str()
                                .unwrap_or("Revisa el diagnóstico JSON")
                        )
                    } else if args[0] == "doctor" {
                        format!(
                            "Conexión MCP correcta.\nHerramientas disponibles: {}\nWindows: {}.{}.{}\nCaptura predeterminada: {}\n\nNo se envió teclado ni ratón.",
                            v["tools"],
                            v["windows_version"]["major"],
                            v["windows_version"]["minor"],
                            v["windows_version"]["build"],
                            v["default_capture_backend"].as_str().unwrap_or("auto")
                        )
                    } else if args.get(1).is_some_and(|s| s == "codex") {
                        if args[0] == "remove-integration" {
                            "Revisión terminada. Se conservaron las configuraciones ajenas o personalizadas.".to_owned()
                        } else {
                            "OmniDesktop Control configurado para Codex.\nReinicia Codex y abre una sesión nueva. Busca omnidesktop-control en MCP y en las habilidades.".to_owned()
                        }
                    } else {
                        "OmniDesktop Control configurado.\nServidor MCP: omnidesktop-control\nReinicia Claude por completo.\n\nLos demás servidores MCP se conservaron.".to_owned()
                    }
                }
                Err(e) => format!("No se pudo completar la operación:\n\n{e:#}"),
            };
            unsafe {
                MessageBoxW(
                    None,
                    &HSTRING::from(message),
                    &HSTRING::from("OmniDesktop Control"),
                    MB_OK
                        | if result.as_ref().is_ok_and(|v| v["ok"] != false) {
                            MB_ICONINFORMATION
                        } else {
                            MB_ICONERROR
                        },
                );
            }
        }
        println!(
            "{}",
            match &result {
                Ok(v) => v.clone(),
                Err(e) => serde_json::json!({"ok":false,"error":desktop_agent::errors::value(e)}),
            }
        );
        if args[0] == "doctor"
            && let Ok(v) = &result
            && let Some(code) = v["exit_code"].as_i64().filter(|v| *v != 0)
        {
            std::process::exit(code as i32);
        }
        return result.map(|_| ());
    }
    if args.is_empty() || args[0] == "--help" || args[0] == "help" {
        println!(
            "omnidesktop-control integrate <claude-desktop|claude-code|codex>\nomnidesktop-control remove-integration <claude-desktop|claude-code|codex>\nomnidesktop-control doctor [--check-claude] [--check-codex]\nomnidesktop-control mcp [--text-only] [--compact]\nomnidesktop-control serve  (persistent native JSONL)\nomnidesktop-control cli <method> [JSON]\nomnidesktop-control cli <method> --params-file <path>\n\nMethods: list_windows, get_window_state, activate_window, set_window_layout, click, scroll, drag, press_key, type_text, set_value, click_element, select_menu, wait, configure_indicator, execute\nCoordinates are physical window pixels. With screenshotId use screenshot pixels. Use mcp/serve to retain snapshots between calls. Run in the interactive user session."
        );
        return Ok(());
    }
    if args[0] == "mcp" {
        let flags = &args[1..];
        if flags.len() > 2
            || flags
                .iter()
                .any(|f| !matches!(f.as_str(), "--text-only" | "--compact"))
            || (flags.len() == 2 && flags[0] == flags[1])
        {
            bail!("use mcp [--text-only] [--compact]");
        }
        return protocol::serve_with_options(
            std::io::stdin().lock(),
            std::io::stdout(),
            flags.iter().any(|f| f == "--text-only"),
            flags.iter().any(|f| f == "--compact"),
        );
    }
    if args[0] == "indicator-preview" && (2..=3).contains(&args.len()) {
        let hwnd: usize = args[1].parse().context("preview requires a numeric HWND")?;
        let scope = match args.get(2).map(String::as_str).unwrap_or("window") {
            "window" => desktop_agent::indicator::Scope::Window,
            "screen" => desktop_agent::indicator::Scope::Screen,
            _ => bail!("preview scope must be window or screen"),
        };
        let previous = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        let indicator = desktop_agent::indicator::Indicator::new()?;
        indicator.show(hwnd, scope, "Vista previa · sin entrada", false)?;
        let unchanged =
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == previous;
        println!(
            "{}",
            serde_json::json!({"indicator_shown":true,"foreground_unchanged":unchanged,"scope":args.get(2).map(String::as_str).unwrap_or("window")})
        );
        std::thread::sleep(std::time::Duration::from_secs(4));
        indicator.hide()?;
        return Ok(());
    }
    if args[0] == "serve" && args.len() == 1 {
        return protocol::serve_native(std::io::stdin().lock(), std::io::stdout().lock());
    }
    if args[0] != "cli" || args.len() < 2 {
        bail!("use --help for usage");
    }
    let raw = match args.len() {
        2 => "{}".to_owned(),
        3 => args[2].clone(),
        4 if args[2] == "--params-file" => {
            std::fs::read_to_string(&args[3]).context("read params file")?
        }
        _ => bail!("invalid arguments; use --help"),
    };
    let params: Value = serde_json::from_str(&raw).context("parameters must be JSON")?;
    let mut desktop = Desktop::new()?;
    match desktop.execute(&args[1], params) {
        Ok(result) => println!("{}", serde_json::json!({"ok":true,"result":result})),
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({"ok":false,"error":desktop_agent::errors::value(&e)})
            );
            std::process::exit(1);
        }
    }
    Ok(())
}
