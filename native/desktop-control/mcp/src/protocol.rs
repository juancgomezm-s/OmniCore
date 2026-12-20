//! Bounded MCP stdio adapter implementing the 2025-11-25 tool/lifecycle subset.
//! No HTTP listener, external dependencies on Codex, or proprietary protocol.
use crate::desktop::Desktop;
use crate::media;
use anyhow::Result;
use desktop_engine::operation::{CancelScope, Cancellation};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Instant;

const VERSION: &str = "2025-11-25";
const MAX_FRAME: usize = 16 * 1024 * 1024;

fn error(id: Value, code: i32, message: &str) -> Value {
    let (name, description, hint) = match code {
        -32700 => (
            "INVALID_REQUEST",
            "El mensaje no contiene JSON válido.",
            "Envía un objeto JSON UTF-8 por línea.",
        ),
        -32602 => (
            "INVALID_PARAMS",
            "Los parámetros no cumplen el esquema MCP.",
            "Consulta tools/list y corrige el campo indicado en detail.",
        ),
        -32601 => (
            "METHOD_NOT_IMPLEMENTED",
            "El método solicitado no está disponible.",
            "Comprueba el nombre del método y las herramientas anunciadas.",
        ),
        _ => (
            "INVALID_REQUEST",
            "No se pudo procesar la solicitud MCP.",
            "Comprueba la inicialización de MCP y el detalle de la solicitud.",
        ),
    };
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":description,"data":{"code":name,"message":description,"detail":message,"hint":hint,"retriable":false,"context":{}}}})
}

pub fn tools() -> Vec<Value> {
    tool_specs().clone()
}
fn tool_specs() -> &'static Vec<Value> {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(build_tools)
}
fn build_tools() -> Vec<Value> {
    let window = json!({"type":"object","properties":{"id":{"type":"integer","minimum":1},"pid":{"type":"integer","minimum":1,"maximum":4294967295u64},"app":{"type":"string"}},"required":["id"],"additionalProperties":false});
    let filters = json!({"pid":{"type":"integer","minimum":1,"maximum":4294967295u64},"app":{"type":"string"},"title_contains":{"type":"string"},"class_name":{"type":"string"},"kind":{"type":"string","enum":["top","menu","dialog","popup","tooltip"]},"owned_by":{"type":"integer","minimum":1},"include_zero_size":{"type":"boolean","default":false},"include_minimized":{"type":"boolean","default":true}});
    let mut tools = Vec::new();
    let origin = json!({"type":"integer","minimum":0,"maximum":100000});
    let extent = json!({"type":"integer","minimum":1,"maximum":100000});
    let rect = json!({"type":"object","required":["x","y","width","height"],"additionalProperties":false,
        "properties":{"x":origin,"y":origin,"width":extent,"height":extent}});
    let mut screenshot_region = rect.clone();
    screenshot_region["description"] = json!(
        "Rectángulo en píxeles físicos relativos a la ventana. Se recorta antes de image_scale. Para acciones usa screenshotId y coordenadas relativas al recorte. Consulta menu y ocr en llamadas separadas."
    );
    let within = json!({"type":"object","required":["name"],"additionalProperties":false,
        "properties":{"name":{"type":"string","minLength":1,"maxLength":512},
            "control_type":{"type":"string","minLength":1,"maxLength":40}}});
    let ocr = json!({"type":"object","additionalProperties":false,"properties":{
        "query":{"type":"string","minLength":1,"maxLength":256},
        "language":{"type":"string","enum":["es","en","es+en"],"default":"es+en"},
        "min_confidence":{"type":"number","minimum":0,"maximum":100,"default":60},
        "region_space":{"type":"string","enum":["window","image"],"default":"image"},
        "ignore_left_px":{"type":"integer","minimum":0,"maximum":100000,
            "description":"Margen izquierdo que se excluye de region, en unidades de region_space. Útil para la columna de iconos."},
        "region":rect,
    }});
    let find = json!({"type":"object","additionalProperties":false,
    "anyOf":[{"required":["name"]},{"required":["control_type"]}],
    "description":"Busca controles visibles. Usa element_index con snapshot_id.",
    "properties":{
        "name":{"type":"string","minLength":1,"maxLength":512},
        "control_type":{"type":"string","minLength":1,"maxLength":40},
        "match":{"type":"string","enum":["exact","contains"],"default":"exact"},
        "max_results":{"type":"integer","minimum":1,"maximum":30,"default":5},
        "within":within,
        "enabled":{"type":"boolean","description":"Filtra por estado habilitado o deshabilitado."},
        "include_bounds":{"type":"boolean","default":false,"description":"Incluye la parte visible del rectángulo en píxeles relativos a la ventana."},
        "include_value":{"type":"boolean","default":false}
    }});
    let menu = json!({"type":"object","additionalProperties":false,
    "description":"Lee el árbol de menús por metadatos nativos sin abrirlos ni ejecutar opciones. Si sólo hay accesibilidad, informa las opciones visibles y complete:false.",
    "properties":{
        "path":{"type":"array","maxItems":10,"items":{"oneOf":[
            {"type":"string","minLength":1,"maxLength":512},
            {"type":"object","additionalProperties":false,"required":["name","occurrence"],
                "properties":{"name":{"type":"string","minLength":1,"maxLength":512},
                    "occurrence":{"type":"integer","minimum":1,"maximum":5000}}}]}},
        "max_depth":{"type":"integer","minimum":1,"maximum":10,"default":4},
        "max_items":{"type":"integer","minimum":1,"maximum":2000,"default":500},
        "format":{"type":"string","enum":["tree","outline"],"default":"tree",
            "description":"outline agrupa etiquetas por sangría, conserva posición, ocurrencia, estado y las marcas de lectura incompleta."}
    }});
    let specs = vec![
        (
            "configure_indicator",
            "Elige un marco translúcido para la ventana o el monitor.",
            vec!["scope"],
            json!({"scope":{"type":"string","enum":["window","screen"]}}),
        ),
        (
            "list_windows",
            "Lista ventanas, menús y ventanas emergentes. Omite las ventanas sin tamaño por defecto.",
            vec![],
            filters.clone(),
        ),
        (
            "get_window_state",
            "Observa una ventana. Usa find para buscar controles, screenshot_region para recortar la captura u ocr para reconocer texto localmente.",
            vec!["window"],
            json!({"menu":menu,"include_screenshot":{"type":"boolean",
                "description":"Fuerza u omite imagen. Sin política visual, find omite la captura salvo petición o recorte."},
                "visual":{"type":"string","enum":["auto","changes"],
                    "description":"auto añade imagen si la búsqueda o el árbol no bastan. changes compara 3 muestras de screenshot_region (≤307200 px) y devuelve hasta 2 imágenes. Sólo la última tiene id válido."},
                "screenshot_region":screenshot_region,
                "include_text":{"type":"boolean","default":true},"detail":{"type":"string","enum":["tree","elements","full"],"default":"tree"},"image_scale":{"type":"number","minimum":0.1,"maximum":1},"max_nodes":{"type":"integer","minimum":1,"maximum":500},"capture_backend":{"type":"string","enum":["auto","wgc","printwindow","screen_gdi"],"default":"auto"},"snapshot_ttl_s":{"type":"integer","minimum":1,"maximum":600,"default":120},"save_to":{"type":"string","minLength":1},"ocr":ocr,"find":find,
                "find_many":{"type":"array","minItems":1,"maxItems":48,"items":find,
                    "description":"Consulta varios controles en una sola observación de accesibilidad; devuelve findings en el orden solicitado. Sólo texto."},
                "response_format":{"type":"string","enum":["both","text"],"default":"both",
                    "description":"text devuelve el JSON una sola vez en content y conserva cualquier imagen solicitada."}}),
        ),
        (
            "activate_window",
            "Activa una ventana e informa los cambios observados. Usa fallback:task_switcher para buscar un título único con Ctrl+Alt+Tab si Windows deniega el foco.",
            vec!["window"],
            json!({"fallback":{"type":"string","enum":["none","task_switcher"],"default":"none"},
                "include_effects":{"type":"boolean","default":true,
                    "description":"false omite el inventario posterior y la inspección del foco. Conserva el estado actualizado de la ventana y los tiempos."},
                "activation":{"type":"string","enum":["auto","task_switcher_only"],"default":"auto",
                    "description":"task_switcher_only prueba el selector sin intentar la activación directa."},
                "direct_timeout_ms":{"type":"integer","minimum":0,"maximum":2000,"default":150,
                    "description":"Espera máxima de la activación directa antes de confirmar el foco o pasar al respaldo."},
                "switcher_timeout_ms":{"type":"integer","minimum":300,"maximum":8000,
                    "default":crate::task_switcher::DEFAULT_SWITCHER_TIMEOUT_MS,
                    "description":"Plazo para confirmar el primer plano después de activar la tarjeta."}}),
        ),
        (
            "set_window_layout",
            "Maximiza, restaura o cambia el tamaño de una ventana principal. resize usa píxeles físicos y ajusta la ventana al área útil del monitor. Vuelve a observar antes de hacer clic.",
            vec!["window", "operation"],
            json!({"operation":{"type":"string","enum":["maximize","restore","resize"]},
                "width":{"type":"integer","minimum":1,"maximum":16384},
                "height":{"type":"integer","minimum":1,"maximum":16384}}),
        ),
        (
            "click",
            "Pulsa en la ventana seleccionada o en un emergente relacionado. Con screenshotId usa píxeles de la imagen.",
            vec!["window", "x", "y"],
            json!({"x":{"type":"number"},"y":{"type":"number"},"mouse_button":{"type":"string","enum":["left","right","middle","l","r","m"]},"click_count":{"type":"integer","minimum":1,"maximum":3},"screenshotId":{"type":"string"}}),
        ),
        (
            "scroll",
            "Desplaza desde un punto de la ventana. Y positiva baja y X positiva va a la derecha.",
            vec!["window", "x", "y"],
            json!({"x":{"type":"number"},"y":{"type":"number"},"scrollX":{"type":"number"},"scrollY":{"type":"number"},"screenshotId":{"type":"string"}}),
        ),
        (
            "drag",
            "Arrastra un elemento o el pulgar de una barra dentro de la ventana seleccionada. Vuelve a observar para comprobar el resultado.",
            vec!["window", "from_x", "from_y", "to_x", "to_y"],
            json!({"from_x":{"type":"number"},"from_y":{"type":"number"},"to_x":{"type":"number"},"to_y":{"type":"number"},"screenshotId":{"type":"string"},
                "duration":{"type":"number","minimum":0.05,"maximum":3,"default":0.2,"description":"Duración del movimiento en segundos."},
                "destination_hold_ms":{"type":"integer","minimum":0,"maximum":1000,"default":80,"description":"Espera sobre el control antes de soltar."}}),
        ),
        (
            "press_key",
            "Envía una tecla o una secuencia acotada con repetición y pausa.",
            vec!["window"],
            json!({"key":{"type":"string","minLength":1,"maxLength":80},"keys":{"type":"array","minItems":1,"maxItems":256,"items":{"type":"string","minLength":1,"maxLength":80}},"repeat":{"type":"integer","minimum":1,"maximum":100,"default":1},"delay_ms":{"type":"integer","minimum":0,"maximum":1000,"default":50}}),
        ),
        (
            "type_text",
            "Escribe texto Unicode en el control enfocado. La respuesta omite el texto escrito.",
            vec!["window", "text"],
            json!({"text":{"type":"string","maxLength":4096}}),
        ),
        (
            "click_element",
            "Abre o invoca un control observado. option selecciona una etiqueta exacta dentro del ComboBox o List indicado, aunque esté fuera de vista si el proveedor la expone.",
            vec!["window", "snapshot_id", "element_index"],
            json!({"snapshot_id":{"type":"string"},"element_index":{"type":"integer","minimum":0,"maximum":499},
                "option":{"type":"string","minLength":1,"maxLength":512},"fallback_click":{"type":"boolean","default":false}}),
        ),
        (
            "set_value",
            "Establece el valor de un control editable observado. Excluye las contraseñas.",
            vec!["window", "snapshot_id", "element_index", "value"],
            json!({"snapshot_id":{"type":"string"},"element_index":{"type":"integer","minimum":0,"maximum":499},"value":{"type":"string","maxLength":4096}}),
        ),
        (
            "select_menu",
            "Selecciona una ruta de menú por sus etiquetas observadas. dry_run inspecciona la ruta sin ejecutar la última opción.",
            vec!["window", "path"],
            json!({"path":{"type":"array","minItems":1,"maxItems":10,"items":{"type":"string","minLength":1,"maxLength":512}},"match":{"type":"string","enum":["exact","prefix"],"default":"exact"},"dry_run":{"type":"boolean","default":false},"include_levels":{"type":"boolean","default":false},"max_items":{"type":"integer","minimum":1,"maximum":500,"default":100}}),
        ),
        (
            "wait",
            "Espera acotada por aparición, cierre, primer plano, elemento accesible o CPU baja. No activa ventanas ni envía entrada.",
            vec!["until"],
            json!({"until":{"type":"object","properties":{},"additionalProperties":false},"timeout_ms":{"type":"integer","minimum":0,"maximum":60000,"default":30000}}),
        ),
    ];
    for (method, description, required, mut properties) in specs {
        properties["include_timing"] = json!({"type":"boolean","default":false,
            "description":"Tiempos locales opcionales."});
        if properties.get("response_format").is_none() {
            properties["response_format"] =
                json!({"type":"string","enum":["both","text"],"default":"both"});
        }
        if !matches!(method, "list_windows" | "configure_indicator" | "wait") {
            properties["window"] = window.clone();
        }
        if !matches!(
            method,
            "list_windows" | "configure_indicator" | "wait" | "get_window_state"
        ) {
            properties["resume_after_user_cancel"] = json!({"type":"boolean",
                "description":"Sólo tras una nueva instrucción del usuario y una observación actual."});
        }
        if !matches!(
            method,
            "list_windows"
                | "configure_indicator"
                | "wait"
                | "get_window_state"
                | "set_window_layout"
        ) {
            properties["activate"] =
                json!({"type":"string","enum":["auto","never","always"],"default":"auto"});
            properties["settle_ms"] = json!({"type":"integer","minimum":0,"maximum":3000,"default":if method=="activate_window" {0} else {300}});
        }
        if !matches!(
            method,
            "list_windows"
                | "configure_indicator"
                | "wait"
                | "get_window_state"
                | "set_window_layout"
                | "activate_window"
        ) {
            properties["include_effects"] = json!({"type":"boolean","default":true,
                "description":"false omite efectos opcionales; conserva validaciones."});
        }
        let mut schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
        if method == "set_window_layout" {
            schema["oneOf"] = json!([
                {"properties":{"operation":{"enum":["resize"]}},"required":["width","height"]},
                {"properties":{"operation":{"enum":["maximize","restore"]}},
                    "not":{"anyOf":[{"required":["width"]},{"required":["height"]}]}}
            ]);
        }
        if method == "press_key" {
            schema["oneOf"] = json!([{"required":["key"],"not":{"required":["keys"]}},{"required":["keys"],"not":{"required":["key"]}}]);
        }
        if method == "wait" {
            let appears =
                json!({"type":"object","properties":filters,"additionalProperties":false});
            let closes = json!({"type":"object","properties":{"id":{"type":"integer","minimum":1}},"required":["id"],"additionalProperties":false});
            let element = json!({"type":"object","properties":{"window":window,"name":{"type":"string","minLength":1},"control_type":{"type":"string"},
                "within":within,"enabled":{"type":"boolean","description":"Espera un control visible y único con este estado."}},
                "required":["window","name"],"additionalProperties":false});
            let idle = json!({"type":"object","properties":{"pid":{"type":"integer","minimum":1,"maximum":4294967295u64},"cpu_below_pct":{"type":"number","minimum":0,"maximum":100},"for_ms":{"type":"integer","minimum":1,"maximum":60000}},"required":["pid"],"additionalProperties":false});
            schema["properties"]["until"] = json!({"type":"object","properties":{"window_appears":appears,"window_closes":closes,"foreground":closes,"element":element,"idle":idle},"additionalProperties":false,"oneOf":[{"required":["window_appears"]},{"required":["window_closes"]},{"required":["foreground"]},{"required":["element"]},{"required":["idle"]}]});
        }
        tools.push(json!({"name":format!("desktop_{method}"),"description":description,"inputSchema":schema,"annotations":{"readOnlyHint":matches!(method,"list_windows"|"wait"),"destructiveHint":!matches!(method,"list_windows"|"wait"|"get_window_state"|"configure_indicator"),"openWorldHint":true}}));
    }
    let until = json!({"type":"object","required":["name"],"additionalProperties":false,
        "description":"Espera un control visible y único en el destino.",
        "properties":{"name":{"type":"string","minLength":1,"maxLength":512},
            "control_type":{"type":"string","maxLength":40},"enabled":{"type":"boolean","default":true}}});
    for tool in &mut tools {
        let props = &mut tool["inputSchema"]["properties"];
        if props.get("settle_ms").is_some() {
            props["wait_until"] = until.clone();
            props["wait_timeout_ms"] = json!({"type":"integer","minimum":1,"maximum":60000,"default":3000,
                "description":"Plazo de wait_until en ms."});
        }
    }
    tools.push(crate::batch::tool());
    tools
}
fn validate_args(schema: &Value, value: &Value) -> std::result::Result<(), String> {
    if let Some(kind) = schema["type"].as_str() {
        let valid = match kind {
            "object" => value.is_object(),
            "integer" => value.as_i64().is_some(),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "string" => value.is_string(),
            "array" => value.is_array(),
            _ => false,
        };
        if !valid {
            return Err(format!("Se esperaba el tipo {kind}"));
        }
    }
    if let Some(required) = schema["required"].as_array() {
        for key in required.iter().filter_map(Value::as_str) {
            if value.get(key).is_none() {
                return Err(format!("Falta el argumento {key}"));
            }
        }
    }
    for (keyword, exact) in [("oneOf", true), ("anyOf", false)] {
        if let Some(branches) = schema[keyword].as_array() {
            let count = branches
                .iter()
                .filter(|s| validate_args(s, value).is_ok())
                .count();
            if count == 0 || (exact && count != 1) {
                return Err(format!("Los argumentos no cumplen {keyword}"));
            }
        }
    }
    if !schema["not"].is_null() && validate_args(&schema["not"], value).is_ok() {
        return Err("La combinación de argumentos está prohibida".into());
    }
    if let Some(object) = value.as_object() {
        for (key, v) in object {
            let spec = &schema["properties"][key];
            if spec.is_null() {
                if schema["additionalProperties"] == false {
                    return Err(format!("Argumento desconocido {key}"));
                }
            } else {
                validate_args(spec, v).map_err(|e| format!("{key}: {e}"))?;
            }
        }
    }
    if let Some(items) = value.as_array() {
        if schema["minItems"]
            .as_u64()
            .is_some_and(|n| items.len() < (n as usize))
            || schema["maxItems"]
                .as_u64()
                .is_some_and(|n| items.len() > (n as usize))
        {
            return Err("La cantidad de elementos queda fuera del intervalo".into());
        }
        if !schema["items"].is_null() {
            for v in items {
                validate_args(&schema["items"], v)?;
            }
        }
    }
    if let Some(n) = value.as_f64()
        && (schema["minimum"].as_f64().is_some_and(|m| n < m)
            || schema["maximum"].as_f64().is_some_and(|m| n > m))
    {
        return Err("El número queda fuera del intervalo".into());
    }
    if let Some(s) = value.as_str() {
        let n = s.chars().count();
        if schema["minLength"]
            .as_u64()
            .is_some_and(|m| n < (m as usize))
            || schema["maxLength"]
                .as_u64()
                .is_some_and(|m| n > (m as usize))
        {
            return Err("La longitud del texto queda fuera del intervalo".into());
        }
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(value)
    {
        return Err("El valor no está entre las opciones admitidas".into());
    }
    Ok(())
}
pub fn validate_method(method: &str, p: &Value) -> Result<()> {
    let tool = tool_specs()
        .iter()
        .find(|t| t["name"] == format!("desktop_{method}"))
        .ok_or_else(|| {
            crate::errors::fail(
                "METHOD_NOT_IMPLEMENTED",
                "Método de escritorio desconocido.",
                json!({"method":method}),
            )
        })?;
    validate_args(&tool["inputSchema"], p)
        .map_err(|e| crate::errors::fail("INVALID_PARAMS", &e, json!({"method":method})))?;
    Ok(())
}

#[derive(Default)]
struct Session {
    initialized: bool,
    ready: bool,
    desktop: Option<Desktop>,
    text_only: bool,
    compact: bool,
    image_limit: Option<u8>,
}

impl Session {
    fn handle(&mut self, request: Value) -> Option<Value> {
        if !request.is_object() || request["jsonrpc"] != "2.0" || !request["method"].is_string() {
            return Some(error(Value::Null, -32600, "Solicitud inválida."));
        }
        let method = request["method"].as_str().unwrap();
        let Some(id) = request.get("id").cloned() else {
            if method == "notifications/initialized" && self.initialized {
                self.ready = true;
            }
            return None;
        };
        if !(id.is_string() || id.is_number()) {
            return Some(error(
                Value::Null,
                -32600,
                "Identificador de solicitud inválido.",
            ));
        }
        let params = &request["params"];
        let result = match method {
            "initialize" if !self.initialized => {
                if !params["protocolVersion"].is_string()
                    || !params["clientInfo"].is_object()
                    || !params["capabilities"].is_object()
                {
                    return Some(error(id, -32602, "Parámetros de inicialización inválidos."));
                }
                let offered = match media::max_images(&params["capabilities"]["experimental"]) {
                    Ok(n) => n,
                    Err(msg) => return Some(error(id, -32602, msg)),
                };
                self.image_limit = media::limit(self.image_limit, offered);
                self.text_only |= self.image_limit == Some(0);
                self.initialized = true;
                let instructions = if self.text_only {
                    "Sesión de solo texto. Usa find para controles, menu para menús y OCR por región para etiquetas visibles. Activa la ventana antes de obtener snapshot_id. Cada acción requiere verificar su resultado."
                } else if self.compact {
                    "Modo híbrido compacto. Conserva el idioma del usuario. Evita llamadas redundantes: reutiliza effects y las referencias de postcondition. Usa find si basta UIA; pide imagen o screenshot_region en la misma observación cuando haga falta visión. Verifica cada acción."
                } else {
                    "Control de escritorio de Windows. Conserva el idioma del usuario al responder. Las coordenadas se expresan en píxeles físicos de la ventana y los índices requieren snapshot_id. Para ahorrar contexto, usa find y response_format:text cuando baste una búsqueda."
                };
                let instructions = if self.text_only {
                    instructions.to_owned()
                } else {
                    format!(
                        "{instructions} Con visión usa visual:auto si dudas de la accesibilidad. Reserva visual:changes para cambios breves en un recorte."
                    )
                };
                json!({"protocolVersion":VERSION,"capabilities":{"tools":{}},"serverInfo":{"name":crate::branding::SERVER_ID,"title":crate::branding::PRODUCT_NAME,"version":env!("CARGO_PKG_VERSION")},"instructions":instructions})
            }
            "ping" => json!({}),
            _ if !self.ready => {
                return Some(error(
                    id,
                    -32000,
                    "Completa initialize y notifications/initialized primero.",
                ));
            }
            "tools/list" => {
                let mut tools = tools();
                if self.compact || self.text_only {
                    for tool in &mut tools {
                        tool["inputSchema"]["properties"]["response_format"]["default"] =
                            json!("text");
                    }
                }
                if let Some(state) = tools
                    .iter_mut()
                    .find(|t| t["name"] == "desktop_get_window_state")
                {
                    let props = &mut state["inputSchema"]["properties"];
                    if self.text_only {
                        props.as_object_mut().unwrap().remove("visual");
                        props["include_screenshot"]["default"] = json!(false);
                        props["include_screenshot"]["description"] = json!(
                            "La sesión de solo texto no adjunta imágenes. OCR y save_to pueden capturar internamente."
                        );
                        props["response_format"]["default"] = json!("text");
                        props["response_format"]["description"] = json!(
                            "La sesión de solo texto devuelve un único bloque JSON en content."
                        );
                    } else if self.image_limit.is_some() {
                        props["visual"]["default"] = json!("auto");
                    }
                }
                json!({"tools":tools})
            }
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Falta el nombre de la herramienta."));
                };
                let Some(tool) = tool_specs().iter().find(|t| t["name"] == name) else {
                    return Some(error(id, -32602, "Herramienta desconocida."));
                };
                let mut args = params.get("arguments").cloned().unwrap_or(json!({}));
                if let Err(e) = validate_args(&tool["inputSchema"], &args) {
                    return Some(error(id, -32602, &e));
                }
                if name == "desktop_execute"
                    && let Err(e) = crate::batch::plan(&args)
                {
                    return Some(error(id, -32602, &e.to_string()));
                }
                let request_limit = match media::max_images(&params["_meta"]) {
                    Ok(n) => n,
                    Err(msg) => return Some(error(id, -32602, msg)),
                };
                let limit = media::limit(self.image_limit, request_limit);
                let no_images = self.text_only || limit == Some(0);
                let text_only = self.text_only
                    || args["response_format"] == "text"
                    || (name == "desktop_execute" && args["response_format"] != "both")
                    || (self.compact && args["response_format"] != "both");
                if name == "desktop_execute" && no_images {
                    // The batch validator still checks earlier steps. Only the
                    // final observation can produce a model-facing image.
                    if let Some(last) = args["actions"].as_array_mut().and_then(|a| a.last_mut())
                        && last["action"] == "get_window_state"
                        && let Some(options) = last.get_mut("args").and_then(Value::as_object_mut)
                    {
                        options.insert("include_screenshot".into(), json!(false));
                        options.remove("visual");
                        options.remove("screenshot_region");
                    }
                }
                if no_images && name == "desktop_get_window_state" {
                    if args["visual"] == "changes" {
                        return Some(error(
                            id,
                            -32602,
                            "El modelo sólo admite texto. Usa desktop_wait o consulta los controles.",
                        ));
                    }
                    let save_image = args.get("save_to").is_some() && args.get("ocr").is_none();
                    args["include_screenshot"] = json!(save_image);
                    if !save_image {
                        args.as_object_mut().unwrap().remove("screenshot_region");
                    }
                    if args.get("ocr").is_some() && args.get("include_text").is_none() {
                        args["include_text"] = json!(false);
                    }
                } else if limit.is_some()
                    && name == "desktop_get_window_state"
                    && [
                        "visual",
                        "include_screenshot",
                        "save_to",
                        "screenshot_region",
                        "ocr",
                        "menu",
                        "find_many",
                    ]
                    .iter()
                    .all(|k| args.get(*k).is_none())
                    && args["capture_backend"] != "screen_gdi"
                    && args["include_text"] != false
                {
                    args["visual"] = json!("auto");
                }
                let output = (|| -> Result<Value> {
                    if self.desktop.is_none() {
                        self.desktop = Some(Desktop::new()?);
                    }
                    self.desktop
                        .as_mut()
                        .unwrap()
                        .execute(name.strip_prefix("desktop_").unwrap(), args)
                })();
                match output {
                    Ok(mut value) => {
                        let mut content = Vec::new();
                        if limit == Some(1) && value["screenshots"][0]["historical"] == true {
                            value["screenshots"].as_array_mut().unwrap().remove(0);
                            value["changes"]
                                .as_object_mut()
                                .unwrap()
                                .remove("previous_sample");
                        }
                        if let Some(shots) =
                            value.get_mut("screenshots").and_then(Value::as_array_mut)
                        {
                            for shot in shots {
                                if let Some(url) =
                                    shot.as_object_mut().and_then(|s| s.remove("url"))
                                    && !no_images
                                    && let Some(data) = url
                                        .as_str()
                                        .and_then(|s| s.strip_prefix("data:image/png;base64,"))
                                {
                                    content.push(
                                        json!({"type":"image","mimeType":"image/png","data":data}),
                                    );
                                }
                            }
                        }
                        content.insert(
                            0,
                            json!({"type":"text","text":serde_json::to_string(&value).unwrap()}),
                        );
                        let mut result = json!({"content":content,"isError":false});
                        if !text_only {
                            result["structuredContent"] = json!({"result":value});
                        }
                        result
                    }
                    Err(e) => {
                        let value = crate::errors::value(&e);
                        let mut result = json!({"content":[{"type":"text","text":value.to_string()}],"isError":true});
                        if !text_only {
                            result["structuredContent"] = json!({"error":value});
                        }
                        result
                    }
                }
            }
            _ => return Some(error(id, -32601, "Método desconocido.")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

pub fn serve(input: impl BufRead, output: impl Write + Send) -> Result<()> {
    serve_with_profile(input, output, false)
}

pub fn serve_with_profile(
    input: impl BufRead,
    output: impl Write + Send,
    text_only: bool,
) -> Result<()> {
    serve_with_options(input, output, text_only, false)
}

pub fn serve_with_options(
    mut input: impl BufRead,
    output: impl Write + Send,
    text_only: bool,
    compact: bool,
) -> Result<()> {
    let image_limit = match std::env::var("OMNIDESKTOP_MAX_IMAGES") {
        Ok(value) => Some(
            value
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= 2)
                .ok_or_else(|| anyhow::anyhow!("OMNIDESKTOP_MAX_IMAGES debe ser 0, 1 o 2."))?,
        ),
        Err(std::env::VarError::NotPresent) => None,
        Err(_) => anyhow::bail!("OMNIDESKTOP_MAX_IMAGES debe ser 0, 1 o 2."),
    };
    // Only the dispatcher owns Desktop/COM state. The reader stays responsive
    // to cancellation even while a UIA worker or a conditional wait is busy.
    std::thread::scope(|scope| -> Result<()> {
        let output = Arc::new(Mutex::new(output));
        let pending: Arc<Mutex<HashMap<String, Cancellation>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (tx, rx) =
            mpsc::sync_channel::<(Value, bool, Option<(String, Cancellation)>, Instant)>(32);
        let worker_output = output.clone();
        let worker_pending = pending.clone();
        let rejected = Arc::new(Mutex::new(Vec::<Value>::new()));
        let worker_rejected = rejected.clone();
        let dispatcher = scope.spawn(move || -> Result<()> {
            let mut session = Session {
                text_only,
                compact,
                image_limit,
                ..Session::default()
            };
            while let Ok((request, raw_reply, token, queued)) = rx.recv() {
                let _cancel = token.as_ref().map(|(_, t)| {
                    CancelScope::enter(t.clone(), queued.elapsed().as_secs_f64() * 1000.0)
                });
                let response = if raw_reply {
                    Some(request)
                } else {
                    session.handle(request)
                };
                if let Some((id, _)) = token {
                    worker_pending.lock().unwrap().remove(&id);
                }
                if let Some(response) = response {
                    write_response(&worker_output, &response)?;
                }
                let replies = std::mem::take(&mut *worker_rejected.lock().unwrap());
                for reply in replies {
                    write_response(&worker_output, &reply)?;
                }
            }
            Ok(())
        });
        let read_result = (|| -> Result<()> {
            let mut first = true;
            loop {
                let mut frame = Vec::new();
                let size = std::io::Read::take(&mut input, (MAX_FRAME + 1) as u64)
                    .read_until(b'\n', &mut frame)?;
                if size == 0 {
                    break;
                }
                if size > MAX_FRAME {
                    anyhow::bail!("El mensaje MCP supera 16 MiB.");
                }
                let frame = initial_utf8_frame(&frame, &mut first);
                if frame.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let (request, raw_reply): (Value, bool) = match serde_json::from_slice(frame) {
                    Ok(request) => (request, false),
                    Err(_) => (
                        error(Value::Null, -32700, "No se pudo interpretar el JSON."),
                        true,
                    ),
                };
                if request["jsonrpc"] == "2.0"
                    && request.get("id").is_none()
                    && request["method"] == "notifications/cancelled"
                {
                    let id = &request["params"]["requestId"];
                    if (id.is_string() || id.is_number())
                        && let Some(token) = pending.lock().unwrap().get(&id.to_string())
                    {
                        token.cancel();
                    }
                    continue;
                }
                let mut token = None;
                if request["method"] == "tools/call"
                    && request
                        .get("id")
                        .is_some_and(|id| id.is_string() || id.is_number())
                {
                    let key = request["id"].to_string();
                    let mut map = pending.lock().unwrap();
                    if map.contains_key(&key) {
                        enqueue_rejection(
                            &rejected,
                            error(
                                request["id"].clone(),
                                -32600,
                                "Hay una solicitud pendiente con ese identificador.",
                            ),
                        )?;
                        continue;
                    }
                    let cancel = Cancellation::default();
                    map.insert(key.clone(), cancel.clone());
                    token = Some((key, cancel));
                }
                match tx.try_send((request, raw_reply, token, Instant::now())) {
                    Ok(()) => {}
                    Err(mpsc::TrySendError::Full((request, _, token, _))) => {
                        if let Some((key, _)) = token {
                            pending.lock().unwrap().remove(&key);
                        }
                        if let Some(id) = request.get("id") {
                            enqueue_rejection(
                                &rejected,
                                error(
                                    id.clone(),
                                    -32000,
                                    "La cola está llena; no se ejecutó la solicitud.",
                                ),
                            )?;
                        }
                    }
                    Err(mpsc::TrySendError::Disconnected(_)) => {
                        anyhow::bail!("Terminó el ejecutor MCP.")
                    }
                }
            }
            Ok(())
        })();
        // A closed transport never leaves a long wait/input sequence running.
        for token in pending.lock().unwrap().values() {
            token.cancel();
        }
        drop(tx);
        let dispatched = dispatcher
            .join()
            .map_err(|_| anyhow::anyhow!("Falló el ejecutor MCP."))?;
        read_result.and(dispatched)
    })
}

fn enqueue_rejection(rejected: &Mutex<Vec<Value>>, response: Value) -> Result<()> {
    let mut replies = rejected.lock().unwrap();
    if replies.len() >= 32 {
        anyhow::bail!("El cliente excedió el límite de solicitudes pendientes.");
    }
    replies.push(response);
    Ok(())
}

fn write_response(output: &Mutex<impl Write>, response: &Value) -> Result<()> {
    let mut output = output
        .lock()
        .map_err(|_| anyhow::anyhow!("Falló la salida MCP."))?;
    serde_json::to_writer(&mut *output, response)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

fn initial_utf8_frame<'a>(frame: &'a [u8], first: &mut bool) -> &'a [u8] {
    if std::mem::take(first) {
        frame.strip_prefix(b"\xef\xbb\xbf").unwrap_or(frame)
    } else {
        frame
    }
}

/// Persistent native JSONL CLI: {id,method,params} -> {id,ok,result|error}.
/// This is deliberately a different adapter from MCP, with shared Desktop state.
pub fn serve_native(mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut desktop = None;
    let mut first = true;
    loop {
        let mut frame = Vec::new();
        let size = std::io::Read::take(&mut input, (MAX_FRAME + 1) as u64)
            .read_until(b'\n', &mut frame)?;
        if size == 0 {
            return Ok(());
        }
        if size > MAX_FRAME {
            anyhow::bail!("El mensaje de la CLI supera 16 MiB.");
        }
        let frame = initial_utf8_frame(&frame, &mut first);
        if frame.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let response = match serde_json::from_slice::<Value>(frame) {
            Err(_) => {
                json!({"id":null,"ok":false,"error":crate::errors::value(&crate::errors::fail("INVALID_PARAMS", "La solicitud JSON es inválida.", json!({})))})
            }
            Ok(request) => {
                let id = request.get("id").cloned().unwrap_or(Value::Null);
                let result = (|| -> Result<Value> {
                    let method = request["method"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("method debe ser texto."))?;
                    let args = request.get("params").cloned().unwrap_or(json!({}));
                    let tool = tool_specs()
                        .iter()
                        .find(|t| t["name"] == format!("desktop_{method}"))
                        .ok_or_else(|| anyhow::anyhow!("Método desconocido."))?;
                    validate_args(&tool["inputSchema"], &args).map_err(anyhow::Error::msg)?;
                    if desktop.is_none() {
                        desktop = Some(Desktop::new()?);
                    }
                    desktop.as_mut().unwrap().execute(method, args)
                })();
                match result {
                    Ok(result) => json!({"id":id,"ok":true,"result":result}),
                    Err(error) => json!({"id":id,"ok":false,"error":crate::errors::value(&error)}),
                }
            }
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_limits_are_negotiated_and_cannot_override_text_only() {
        for (forced, max, text) in [
            (true, 2, true),
            (false, 0, true),
            (false, 1, false),
            (false, 2, false),
        ] {
            let mut session = Session {
                text_only: forced,
                ..Session::default()
            };
            let init = session
                .handle(json!({"jsonrpc":"2.0","id":1,"method":"initialize",
                "params":{"protocolVersion":VERSION,"clientInfo":{"name":"QA"},
                "capabilities":{"experimental":{(media::MODEL_INPUT):{"maxImages":max}}}}}))
                .unwrap();
            assert!(init.get("error").is_none());
            assert_eq!(session.text_only, text);
            session.handle(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
            let list = session
                .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
                .unwrap();
            let visual = &list["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == "desktop_get_window_state")
                .unwrap()["inputSchema"]["properties"]["visual"];
            assert_eq!(visual.is_null(), text);
            if !text {
                assert_eq!(visual["default"], "auto");
            }
        }
        assert_eq!(media::limit(Some(1), Some(2)), Some(1));
        assert_eq!(media::limit(Some(2), Some(0)), Some(0));
        assert!(media::max_images(&json!({(media::MODEL_INPUT):{"maxImages":-1}})).is_err());
    }
    #[test]
    fn compact_profile_advertises_single_json_without_changing_vision() {
        let mut session = Session {
            initialized: true,
            ready: true,
            compact: true,
            ..Session::default()
        };
        let reply = session
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .unwrap();
        assert!(!session.text_only);
        assert!(
            reply["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["inputSchema"]["properties"]["response_format"]["default"] == "text")
        );
        assert!(
            validate_method(
                "type_text",
                &json!({"window":{"id":1},"text":"QA","response_format":"text"})
            )
            .is_ok()
        );
    }
    #[test]
    fn performance_options_are_strict_and_keep_legacy_defaults() {
        assert!(validate_method("click",&json!({"window":{"id":1},"x":1,"y":2,"include_effects":false,"include_timing":true,"wait_until":{"name":"Listo","enabled":true},"wait_timeout_ms":50})).is_ok());
        assert!(
            validate_method(
                "click",
                &json!({"window":{"id":1},"x":1,"y":2,"include_timing":"yes"})
            )
            .is_err()
        );
        assert!(
            validate_method(
                "click",
                &json!({"window":{"id":1},"x":1,"y":2,"wait_until":{"text":"Listo"}})
            )
            .is_err()
        );
        let specs = tool_specs();
        assert_eq!(specs.len(), 15);
        let tool = |name: &str| specs.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(
            tool("desktop_activate_window")["inputSchema"]["properties"]["settle_ms"]["default"],
            0
        );
        assert_eq!(
            tool("desktop_type_text")["inputSchema"]["properties"]["settle_ms"]["default"],
            300
        );
    }
    #[test]
    fn strict_nested_objects_arrays_and_wait_union() {
        assert!(validate_method("get_window_state", &json!({"window":{"hwnd":123}})).is_err());
        assert!(validate_method("get_window_state", &json!({"window":{"id":123.5}})).is_err());
        assert!(
            validate_method(
                "get_window_state",
                &json!({"window":{"id":123,"extra":true}})
            )
            .is_err()
        );
        assert!(
            validate_method(
                "press_key",
                &json!({"window":{"id":1},"keys":["ArrowUp"],"repeat":5})
            )
            .is_ok()
        );
        assert!(validate_method("press_key", &json!({"window":{"id":1},"keys":[2]})).is_err());
        assert!(
            validate_method(
                "press_key",
                &json!({"window":{"id":1},"keys":["a"],"key":"a"})
            )
            .is_err()
        );
        assert!(validate_method("wait", &json!({"until":{"window_appears":{"pid":1}}})).is_ok());
        assert!(
            validate_method(
                "wait",
                &json!({"until":{"window_appears":{"pid":1},"idle":{"pid":1}}})
            )
            .is_err()
        );
    }
    #[test]
    fn lifecycle_and_errors() {
        let input = concat!(
            "{bad}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"unknown\",\"clientInfo\":{\"name\":\"test\",\"version\":\"1\"},\"capabilities\":{}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"desktop_click\",\"arguments\":{\"window\":{\"id\":0},\"x\":1,\"y\":1}}}\n"
        );
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output).unwrap();
        let rows: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0]["error"]["code"], -32700);
        assert_eq!(rows[1]["error"]["code"], -32000);
        assert_eq!(rows[2]["result"]["protocolVersion"], VERSION);
        assert_eq!(rows[3]["result"]["tools"].as_array().unwrap().len(), 15);
        assert_eq!(rows[4]["error"]["code"], -32602);
    }
    #[test]
    fn mcp_accepts_a_bom_only_at_stream_start() {
        let input = concat!(
            "\u{feff}{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\",\"clientInfo\":{\"name\":\"test\",\"version\":\"1\"},\"capabilities\":{}}}\n",
            "\u{feff}{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
        );
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output).unwrap();
        let rows: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[0]["result"]["protocolVersion"], VERSION);
        assert_eq!(rows[1]["error"]["code"], -32700);
    }
    #[test]
    fn rejects_oversized_frames() {
        let input = vec![b'x'; MAX_FRAME + 1];
        assert!(serve(input.as_slice(), Vec::new()).is_err());
    }
    #[test]
    fn native_cli_reports_errors_and_continues() {
        let mut output = Vec::new();
        let input = b"bad\n{\"id\":1,\"method\":5}\n{\"id\":2,\"method\":\"unknown\"}\n";
        serve_native(input.as_slice(), &mut output).unwrap();
        let rows: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r["ok"] == false));
        assert_eq!(rows[2]["id"], 2);
    }
}
