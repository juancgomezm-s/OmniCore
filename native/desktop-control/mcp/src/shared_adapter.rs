//! Claude-facing adapter: window families, verified actions and compact observations.
use crate::{
    batch,
    errors::{self, Failure, fail},
    indicator::{Indicator, Scope},
    media, observation,
    task_switcher::{
        CardPoint, DEFAULT_SWITCHER_TIMEOUT_MS, TaskSwitcher, foreground, input_stamp,
    },
};
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use desktop_engine::{server::Server, windowing};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};
pub struct Desktop {
    engine: Server,
    output: PathBuf,
    windows: HashMap<u64, Value>,
    states: HashMap<u64, Value>,
    indicator: Indicator,
    scope: Scope,
    request: u64,
    os: crate::compatibility::WindowsVersion,
    user_cancelled: bool,
    form: Option<FormView>,
}
/// The observation shared by the consecutive writes of the running form.
struct FormView {
    scopes: desktop_engine::form_scopes::Bindings,
    selectors: Vec<Value>,
    snapshot: Option<Value>,
    retain: bool,
    selector_to_revalidate: Option<Value>,
}
fn handle(w: &Value) -> Result<u64> {
    w["id"]
        .as_u64()
        .or_else(|| {
            w["id"]
                .as_str()
                .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        })
        .ok_or_else(|| {
            fail(
                "INVALID_PARAMS",
                "window.id debe ser un entero positivo.",
                json!({}),
            )
        })
}
fn public_window(mut w: Value) -> Result<Value> {
    w["id"] = json!(handle(&w)?);
    Ok(w)
}
fn numeric(v: &Value) -> u64 {
    v.as_u64()
        .or_else(|| {
            v.as_str()
                .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        })
        .unwrap_or(0)
}
impl Desktop {
    pub fn new() -> Result<Self> {
        let output = std::env::temp_dir()
            .join("OmniDesktopControl")
            .join(uuid::Uuid::new_v4().to_string());
        let mut engine = Server::new(output.clone(), 120.0, true);
        engine.allow_visible_pixel_capture();
        engine.allow_owned_popup_input();
        if std::env::var_os("OMNIDESKTOP_UIA_HOST").is_none_or(|mode| mode != "oneshot") {
            engine.enable_persistent_uia();
        }
        Ok(Self {
            engine,
            output,
            windows: HashMap::new(),
            states: HashMap::new(),
            indicator: Indicator::new()?,
            scope: Scope::Window,
            request: 0,
            os: crate::compatibility::WindowsVersion::current()?,
            user_cancelled: false,
            form: None,
        })
    }
    fn call(&mut self, method: &str, p: Value) -> Result<Value> {
        desktop_engine::operation::check()?;
        let _span = desktop_engine::operation::span(match method {
            "get_window" => "engine.window",
            "list_windows" => "engine.inventory",
            "get_window_state" => "engine.observe",
            _ => "engine.action",
        });
        self.request += 1;
        let r = self
            .engine
            .dispatch(json!({"id":self.request,"method":method,"params":p}));
        if r["ok"] != true {
            let mut e = r["error"].clone();
            if matches!(
                e["code"].as_str(),
                Some("STALE_OBSERVATION" | "STALE_SCREENSHOT" | "ELEMENT_CHANGED")
            ) {
                e["context"]["native_code"] = e["code"].clone();
                e["code"] = json!("SNAPSHOT_STALE");
            }
            return Err(anyhow::Error::new(
                desktop_engine::server::Error::from_value(&e),
            ));
        }
        Ok(r["result"].clone())
    }
    fn target(&mut self, p: &Value) -> Result<(u64, Value)> {
        let id = handle(&p["window"])?;
        let w = self.call("get_window", json!({"id":format!("0x{id:x}")}))?;
        if p["window"].get("pid").is_some_and(|pid| pid != &w["pid"]) {
            return Err(fail(
                "SNAPSHOT_STALE",
                "CambiÃ³ el PID de la ventana.",
                json!({"current":public_window(w)?}),
            ));
        }
        if let Some(app) = p["window"]["app"].as_str() {
            let current = w["app"].as_str().unwrap_or("");
            let name = std::path::Path::new(current)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            if !app.eq_ignore_ascii_case(current) && !app.eq_ignore_ascii_case(&name) {
                return Err(fail(
                    "WINDOW_APP_MISMATCH",
                    "CambiÃ³ la aplicaciÃ³n seleccionada.",
                    json!({}),
                ));
            }
        }
        if self
            .windows
            .get(&id)
            .is_some_and(|old| old["identity"] != w["identity"])
        {
            return Err(fail(
                "SNAPSHOT_STALE",
                "CambiÃ³ la identidad del proceso o de la ventana.",
                json!({}),
            ));
        }
        self.windows.insert(id, w.clone());
        Ok((id, w))
    }
    fn inventory(&mut self, p: &Value) -> Result<Vec<Value>> {
        let list = self.call("list_windows", json!({"pid":p["pid"]}))?;
        let mut rows = Vec::new();
        for w in list.as_array().into_iter().flatten() {
            let id = handle(w)?;
            if p["include_zero_size"] != true
                && (w["bounds"]["width"].as_i64().unwrap_or(0) <= 0
                    || w["bounds"]["height"].as_i64().unwrap_or(0) <= 0)
            {
                continue;
            }
            if p["include_minimized"] == false && w["minimized"] == true {
                continue;
            }
            if p.get("pid").is_some_and(|pid| pid != &w["pid"]) {
                continue;
            }
            if p["title_contains"].as_str().is_some_and(|s| {
                !w["title"]
                    .as_str()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&s.to_lowercase())
            }) {
                continue;
            }
            if p["class_name"]
                .as_str()
                .is_some_and(|s| !s.eq_ignore_ascii_case(w["class_name"].as_str().unwrap_or("")))
            {
                continue;
            }
            if p["kind"].as_str().is_some_and(|s| w["kind"] != s) {
                continue;
            }
            if let Some(app) = p["app"].as_str() {
                let value = w["app"].as_str().unwrap_or("");
                if !app.eq_ignore_ascii_case(value)
                    && !std::path::Path::new(value)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(app)
                {
                    continue;
                }
            }
            if let Some(owner) = p["owned_by"].as_u64()
                && (id == owner
                    || (numeric(&w["root_owner_id"]) != owner && numeric(&w["owner_id"]) != owner))
            {
                continue;
            }
            self.windows.insert(id, w.clone());
            rows.push(public_window(w.clone())?);
        }
        rows.sort_by_key(|w| w["z_order"].as_u64().unwrap_or(u64::MAX));
        Ok(rows)
    }
    fn raw_state(&mut self, id: u64, w: Value, p: &Value) -> Result<Value> {
        let requested = p
            .get("capture_backend")
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| anyhow!("capture_backend debe ser texto."))
            })
            .transpose()?;
        let backend = self.os.capture_backend(requested)?;
        let mut observation = json!({
                "window":w,
                "include_screenshot":p.get("include_screenshot").cloned().unwrap_or(json!(true)),
                "include_text":p.get("include_text").cloned().unwrap_or(json!(true)),
                "input_only":p["input_only"]==true,
                "capture_backend":backend,
                "snapshot_ttl_s":p.get("snapshot_ttl_s").cloned().unwrap_or(json!(120)),
                "image_scale":p.get("image_scale").cloned().unwrap_or(json!(1.0)),
                "max_elements":p["max_nodes"].as_u64().unwrap_or(300).min(500)
        });
        if let Some(region) = p.get("screenshot_region") {
            observation["screenshot_region"] = region.clone();
        }
        // Textual lookups only return matched controls. Keep the tree current
        // but hydrate content only for the values the caller actually requests.
        if p["include_screenshot"] == false && p.get("visual").is_none() {
            if let Some(queries) = p.get("find_many") {
                observation["lookup_queries"] = queries.clone();
            } else if let Some(query) = p.get("find") {
                observation["lookup_queries"] = json!([query]);
            }
        }
        if let Some(form) = &self.form
            && observation.get("lookup_queries").is_some()
        {
            observation["scope_types"] = form.scopes.types();
            observation["form_lookup"] = json!(true);
        }
        let is_form_lookup = observation["form_lookup"] == true;
        let adaptive = media::automatic(p) || p["visual"] == "changes";
        let mut state = if adaptive {
            let _span = desktop_engine::operation::span("engine.observe");
            let mut current = self
                .engine
                .observe_adaptive(&observation, &|window, a| media::decide(p, window, a))?;
            if media::unsafe_geometry(&current["accessibility"]) {
                current["visual_omitted"] =
                    json!("No se pudo comprobar el Ã¡rea de los campos protegidos.");
            }
            if let Some(shot) = current["screenshots"]
                .get_mut(0)
                .and_then(Value::as_object_mut)
            {
                shot.remove("path");
            }
            current
        } else {
            self.call("get_window_state", observation)?
        };
        if is_form_lookup && let Some(form) = &mut self.form {
            form.scopes
                .observe(&state)
                .map_err(|e| Failure(e.value()))?;
        }
        state["window"] = public_window(state["window"].clone())?;
        state["snapshot_id"] = state["observation_id"].clone();
        state["capture_backend"] = json!(backend);
        state["windows_version"] = json!(self.os);
        state["enabled"] = w["enabled"].clone();
        state["blocked_by"] = json!(windowing::blocked_by(id as isize).map(|v| numeric(&v["id"])));
        if let Some(path) = p["save_to"].as_str() {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err(fail(
                    "INVALID_PARAMS",
                    "save_to debe ser una ruta absoluta.",
                    json!({}),
                ));
            }
            let url = state["screenshots"][0]["url"].as_str().ok_or_else(|| {
                fail("INVALID_PARAMS", "save_to requiere una captura.", json!({}))
            })?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(url.strip_prefix("data:image/png;base64,").unwrap_or(""))?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|e| {
                    fail(
                        "EVIDENCE_WRITE_FAILED",
                        &e.to_string(),
                        json!({"save_to":path}),
                    )
                })?;
            file.write_all(&bytes)?;
            state["saved_to"] = json!(path);
        }
        // Retain geometry for actions, never copy the encoded pixels into the cache.
        let shots = state["screenshots"].take();
        let mut retained = state.clone();
        retained["screenshots"] = Value::Array(
            shots
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .map(|shot| {
                    Value::Object(
                        shot.iter()
                            .filter(|(k, _)| k.as_str() != "url")
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                    )
                })
                .collect(),
        );
        state["screenshots"] = shots;
        if self.states.len() >= 64 {
            self.states.clear();
        }
        self.states.insert(id, retained);
        Ok(state)
    }
    fn changes(&mut self, id: u64, w: Value, p: &Value) -> Result<Value> {
        let roi = &p["screenshot_region"];
        let pixels = roi["width"].as_u64().unwrap_or(0) * roi["height"].as_u64().unwrap_or(0);
        if !(1..=media::MAX_CHANGE_PIXELS).contains(&pixels)
            || ["save_to", "find", "menu", "ocr"]
                .iter()
                .any(|key| p.get(*key).is_some())
            || p["include_screenshot"] == false
            || p["capture_backend"] == "screen_gdi"
        {
            return Err(fail(
                "INVALID_PARAMS",
                "changes requiere screenshot_region de hasta 307200 pÃ­xeles y captura de ventana, sin find, menu, ocr ni save_to.",
                json!({}),
            ));
        }
        let _deadline = desktop_engine::operation::DeadlineScope::enter(Duration::from_secs(3));
        let start = Instant::now();
        let mut times = [0u64; 3];
        let mut frames = [Value::Null, Value::Null, Value::Null];
        let mut state = Value::Null;
        let mut options = p.clone();
        options["include_text"] = json!(true);
        options["include_screenshot"] = json!(true);
        for i in 0..3 {
            if i > 0 {
                let next = Duration::from_millis(i as u64 * 180);
                desktop_engine::operation::sleep(next.saturating_sub(start.elapsed()))?;
            }
            state = self.raw_state(id, w.clone(), &options)?;
            if state["window"]["bounds"] != w["bounds"] {
                return Err(fail(
                    "WINDOW_CHANGED",
                    "La ventana se moviÃ³ durante la secuencia.",
                    json!({}),
                ));
            }
            let shot = state["screenshots"].get_mut(0).ok_or_else(|| {
                fail(
                    "CAPTURE_REDACTED",
                    "No se pudo comprobar el Ã¡rea de los campos protegidos.",
                    json!({}),
                )
            })?;
            if i > 0 && shot["bounds"] != frames[0]["bounds"] {
                return Err(fail(
                    "WINDOW_CHANGED",
                    "CambiÃ³ el Ã¡rea de captura.",
                    json!({}),
                ));
            }
            frames[i] = shot.take();
            times[i] = start.elapsed().as_millis() as u64;
        }
        desktop_engine::operation::check()?;
        let (shots, changes) = media::summarize(frames, times);
        state["screenshots"] = Value::Array(shots);
        state["changes"] = changes;
        if p["include_text"] == false {
            state.as_object_mut().unwrap().remove("accessibility");
        }
        Ok(observation::render(
            state,
            p["detail"].as_str().unwrap_or("tree"),
        ))
    }
    fn get_state(&mut self, id: u64, w: Value, p: &Value) -> Result<Value> {
        if let Some(queries) = p["find_many"].as_array() {
            if [
                "menu",
                "find",
                "ocr",
                "visual",
                "screenshot_region",
                "save_to",
            ]
            .iter()
            .any(|key| p.get(*key).is_some())
                || p["include_screenshot"] == true
                || p["include_text"] == false
                || queries.iter().any(|query| {
                    ["name", "control_type"]
                        .iter()
                        .any(|key| query[*key].as_str().is_some_and(|s| s.trim().is_empty()))
                })
            {
                return Err(fail(
                    "INVALID_PARAMS",
                    "find_many requiere consultas de accesibilidad sin imagen ni otra modalidad.",
                    json!({}),
                ));
            }
            let mut options = p.clone();
            options["include_screenshot"] = json!(false);
            if options.get("max_nodes").is_none() {
                options["max_nodes"] = json!(500);
            }
            let state = self.raw_state(id, w, &options)?;
            let findings: Vec<_> = queries
                .iter()
                .map(|query| {
                    let mut result = observation::find_controls(
                        &state["window"],
                        &state["accessibility"],
                        query,
                    );
                    result.as_object_mut().unwrap().remove("window");
                    result
                })
                .collect();
            return Ok(json!({
                "window":{"id":state["window"]["id"],"pid":state["window"]["pid"],"title":state["window"]["title"]},
                "snapshot_id":state["snapshot_id"],"findings":findings
            }));
        }
        if p["visual"] == "changes" {
            return self.changes(id, w, p);
        }
        if media::automatic(p) && p["capture_backend"] == "screen_gdi" {
            return Err(fail(
                "INVALID_PARAMS",
                "La selecciÃ³n automÃ¡tica requiere captura de ventana.",
                json!({}),
            ));
        }
        if p.get("screenshot_region").is_some()
            && (p["include_screenshot"] == false
                || p.get("menu").is_some()
                || p.get("ocr").is_some())
        {
            return Err(fail(
                "INVALID_PARAMS",
                "screenshot_region requiere una captura. Consulta menu u OCR en otra llamada.",
                json!({}),
            ));
        }
        if let Some(options) = p.get("menu") {
            if p.get("find").is_some()
                || p.get("ocr").is_some()
                || p.get("save_to").is_some()
                || p["include_screenshot"] == true
            {
                return Err(fail(
                    "INVALID_PARAMS",
                    "La lectura de menÃºs requiere una llamada separada de find, OCR y captura.",
                    json!({}),
                ));
            }
            let started = Instant::now();
            let mut menu = match crate::menu::inspect(id, options)? {
                Some(menu) => menu,
                None => {
                    let mut visible = self.engine.inspect_menu(id as isize)?;
                    if let Some(items) = visible["items"].as_array_mut() {
                        let original = items.len();
                        items.truncate(options["max_items"].as_u64().unwrap_or(500) as usize);
                        let count = items.len();
                        visible["node_count"] = json!(count);
                        if count < original {
                            visible["truncated"] = json!(true);
                        }
                    }
                    if options["path"]
                        .as_array()
                        .is_some_and(|path| !path.is_empty())
                    {
                        return Err(fail(
                            "MENU_SEARCH_INCOMPLETE",
                            "SÃ³lo se pudieron leer las opciones visibles. Observa el submenÃº abierto para continuar.",
                            json!({"path":options["path"],"visible_menu":visible}),
                        ));
                    }
                    visible
                }
            };
            let (_, current) = self.target(p)?;
            if current["identity"] != w["identity"] {
                return Err(fail(
                    "WINDOW_CHANGED",
                    "La ventana cambiÃ³ durante la lectura del menÃº.",
                    json!({}),
                ));
            }
            if options["format"] == "outline" {
                crate::menu::outline(&mut menu);
            }
            return Ok(
                json!({"window":public_window(current)?,"read_only":true,"menu":menu,
                "elapsed_ms":started.elapsed().as_millis()}),
            );
        }
        if let Some(find) = p.get("find") {
            if ["name", "control_type"].iter().any(|key| {
                find[*key]
                    .as_str()
                    .is_some_and(|value| value.trim().is_empty())
            }) || p["include_text"] == false
                || p.get("ocr").is_some()
            {
                return Err(fail(
                    "INVALID_PARAMS",
                    "find requiere nombre o tipo, accesibilidad habilitada y una llamada separada de OCR.",
                    json!({}),
                ));
            }
            let mut options = p.clone();
            if p.get("include_screenshot").is_none() && !media::automatic(p) {
                options["include_screenshot"] = json!(p.get("screenshot_region").is_some());
            }
            if p.get("max_nodes").is_none() {
                options["max_nodes"] = json!(500);
            }
            let state = self.raw_state(id, w, &options)?;
            return Ok(observation::find(&state, find));
        }
        let mut state = if let Some(options) = p.get("ocr") {
            if let Some(gutter) = options["ignore_left_px"].as_u64()
                && gutter > 0
                && options["region"]["width"]
                    .as_u64()
                    .is_none_or(|w| w <= gutter)
            {
                return Err(fail(
                    "INVALID_PARAMS",
                    "Indica una regiÃ³n OCR mÃ¡s ancha que el margen izquierdo excluido.",
                    json!({"ignore_left_px":gutter}),
                ));
            }
            let mut capture = p.clone();
            let want_image = p["include_screenshot"] != false;
            if p["capture_backend"] == "screen_gdi" {
                return Err(fail(
                    "INVALID_PARAMS",
                    "Usa WGC o PrintWindow para capturar la ventana seleccionada con OCR.",
                    json!({}),
                ));
            }
            capture["include_text"] = json!(true);
            capture["max_nodes"] = json!(500);
            // A region always requires OCR. Capture it with the accessibility
            // pass used to locate password fields, and omit the image in the reply if requested.
            capture["include_screenshot"] = json!(
                want_image
                    || options.get("region").is_some()
                    || options.get("query").is_none()
                    || p.get("save_to").is_some()
            );
            let mut state = self.raw_state(id, w.clone(), &capture)?;
            let result = if let Some(semantic) = crate::ocr::from_accessibility(&state, options) {
                semantic
            } else {
                if state["screenshots"][0]["url"].is_null() {
                    capture["include_screenshot"] = json!(true);
                    state = self.raw_state(id, w, &capture)?;
                }
                crate::ocr::recognize(&state, options)?
            };
            if !want_image && let Some(shots) = state["screenshots"].as_array_mut() {
                for shot in shots {
                    shot.as_object_mut().unwrap().remove("url");
                }
            }
            state["text_search"] = result;
            state
        } else {
            self.raw_state(id, w, p)?
        };
        if p["include_text"] == false {
            state.as_object_mut().unwrap().remove("accessibility");
        }
        Ok(observation::render(
            state,
            p["detail"].as_str().unwrap_or("tree"),
        ))
    }
    fn effects(&mut self, id: u64, pid: Value, before: &[Value]) -> Result<Value> {
        let _span = desktop_engine::operation::span("effects");
        // Include windows opened by another process too (for example a launched
        // application). These are observed deltas, not a claim of causality.
        let after = self.inventory(&json!({}))?;
        let identity = |w: &Value| (numeric(&w["id"]), w["identity"].to_string());
        let before_ids: HashSet<_> = before.iter().map(identity).collect();
        let after_ids: HashSet<_> = after.iter().map(identity).collect();
        let new: Vec<_> = after
            .iter()
            .filter(|w| !before_ids.contains(&identity(w)))
            .cloned()
            .collect();
        let closed: Vec<_> = before
            .iter()
            .filter(|w| !after_ids.contains(&identity(w)))
            .map(|w| w["id"].clone())
            .collect();
        let fg = foreground();
        let foreground = self
            .call("get_window", json!({"id":format!("0x{fg:x}")}))
            .ok()
            .and_then(|v| public_window(v).ok())
            .unwrap_or(json!({"id":fg}));
        let focus = if foreground["pid"] == pid {
            self.engine.inspect_focus(fg as isize).ok().and_then(|v|v.get("focused_element").filter(|v|v.is_object()).cloned()).map(|e|json!({"name":e["name"],"control_type":observation::control_type(e["control_type_id"].as_i64().unwrap_or(0))})).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        desktop_engine::operation::check()?;
        Ok(
            json!({"new_windows":new,"closed_windows":closed,"foreground":foreground,"focus":focus,"menu_mode":windowing::gui(id as isize)["menu_mode"],"target_enabled":windowing::enabled(id as isize),"scope":"visible-desktop-observed-changes-not-causality"}),
        )
    }
    fn check_modal(&self, id: u64) -> Result<()> {
        if let Some(modal) = windowing::blocked_by(id as isize) {
            let a = self
                .engine
                .inspect_accessibility(numeric(&modal["id"]) as isize, 500)
                .unwrap_or(Value::Null);
            return Err(fail(
                "TARGET_BLOCKED_BY_MODAL",
                "Un diÃ¡logo modal bloquea la ventana de destino.",
                json!({"blocked_by":public_window(modal.clone())?,"dialog":observation::dialog(&modal,&a)}),
            ));
        }
        Ok(())
    }
    fn prepare(
        &mut self,
        id: u64,
        w: &Value,
        activate: &str,
        direct_timeout_ms: u64,
        direct_ms: &mut Option<u128>,
    ) -> Result<()> {
        if activate == "never" {
            if !windowing::focus_matches(id as isize, true) {
                return Err(fail(
                    "FOCUS_DENIED",
                    "El destino estÃ¡ en segundo plano.",
                    json!({"target_kind":w["kind"],"root_owner_id":w["root_owner_id"],"menu_mode":windowing::gui(id as isize)["menu_mode"],"action_started":false}),
                ));
            }
            return Ok(());
        }
        if w["kind"] == "menu" || windowing::gui(id as isize)["menu_mode"] == true {
            if windowing::focus_matches(id as isize, true) {
                return Ok(());
            }
            return Err(fail(
                "FOCUS_DENIED",
                "Activa la ventana propietaria del menÃº.",
                json!({"target_kind":w["kind"],"root_owner_id":w["root_owner_id"],"menu_mode":true}),
            ));
        }
        if activate == "always" || !windowing::focus_matches(id as isize, true) {
            let started = Instant::now();
            let result = self.call(
                "activate_window",
                json!({"window":w,"timeout_ms":direct_timeout_ms}),
            );
            *direct_ms = Some(started.elapsed().as_millis());
            result?;
            self.states.remove(&id);
        }
        Ok(())
    }
    fn switch_to(
        &mut self,
        origin: u64,
        id: u64,
        target: &Value,
        before: &[Value],
        timeout_ms: u64,
    ) -> Result<(&'static str, String, Value)> {
        let started = Instant::now();
        let title = target["title"].as_str().unwrap_or_default();
        if title.trim().is_empty()
            || target["kind"] != "top"
            || before.iter().any(|w| {
                numeric(&w["id"]) != id
                    && w["title"]
                        .as_str()
                        .is_some_and(|other| other.eq_ignore_ascii_case(title))
            })
        {
            let elapsed = started.elapsed().as_millis();
            return Err(fail(
                "TASK_SWITCHER_UNAVAILABLE",
                "El destino necesita un tÃ­tulo Ãºnico y debe ser una ventana principal.",
                json!({"stage":"preflight","selector_opened":false,"card_found":false,
                    "selection_sent":false,"target_id":id,"target_pid":target["pid"],
                    "foreground":crate::task_switcher::foreground_details(),
                    "elapsed_ms":elapsed,"phase_ms":{"preflight":elapsed}}),
            ));
        }
        self.states.remove(&id);
        let (indicator_window, indicator_scope) = if target["minimized"] == true {
            (origin, Scope::Screen)
        } else {
            (id, self.scope)
        };
        self.indicator.show(
            indicator_window as usize,
            indicator_scope,
            "Activando Â· selector de Windows",
            false,
        )?;
        let mut stage = "open";
        let mut phase_started = Instant::now();
        let mut phase_ms = serde_json::Map::new();
        phase_ms.insert(
            "preflight".into(),
            json!(phase_started.duration_since(started).as_millis()),
        );
        let mut selector_id = None;
        let mut card_source = None;
        let mut click_point = None;
        let mut semantic_candidate = false;
        let mut selection_confirmed = false;
        let result: Result<_> = (|| {
            let mut phase = |next: &'static str| {
                let now = Instant::now();
                phase_ms.insert(
                    stage.into(),
                    json!(now.duration_since(phase_started).as_millis()),
                );
                stage = next;
                phase_started = now;
            };
            let switcher = TaskSwitcher::open(origin)?;
            selector_id = Some(switcher.hwnd());
            phase("find_card");
            let expected_input = input_stamp()?;
            let (point, source) = match switcher.card(&self.engine, title)? {
                Some(point) => (point, "accessibility"),
                None => {
                    let (_, shell) = self.target(&json!({"window":{"id":switcher.hwnd()}}))?;
                    let backend = self.os.capture_backend(None)?;
                    let state = self.call(
                        "get_window_state",
                        json!({
                            "window":shell,"include_screenshot":true,"include_text":false,
                            "capture_backend":backend,"image_scale":1.0
                        }),
                    )?;
                    (
                        CardPoint {
                            coordinates: crate::task_switcher::visual_card(&state, title, before)?,
                            source: "ocr_label",
                            element: None,
                        },
                        "ocr",
                    )
                }
            };
            card_source = Some(source);
            semantic_candidate = point.element.is_some();
            click_point = Some(
                json!({"x":point.coordinates.0,"y":point.coordinates.1,"source":point.source}),
            );
            phase("validate_target");
            let params = json!({"window":{"id":id,"pid":target["pid"]}});
            let (_, current) = self.target(&params)?;
            if current["title"] != title || current["enabled"] != true {
                return Err(fail(
                    "WINDOW_CHANGED",
                    "CambiÃ³ la ventana antes de seleccionar su tarjeta.",
                    json!({"id":id}),
                ));
            }
            phase("select");
            let (method, confirmation) =
                switcher.select(&self.engine, &point, id, expected_input, timeout_ms)?;
            selection_confirmed = true;
            phase("verify_foreground");
            let (_, current) = self.target(&params)?;
            if foreground() != id || current["title"] != title || current["enabled"] != true {
                return Err(fail(
                    "WINDOW_CHANGED",
                    "El destino cambiÃ³ tras seleccionar su tarjeta.",
                    json!({}),
                ));
            }
            Ok((source, method, confirmation))
        })();
        let finished = Instant::now();
        phase_ms.insert(
            stage.into(),
            json!(finished.duration_since(phase_started).as_millis()),
        );
        let _ = self.indicator.finish(if result.is_ok() {
            "Activada"
        } else {
            "Revisar resultado"
        });
        let mut diagnostic = json!({"stage":stage,"selector_opened":selector_id.is_some(),
                "selector_id":selector_id,"card_found":card_source.is_some(),"card_source":card_source,
                "selection_sent":selection_confirmed,"target_id":id,"target_pid":target["pid"],
                "elapsed_ms":finished.duration_since(started).as_millis(),"phase_ms":phase_ms});
        match result {
            Ok((source, method, confirmation)) => {
                diagnostic["stage"] = json!("complete");
                diagnostic["confirmation_ms"] = json!(confirmation.as_millis());
                Ok((source, method, diagnostic))
            }
            Err(error) => {
                let mut reason = errors::value(&error);
                diagnostic["selection_sent"] =
                    json!(selection_confirmed || reason["context"]["selection_sent"] == true);
                diagnostic["foreground"] = reason["context"]
                    .get("foreground")
                    .cloned()
                    .unwrap_or_else(crate::task_switcher::foreground_details);
                diagnostic["click_point"] = json!(click_point);
                diagnostic["semantic_candidate"] = json!(semantic_candidate);
                if let Some(context) = reason["context"].as_object_mut() {
                    context.extend(diagnostic.as_object().unwrap().clone());
                } else {
                    reason["context"] = diagnostic;
                }
                Err(anyhow::Error::new(Failure(reason)))
            }
        }
    }
    pub fn execute(&mut self, method: &str, p: Value) -> Result<Value> {
        let timing = p["include_timing"] == true;
        let metrics = desktop_engine::operation::Measurement::begin(timing);
        let mutating = if method == "execute" {
            batch::plan(&p)?.iter().any(batch::Step::mutates)
        } else {
            !matches!(
                method,
                "list_windows" | "get_window_state" | "wait" | "configure_indicator"
            )
        };
        if mutating && self.user_cancelled && p["resume_after_user_cancel"] != true {
            return Err(fail(
                "USER_CANCELLED",
                "El usuario tomÃ³ el control. Observa el estado y espera una nueva instrucciÃ³n antes de reanudar.",
                json!({"automatic_retry":false,"resume_after_user_cancel_required":true}),
            ));
        }
        let input_guard = mutating
            .then(desktop_engine::user_input::Scope::enter)
            .transpose()?;
        if mutating {
            self.user_cancelled = false;
        }
        let mut result = self.execute_inner(method, p, false, false);
        if input_guard
            .as_ref()
            .is_some_and(|guard| guard.interrupted())
        {
            self.user_cancelled = true;
            self.states.clear();
            if let Ok(completed) = result {
                result = Err(fail(
                    "CANCELLED",
                    "El usuario intervino. La operaciÃ³n ya devolviÃ³ un resultado; verifica el estado antes de reanudar.",
                    json!({"completed_result":completed,"user_input":true,"automatic_retry":false}),
                ));
            }
        }
        if result
            .as_ref()
            .is_err_and(|error| errors::value(error)["code"] == "INPUT_MONITOR_UNAVAILABLE")
        {
            // Unseen input may have changed anything; trust no earlier observation.
            self.states.clear();
        }
        match result {
            Ok(mut value) => {
                if timing && value.is_object() {
                    value["timing"] = metrics.value();
                }
                // list_windows remains an array; opt-in timing uses an envelope.
                else if timing {
                    value = json!({"windows":value,"timing":metrics.value()});
                }
                Ok(value)
            }
            Err(error) => {
                let mut value = errors::value(&error);
                if timing {
                    value["context"]["timing"] = metrics.value();
                }
                Err(anyhow::Error::new(Failure(value)))
            }
        }
    }
    fn execute_batch(&mut self, p: &Value) -> Result<Value> {
        let mut visual_started = false;
        if let Some(fields) = p["form"].as_array() {
            self.form = Some(FormView {
                scopes: desktop_engine::form_scopes::Bindings::new(fields),
                selectors: batch::form_writes(fields),
                snapshot: None,
                selector_to_revalidate: None,
                retain: self.engine.retain_form_writes(true),
            });
        }
        let result = self.execute_batch_inner(p, &mut visual_started);
        if self.form.take().is_some() {
            self.engine.retain_form_writes(false);
            if result.is_err() {
                // A retained view predates the writes that did complete.
                self.states.clear();
            }
        }
        if visual_started {
            let _ = self.indicator.finish(if result.is_ok() {
                "Terminado"
            } else {
                "Revisar resultado"
            });
        }
        if let Some(fields) = p["form"].as_array() {
            result.map_err(|error| batch::form_failure(fields, error))
        } else {
            result
        }
    }
    /// Resolve one control of the form. Consecutive writes share an observation
    /// while it still proves a unique, visible and enabled control; otherwise take
    /// a new one. The engine verifies the live element again before every write.
    fn form_reference(
        &mut self,
        id: u64,
        current: &Value,
        selector: &Value,
        reuse: bool,
    ) -> Result<(String, Value, bool)> {
        let Some(form) = self.form.as_ref() else {
            bail!("No hay un formulario en curso.");
        };
        if reuse
            && let Some(snapshot) = form.snapshot.as_ref()
            && let Some(state) = self.states.get(&id)
            && state["snapshot_id"] == *snapshot
            && state["window"]["bounds"] == current["bounds"]
            && let Ok((snapshot, element)) = batch::reference(&observation::find(state, selector))
        {
            desktop_engine::operation::count("form.observation_reused", 1);
            return Ok((snapshot, element, true));
        }
        let queries = form.selectors.clone();
        let state = self.raw_state(
            id,
            current.clone(),
            &json!({"include_screenshot":false,"include_text":true,"max_nodes":500,"find_many":queries}),
        )?;
        self.form.as_mut().unwrap().snapshot = Some(state["snapshot_id"].clone());
        let (snapshot, element) = batch::reference(&observation::find(&state, selector))?;
        Ok((snapshot, element, false))
    }
    /// Write one form control. Only a reference the engine rejected before acting
    /// is resolved again, once and from a new observation.
    fn form_write(
        &mut self,
        id: u64,
        current: &Value,
        step: &batch::Step,
        args: &Value,
        batch_visual: bool,
        may_have_acted: &mut bool,
    ) -> Result<Value> {
        let selector = step.element.as_ref().unwrap();
        let mut reuse = true;
        let value = loop {
            let (snapshot, element, reused) = self.form_reference(id, current, selector, reuse)?;
            let mut args = args.clone();
            args["snapshot_id"] = json!(snapshot);
            let form = self.form.as_mut().unwrap();
            let pending = form
                .scopes
                .pending(&self.states[&id], &element)
                .map_err(|e| Failure(e.value()))?;
            args["element_index"] = element;
            form.selector_to_revalidate =
                if selector.get("within_ref").is_some() || reused && step.method == "set_value" {
                    Some(
                        form.scopes
                            .selector(selector)
                            .map_err(|e| Failure(e.value()))?,
                    )
                } else {
                    None
                };
            desktop_engine::operation::check()?;
            *may_have_acted = true;
            let result = self.execute_inner(&step.method, args, true, batch_visual);
            self.form.as_mut().unwrap().selector_to_revalidate = None;
            if result.is_ok() {
                self.form.as_mut().unwrap().scopes.complete(pending);
            }
            match result {
                Err(error)
                    if reused
                        && batch::rejected_before_acting(&error)
                        && !batch::focus_lost_before_acting(&error) =>
                {
                    *may_have_acted = false;
                    reuse = false;
                }
                result => break result?,
            }
        };
        // A dependency wait ends with a newer observation of the same controls.
        // A selection may have rebuilt the form, so observe it again.
        let snapshot = if step.args.get("wait_until").is_some() || step.method == "set_value" {
            self.states.get(&id).map(|s| s["snapshot_id"].clone())
        } else {
            None
        };
        self.form.as_mut().unwrap().snapshot = snapshot;
        Ok(value)
    }
    /// The mouse never ends a request. If somebody clicked on another window, bring
    /// back the target that this batch had already activated.
    fn regain_focus(&mut self, activation: Option<&Value>, batch_visual: bool) -> Result<bool> {
        let Some(args) = activation else {
            return Ok(false);
        };
        if !desktop_engine::user_input::take_click() {
            return Ok(false);
        }
        desktop_engine::operation::count("focus.regained", 1);
        self.execute_inner("activate_window", args.clone(), true, batch_visual)?;
        if batch_visual {
            let id = handle(&args["window"])?;
            self.indicator.show(
                id as usize,
                self.scope,
                if self.form.is_some() {
                    "En curso · formulario"
                } else {
                    "En curso · lote"
                },
                false,
            )?;
        }
        Ok(true)
    }
    fn execute_batch_inner(&mut self, p: &Value, visual_started: &mut bool) -> Result<Value> {
        let form = p["form"].as_array();
        let expanded = batch::expand_form(p)?;
        let p = expanded.as_ref().unwrap_or(p);
        let steps = batch::plan(p)?;
        // Validate key sequences before any earlier step can have side effects.
        for (index, step) in steps.iter().enumerate() {
            if step.method == "press_key" {
                self.engine.validate_key_sequence(&step.args).map_err(|e| {
                    fail(
                        "INVALID_PARAMS",
                        "Secuencia de teclas invÃ¡lida.",
                        json!({"step":index,"detail":e.value()}),
                    )
                })?;
            }
        }
        let _deadline = desktop_engine::operation::DeadlineScope::enter(Duration::from_millis(
            p["timeout_ms"].as_u64().unwrap_or(15000),
        ));
        let mutates = steps.iter().any(batch::Step::mutates);
        let _lock = mutates
            .then(crate::input_lock::InputLock::acquire)
            .transpose()?;
        let selected = &p["target"];
        let reference = if let Some(title) = selected["title"].as_str() {
            let mut filters = json!({"title_contains":title});
            for key in ["pid", "app"] {
                if let Some(value) = selected.get(key) {
                    filters[key] = value.clone();
                }
            }
            let matches: Vec<_> = self
                .inventory(&filters)?
                .into_iter()
                .filter(|w| {
                    w["title"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(title))
                })
                .collect();
            if matches.len() != 1 {
                return Err(fail(
                    "BATCH_TARGET_UNRESOLVED",
                    "El tÃ­tulo exacto debe identificar una sola ventana.",
                    json!({"matched_count":matches.len(),"candidates":matches.iter().take(10).map(|w|json!({"id":w["id"],"pid":w["pid"],"title":w["title"]})).collect::<Vec<_>>(),"completed_steps":0}),
                ));
            }
            json!({"id":matches[0]["id"],"pid":matches[0]["pid"]})
        } else {
            selected.clone()
        };
        let (id, pinned) = self.target(&json!({"window":reference}))?;
        let window = json!({"id":id,"pid":pinned["pid"]});
        // Layout and task-switcher actions can change the target geometry or
        // indicator window; retain their established per-step rendering.
        let mut batch_visual = steps.iter().all(|step| {
            !matches!(
                step.method.as_str(),
                "activate_window" | "set_window_layout"
            )
        });
        let form_activation = form.is_some()
            && steps
                .first()
                .is_some_and(|step| step.method == "activate_window");
        if batch_visual || form_activation {
            self.indicator.show(
                id as usize,
                self.scope,
                if form_activation {
                    "Activando · formulario"
                } else if mutates {
                    "En curso Â· lote"
                } else {
                    "Observando Â· lote"
                },
                steps.iter().any(|step| {
                    matches!(
                        step.method.as_str(),
                        "click" | "scroll" | "drag" | "select_menu"
                    ) || step.method == "click_element" && step.args["fallback_click"] == true
                }),
            )?;
            *visual_started = true;
        }
        let summarize = mutates
            && p["include_effects"].as_bool().unwrap_or_else(|| {
                steps.last().is_some_and(batch::Step::mutates)
                    && p["actions"]
                        .as_array()
                        .and_then(|v| v.last())
                        .is_some_and(|last| last["args"].get("include_effects").is_none())
            });
        let before = summarize.then(|| self.inventory(&json!({}))).transpose()?;
        let mut results: Vec<Value> = Vec::with_capacity(steps.len());
        let mut result_bytes = 0;
        let mut screenshots = Value::Null;
        let mut activation = None;
        let mut pointer = None;
        let types = |step: &batch::Step| matches!(step.method.as_str(), "type_text" | "press_key");
        for (index, step) in steps.iter().enumerate() {
            let started = Instant::now();
            let mut may_have_acted = false;
            // A click elsewhere must not move the keyboard focus between the step
            // that places it and the one that types.
            if types(step) || steps.get(index + 1).is_some_and(types) {
                desktop_engine::user_input::keep_holding_pointer();
                pointer.get_or_insert_with(desktop_engine::user_input::hold_pointer);
            } else {
                pointer = None;
            }
            let needs_focus = step.mutates()
                && !matches!(
                    step.method.as_str(),
                    "activate_window" | "set_window_layout"
                );
            let mut regained = 0;
            let outcome = loop {
                let outcome = (|| -> Result<Value> {
                    if needs_focus && !windowing::focus_matches(id as isize, true) {
                        self.regain_focus(activation.as_ref(), batch_visual)?;
                    }
                    desktop_engine::operation::check()?;
                    let (_, current) = self.target(&json!({"window":window}))?;
                    if current["identity"] != pinned["identity"] {
                        return Err(fail(
                            "WINDOW_CHANGED",
                            "CambiÃ³ la identidad del destino del lote.",
                            json!({"id":id}),
                        ));
                    }
                    let mut args = step.scoped_args(&window);
                    if needs_focus {
                        args["activate"] = json!("never");
                    }
                    if form.is_some() && step.element.is_some() {
                        let value = self.form_write(
                            id,
                            &current,
                            step,
                            &args,
                            batch_visual,
                            &mut may_have_acted,
                        )?;
                        desktop_engine::operation::check()?;
                        return Ok(value);
                    }
                    if let Some(selector) = &step.element {
                        // Resolve from a fresh accessibility snapshot, without inferring
                        // an index or moving the focus. Native input revalidates it again.
                        let state = self.raw_state(
                        id,
                        current,
                        &json!({"include_screenshot":false,"include_text":true,"max_nodes":500,"find":selector}),
                    )?;
                        let found = observation::find(&state, selector);
                        let (snapshot, element) = batch::reference(&found)?;
                        if matches!(step.method.as_str(), "type_text" | "press_key") {
                            let focused = state["accessibility"]["elements"]
                                .as_array()
                                .is_some_and(|rows| {
                                    rows.iter().any(|row| {
                                        row["index"] == element && row["has_keyboard_focus"] == true
                                    })
                                });
                            if !focused {
                                return Err(fail(
                                    "BATCH_PRECONDITION_FAILED",
                                    "El control indicado no tiene el foco de teclado.",
                                    json!({"element":selector}),
                                ));
                            }
                        } else {
                            args["snapshot_id"] = json!(snapshot);
                            args["element_index"] = element;
                        }
                    } else if let Some(previous) = step.from_step {
                        let (snapshot, element) = batch::reference(&results[previous]["result"])?;
                        args["snapshot_id"] = json!(snapshot);
                        args["element_index"] = element;
                    }
                    desktop_engine::operation::check()?;
                    may_have_acted = step.mutates();
                    let value = if step.method == "wait" {
                        self.wait_condition(&args)?
                    } else {
                        self.execute_inner(&step.method, args, mutates, batch_visual)?
                    };
                    desktop_engine::operation::check()?;
                    if form_activation && index == 0 {
                        self.indicator.show(
                            id as usize,
                            self.scope,
                            "En curso Â· formulario",
                            false,
                        )?;
                        *visual_started = true;
                        batch_visual = true;
                    }
                    Ok(value)
                })();
                match outcome {
                    Err(error)
                        if needs_focus
                            && regained < 3
                            && batch::focus_lost_before_acting(&error) =>
                    {
                        may_have_acted = false;
                        regained += 1;
                        match self.regain_focus(activation.as_ref(), batch_visual) {
                            Ok(true) => {}
                            Ok(false) => break Err(error),
                            Err(error) => break Err(error),
                        }
                    }
                    outcome => break outcome,
                }
            };
            if step.method == "activate_window" && outcome.is_ok() {
                activation = Some(step.scoped_args(&window));
            }
            let mut value = match outcome {
                Ok(value) => value,
                Err(error) => {
                    let completed = results.len();
                    return Err(batch::step_failure(
                        index,
                        &step.method,
                        error,
                        completed,
                        results,
                        may_have_acted,
                    ));
                }
            };
            if let Some(shots) = value.as_object_mut().and_then(|v| v.remove("screenshots")) {
                screenshots = shots;
            }
            let mut entry = json!({"step":index,"action":step.method,"ok":true,"result":value});
            if p["include_timing"] == true {
                entry["elapsed_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
            }
            result_bytes += serde_json::to_vec(&entry)?.len();
            if result_bytes > batch::MAX_RESULT_BYTES {
                return Err(batch::step_failure(
                    index,
                    &step.method,
                    fail(
                        "BATCH_RESULT_LIMIT",
                        "El resultado excede el lÃ­mite de un MiB.",
                        json!({"last_step_completed":true}),
                    ),
                    results.len() + 1,
                    results,
                    may_have_acted,
                ));
            }
            results.push(entry);
        }
        let completed = results.len();
        let effects = match before {
            Some(before) => match self.effects(id, pinned["pid"].clone(), &before) {
                Ok(effects) => Some(effects),
                Err(error) => {
                    return Err(batch::step_failure(
                        completed, "effects", error, completed, results, false,
                    ));
                }
            },
            None => None,
        };
        if p["return"] == "last" {
            for entry in results.iter_mut().take(completed.saturating_sub(1)) {
                entry.as_object_mut().unwrap().remove("result");
            }
        }
        let mut result = json!({"completed":true,"completed_steps":completed,
            "window":{"id":id,"pid":pinned["pid"],"title":pinned["title"]},"results":results});
        if let Some(effects) = effects {
            result["effects"] = effects;
        }
        if p["include_timing"] == true {
            result["result_bytes"] = json!(result_bytes);
        }
        if screenshots.as_array().is_some_and(|v| !v.is_empty()) {
            result["screenshots"] = screenshots;
        }
        Ok(if let Some(fields) = form {
            batch::compact_form(fields, result)
        } else {
            result
        })
    }

    fn execute_inner(
        &mut self,
        method: &str,
        p: Value,
        batch_locked: bool,
        batch_visual: bool,
    ) -> Result<Value> {
        desktop_engine::operation::check()?;
        let activation_started = (method == "activate_window").then(Instant::now);
        let mut phase_ms = serde_json::Map::new();
        let mut previous_ms = 0;
        let mut mark = |name: &str, phases: &mut serde_json::Map<String, Value>| {
            if let Some(started) = activation_started {
                let elapsed = started.elapsed().as_millis();
                phases.insert(name.into(), json!(elapsed - previous_ms));
                previous_ms = elapsed;
            }
        };
        crate::protocol::validate_method(method, &p)?;
        if method == "execute" {
            return self.execute_batch(&p);
        }
        if p.get("option").is_some() && p["fallback_click"] == true {
            return Err(fail(
                "INVALID_PARAMS",
                "La selecciÃ³n por nombre requiere un control observado y no admite fallback_click.",
                json!({}),
            ));
        }
        let switcher_only = p["activation"] == "task_switcher_only";
        let menu_validation = method == "click_element"
            && self
                .states
                .get(&handle(&p["window"])?)
                .and_then(|s| s["accessibility"]["elements"].as_array())
                .is_some_and(|rows| {
                    rows.iter()
                        .any(|e| e["index"] == p["element_index"] && e["control_type_id"] == 50011)
                });
        let include_effects =
            (p["include_effects"] != false || menu_validation) && p.get("option").is_none();
        if switcher_only && p["activate"] == "never" {
            return Err(fail(
                "INVALID_PARAMS",
                "El modo de prueba del selector requiere permiso para cambiar el foco.",
                json!({}),
            ));
        }
        if method == "press_key" {
            self.engine.validate_key_sequence(&p)?;
        }
        if method == "configure_indicator" {
            self.scope = match p["scope"].as_str() {
                Some("window") => Scope::Window,
                Some("screen") => Scope::Screen,
                _ => bail!("scope debe ser window o screen."),
            };
            return Ok(json!({"configured":true,"scope":p["scope"]}));
        }
        if method == "list_windows" {
            return Ok(json!(self.inventory(&p)?));
        }
        if method == "wait" {
            return self.wait_condition(&p);
        }
        let (id, w) = self.target(&p)?;
        if method == "get_window_state" {
            if !batch_visual {
                self.indicator
                    .show(id as usize, self.scope, "Observando", false)?;
            }
            let result = self.get_state(id, w, &p);
            if !batch_visual {
                let _ = self.indicator.finish("Terminado");
            }
            return result;
        }
        let session = crate::session::inspect();
        let readiness = if method == "set_window_layout" {
            "window_layout_ready"
        } else {
            "ready"
        };
        if session[readiness] != true {
            return Err(fail(
                "SESSION_NOT_READY",
                "La sesiÃ³n interactiva estÃ¡ bloqueada, desconectada o inaccesible.",
                session,
            ));
        }
        let _guard = (!batch_locked)
            .then(crate::input_lock::InputLock::acquire)
            .transpose()?;
        if method == "set_window_layout" {
            self.check_modal(id)?;
            if w["minimized"] != true {
                self.indicator
                    .show(id as usize, self.scope, "Ajustando ventana", false)?;
            }
            self.invalidate_menu_views(&w);
            self.states.remove(&id);
            let result = (|| {
                let mut params = p;
                params["window"] = w;
                let mut result = self.call(method, params)?;
                result["window"] = public_window(result["window"].take())?;
                Ok(result)
            })();
            if result.is_ok() {
                let _ = self
                    .indicator
                    .show(id as usize, self.scope, "Ajustando ventana", false);
            }
            let _ = self.indicator.finish(if result.is_ok() {
                "Terminado"
            } else {
                "Revisar ventana"
            });
            return result;
        }
        mark("setup", &mut phase_ms);
        let before = if include_effects || switcher_only || p["fallback"] == "task_switcher" {
            self.inventory(&json!({}))?
        } else {
            Vec::new()
        };
        mark("inventory_before", &mut phase_ms);
        let origin = foreground();
        let already_foreground = method == "activate_window" && origin == id;
        let mut direct_ms = None;
        let mut switcher_result = None;
        let timeout = p["switcher_timeout_ms"]
            .as_u64()
            .unwrap_or(DEFAULT_SWITCHER_TIMEOUT_MS);
        let prepared = self.check_modal(id).and_then(|_| {
            if already_foreground {
                return Ok(());
            }
            if switcher_only {
                switcher_result = Some(self.switch_to(origin, id, &w, &before, timeout)?);
                return Ok(());
            }
            self.prepare(
                id,
                &w,
                p["activate"].as_str().unwrap_or("auto"),
                if method == "activate_window" {
                    p["direct_timeout_ms"].as_u64().unwrap_or(150)
                } else {
                    500
                },
                &mut direct_ms,
            )
            .or_else(|e| {
                let mut error = errors::value(&e);
                if method != "activate_window"
                    || p["fallback"] != "task_switcher"
                    || error["code"] != "FOREGROUND_LOCKED"
                {
                    return Err(e);
                }
                match self.switch_to(origin, id, &w, &before, timeout) {
                    Ok(source) => {
                        switcher_result = Some(source);
                        Ok(())
                    }
                    Err(reason) => {
                        let reason = errors::value(&reason);
                        if matches!(
                            reason["code"].as_str(),
                            Some("CANCELLED" | "INPUT_BUSY" | "INPUT_CLEANUP_FAILED")
                        ) {
                            return Err(anyhow::Error::new(Failure(reason)));
                        }
                        error["context"]["task_switcher"] = json!({"code":reason["code"],
                        "message":reason.get("detail").unwrap_or(&reason["message"]),
                        "context":reason["context"]});
                        Err(anyhow::Error::new(Failure(error)))
                    }
                }
            })
        });
        mark("prepare", &mut phase_ms);
        if let Err(e) = prepared {
            let mut value = errors::value(&e);
            value["context"]["target_kind"] = w["kind"].clone();
            value["context"]["root_owner_id"] = w["root_owner_id"].clone();
            value["context"]["menu_mode"] = windowing::gui(id as isize)["menu_mode"].clone();
            if include_effects && let Ok(effects) = self.effects(id, w["pid"].clone(), &before) {
                value["context"]["effects"] = effects;
            }
            if let Some(started) = activation_started {
                if include_effects {
                    mark("effects", &mut phase_ms);
                }
                value["context"]["phase_ms"] = json!(phase_ms);
                value["context"]["elapsed_ms"] = json!(started.elapsed().as_millis());
                if let Some(ms) = direct_ms {
                    value["context"]["direct_ms"] = json!(ms);
                }
            }
            return Err(anyhow::Error::new(Failure(value)));
        }
        if !batch_visual {
            self.indicator.show(
                id as usize,
                self.scope,
                &format!("En curso Â· PID {}", std::process::id()),
                matches!(method, "click" | "scroll" | "drag" | "select_menu")
                    || (method == "click_element" && p["fallback_click"] == true),
            )?;
        }
        let old_element = self
            .states
            .get(&id)
            .and_then(|s| s["accessibility"]["elements"].as_array())
            .and_then(|rows| rows.iter().find(|e| e["index"] == p["element_index"]))
            .cloned();
        mark("indicator", &mut phase_ms);
        let result = (|| -> Result<Value> {
            let mut result = if method == "activate_window" {
                self.states.remove(&id);
                json!({})
            } else if method == "select_menu" {
                self.select_menu(id, w.clone(), &p)?
            } else {
                match self.execute_target(method, p.clone(), id, w.clone()) {
                    Ok(v) => v,
                    Err(e)
                        if method == "click_element"
                            && p["fallback_click"] == true
                            && errors::value(&e)["code"] == "PATTERN_UNSUPPORTED" =>
                    {
                        let element = old_element.as_ref().ok_or(e)?;
                        self.physical_element(id, w.clone(), element)?
                    }
                    Err(e) => return Err(e),
                }
            };
            desktop_engine::operation::check()?;
            {
                let _span = desktop_engine::operation::span("settle");
                if p.get("wait_until").is_some() {
                    let mut condition = p["wait_until"].clone();
                    condition["window"] = p["window"].clone();
                    if condition.get("enabled").is_none() {
                        condition["enabled"] = json!(true);
                    }
                    result["postcondition"]=self.wait_condition(&json!({"until":{"element":condition},"timeout_ms":p["wait_timeout_ms"].as_u64().unwrap_or(3000)})).map_err(|error| {
                        let mut value=errors::value(&error);value["retriable"]=json!(false);
                        value["context"]["action_returned_before_wait"]=json!(true);
                        value["context"]["automatic_retry"]=json!(false);anyhow::Error::new(Failure(value))
                    })?;
                    let proof = &result["postcondition"];
                    result["postcondition"] = json!({"matched":proof["matched"],"waited_ms":proof["waited_ms"],"snapshot_id":proof["snapshot_id"],"element_index":proof["element"]["element_index"]});
                } else {
                    desktop_engine::operation::sleep(Duration::from_millis(
                        p["settle_ms"]
                            .as_u64()
                            .unwrap_or(if method == "activate_window" { 0 } else { 300 })
                            .min(3000),
                    ))?;
                }
            }
            desktop_engine::operation::check()?;
            mark("settle", &mut phase_ms);
            let mut effects = if include_effects {
                let effects = self.effects(id, w["pid"].clone(), &before)?;
                mark("effects", &mut phase_ms);
                effects
            } else {
                Value::Null
            };
            if method == "activate_window" {
                let observed = &effects["foreground"];
                let window = if observed["id"] == id && observed["identity"] == w["identity"] {
                    observed.clone()
                } else {
                    let (_, current) = self.target(&p)?;
                    if current["identity"] != w["identity"] {
                        return Err(fail(
                            "WINDOW_CHANGED",
                            "CambiÃ³ la identidad del destino tras la activaciÃ³n.",
                            json!({"id":id}),
                        ));
                    }
                    public_window(current)?
                };
                result["activated"] = json!(window["foreground"] == true);
                result["window"] = window;
                result["activation_method"] = json!(if already_foreground {
                    "already_foreground"
                } else if switcher_result.is_some() {
                    "task_switcher"
                } else {
                    "direct"
                });
                if let Some(ms) = direct_ms {
                    result["direct_ms"] = json!(ms);
                }
                if let Some((source, method, diagnostic)) = switcher_result {
                    result["selection_source"] = json!(source);
                    result["selection_method"] = json!(method);
                    result["task_switcher"] = diagnostic;
                }
                if !include_effects {
                    mark("verify_window", &mut phase_ms);
                }
            }
            if method == "click_element"
                && old_element
                    .as_ref()
                    .is_some_and(|e| e["control_type_id"] == 50011)
            {
                let before_menu_mode = before
                    .iter()
                    .find(|b| b["id"] == id)
                    .map(|b| b["menu_mode"].clone())
                    .unwrap_or(json!(false));
                let changed = effects["new_windows"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
                    || effects["closed_windows"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
                    || before_menu_mode != effects["menu_mode"];
                if !changed {
                    if p["fallback_click"] == true && result["method"] != "click" {
                        result =
                            self.physical_element(id, w.clone(), old_element.as_ref().unwrap())?;
                        desktop_engine::operation::sleep(Duration::from_millis(150))?;
                        effects = self.effects(id, w["pid"].clone(), &before)?;
                    }
                    if effects["menu_mode"] == before_menu_mode
                        && effects["new_windows"]
                            .as_array()
                            .is_none_or(|a| a.is_empty())
                        && effects["closed_windows"]
                            .as_array()
                            .is_none_or(|a| a.is_empty())
                    {
                        return Err(fail(
                            "NO_EFFECT",
                            "La acciÃ³n no produjo un cambio de menÃº ni de ventana que se pudiera observar.",
                            json!({"effects":effects}),
                        ));
                    }
                }
            }
            if result["postcondition"]["snapshot_id"]
                .as_str()
                .is_some_and(|snapshot| {
                    self.states
                        .get(&id)
                        .and_then(|state| state["snapshot_id"].as_str())
                        == Some(snapshot)
                })
            {
                result["requires_fresh_observation"] = json!(false);
            }
            if include_effects {
                result["effects"] = effects;
            }
            Ok(result)
        })();
        if !batch_visual {
            let _ = self.indicator.finish(if result.is_ok() {
                "Terminado"
            } else {
                "Revisar resultado"
            });
        }
        result
            .map(|mut result| {
                if let Some(started) = activation_started {
                    mark("finalize", &mut phase_ms);
                    result["phase_ms"] = json!(phase_ms);
                    result["elapsed_ms"] = json!(started.elapsed().as_millis());
                }
                result
            })
            .map_err(|e| {
                let mut value = errors::value(&e);
                if include_effects && let Ok(effects) = self.effects(id, w["pid"].clone(), &before)
                {
                    value["context"]["effects"] = effects;
                }
                value["context"]["target_kind"] = w["kind"].clone();
                value["context"]["root_owner_id"] = w["root_owner_id"].clone();
                value["context"]["menu_mode"] = windowing::gui(id as isize)["menu_mode"].clone();
                if value["code"] == "OUTSIDE_TARGET" {
                    value["context"]["target_bounds"] = w["bounds"].clone();
                    // Native errors already contain the transformed point. Never
                    // reinterpret screenshot pixels as physical window pixels.
                    if value["context"]["point_screen"].is_null()
                        && p.get("screenshotId").is_none()
                        && let (Some(x), Some(y)) = (p["x"].as_f64(), p["y"].as_f64())
                    {
                        let sx = w["bounds"]["x"].as_i64().unwrap_or(0) + x.round() as i64;
                        let sy = w["bounds"]["y"].as_i64().unwrap_or(0) + y.round() as i64;
                        value["context"]["point_screen"] = json!({"x":sx,"y":sy});
                    }
                }
                if let Some(started) = activation_started {
                    value["context"]["elapsed_ms"] = json!(started.elapsed().as_millis());
                    if let Some(ms) = direct_ms {
                        value["context"]["direct_ms"] = json!(ms);
                    }
                }
                anyhow::Error::new(Failure(value))
            })
    }
    fn execute_target(&mut self, method: &str, mut p: Value, id: u64, w: Value) -> Result<Value> {
        let semantic = matches!(method, "set_value" | "click_element");
        if !self.states.contains_key(&id) {
            if semantic || p.get("screenshotId").is_some() {
                return Err(fail(
                    "SNAPSHOT_STALE",
                    "Observa la ventana de nuevo.",
                    json!({}),
                ));
            }
            let input_only = matches!(method, "press_key" | "type_text");
            self.raw_state(
                id,
                w.clone(),
                &json!({"include_screenshot":false,"include_text":!input_only,"input_only":input_only}),
            )?;
        }
        let state = self.states.remove(&id).unwrap();
        if semantic && p["snapshot_id"] != state["observation_id"] {
            return Err(fail(
                "SNAPSHOT_STALE",
                "CambiÃ³ la referencia de la observaciÃ³n.",
                json!({}),
            ));
        }
        if matches!(w["kind"].as_str(), Some("menu" | "popup"))
            || windowing::gui(id as isize)["menu_mode"] == true
        {
            self.invalidate_menu_views(&w);
        }
        p["window"] = w;
        p["observation_id"] = state["observation_id"].clone();
        if semantic {
            p["revalidate_expired"] = json!(true);
        }
        if let Some(image) = p.get("screenshotId").cloned() {
            p["screenshot_id"] = image;
        }
        if method == "click" {
            p["button"] = p.get("mouse_button").cloned().unwrap_or(json!("left"));
        }
        if method == "scroll" {
            p["scroll_x"] = p.get("scrollX").cloned().unwrap_or(json!(0));
            p["scroll_y"] = p.get("scrollY").cloned().unwrap_or(json!(0));
        }
        if method == "drag" {
            for (from, to) in [
                ("from_x", "start_x"),
                ("from_y", "start_y"),
                ("to_x", "end_x"),
                ("to_y", "end_y"),
            ] {
                p[to] = p[from].clone();
            }
            if p.get("duration").is_none() {
                p["duration"] = json!(0.2);
            }
        }
        let retain = method == "set_value" && self.form.as_ref().is_some_and(|f| f.retain);
        if let Some(selector) = self
            .form
            .as_ref()
            .and_then(|f| f.selector_to_revalidate.as_ref())
            && (retain || selector["pinned_path"].is_array())
        {
            p["form_selector"] = selector.clone();
        }
        let mut result = self.call(
            if method == "click_element" {
                if p.get("option").is_some() {
                    "select_option"
                } else {
                    "invoke"
                }
            } else {
                method
            },
            p,
        )?;
        if method == "click_element" {
            result["method"] = result["details"]["method"].clone();
        }
        if retain {
            self.states.insert(id, state);
        }
        Ok(result)
    }
    fn physical_element(&mut self, id: u64, w: Value, element: &Value) -> Result<Value> {
        let fresh = self.raw_state(
            id,
            w.clone(),
            &json!({"include_screenshot":false,"include_text":true,"max_nodes":500}),
        )?;
        let found = fresh["accessibility"]["elements"]
            .as_array()
            .and_then(|rows| {
                rows.iter().find(|e| {
                    e["runtime_id"] == element["runtime_id"]
                        && e["name"] == element["name"]
                        && e["control_type_id"] == element["control_type_id"]
                })
            })
            .ok_or_else(|| {
                fail(
                    "SNAPSHOT_STALE",
                    "El elemento cambiÃ³ antes del clic alternativo.",
                    json!({}),
                )
            })?;
        if element["has_submenu"] == true && found["has_submenu"] != true {
            return Err(fail(
                "SNAPSHOT_STALE",
                "El submenÃº cambiÃ³ antes del clic alternativo.",
                json!({}),
            ));
        }
        let result=self.call("click",json!({"window":w,"observation_id":fresh["observation_id"],"element_index":found["index"],"button":"left"}))?;
        self.states.remove(&id);
        let mut result = result;
        result["method"] = json!("click");
        Ok(result)
    }
}

fn normalized_menu(s: &str) -> String {
    s.split('\t')
        .next()
        .unwrap_or(s)
        .replace('&', "")
        .trim()
        .to_lowercase()
}
fn choose_menu(items: &[Value], name: &str, prefix: bool) -> Result<usize> {
    let needle = normalized_menu(name);
    let found: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            let label = normalized_menu(e["name"].as_str().unwrap_or(""));
            if prefix {
                label.starts_with(&needle)
            } else {
                label == needle
            }
        })
        .map(|(i, _)| i)
        .collect();
    let candidates: Vec<_> = items
        .iter()
        .map(
            |e| json!({"name":e["name"],"element_index":e["index"],"has_submenu":e["has_submenu"]}),
        )
        .collect();
    match found.as_slice() {
        [index] => Ok(*index),
        [] => Err(fail(
            "MENU_ITEM_NOT_FOUND",
            "Ninguna etiqueta coincide con la ruta indicada.",
            json!({"requested":name,"candidates":candidates}),
        )),
        _ => Err(fail(
            "MENU_ITEM_AMBIGUOUS",
            "Varias etiquetas coinciden con la ruta indicada.",
            json!({"requested":name,"candidates":candidates}),
        )),
    }
}

fn menu_level_items(items: &[Value], cap: usize) -> Vec<Value> {
    items
        .iter()
        .take(cap)
        .map(|e| {
            json!({
                "name":e["name"],"has_submenu":e["has_submenu"],"access_key":e["access_key"]
            })
        })
        .collect()
}

impl Desktop {
    fn menu_items(
        &mut self,
        window: u64,
        pid: &Value,
        top: bool,
    ) -> Result<(Value, Vec<Value>, bool)> {
        let targets = if top {
            vec![self.call("get_window", json!({"id":format!("0x{window:x}")}))?]
        } else {
            self.inventory(&json!({"pid":pid,"owned_by":window}))?
                .into_iter()
                .filter(|w| matches!(w["kind"].as_str(), Some("menu" | "popup")))
                .collect()
        };
        for w in targets {
            let h = handle(&w)?;
            if !top && let Some(mut items) = windowing::menu_inventory(h as isize) {
                items.retain(|item| item["enabled"] == true);
                return Ok((w, items, true));
            }
            let a = self.engine.inspect_accessibility(h as isize, 500)?;
            let mut items: Vec<Value> = a["elements"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| {
                    e["control_type_id"] == 50011
                        && e["enabled"] != false
                        && (!top
                            || (e["offscreen"] != true
                                && e["bounds"]["width"].as_i64().unwrap_or(0) > 0))
                })
                .cloned()
                .collect();
            items.sort_by_key(|e| {
                (
                    e["menu_position"]
                        .as_i64()
                        .unwrap_or(e["bounds"]["y"].as_i64().unwrap_or(0)),
                    e["bounds"]["x"].as_i64().unwrap_or(0),
                )
            });
            if !items.is_empty() {
                return Ok((w, items, false));
            }
        }
        Err(fail(
            if top {
                "MENU_ITEM_NOT_FOUND"
            } else {
                "MENU_SEARCH_INCOMPLETE"
            },
            "El menÃº no expone opciones que se puedan consultar.",
            json!({"candidates":[]}),
        ))
    }
    fn menu_keys(&mut self, id: u64, w: Value, keys: Vec<&str>) -> Result<Value> {
        desktop_engine::user_input::keep_holding_pointer();
        self.states.remove(&id);
        self.invalidate_menu_views(&w);
        self.call("navigate_menu", json!({"window":w,"keys":keys}))
    }
    fn invalidate_menu_views(&mut self, window: &Value) {
        let root = &window["root_owner_id"];
        self.states.retain(|_, snapshot| {
            let popup = &snapshot["window"];
            !(popup["pid"] == window["pid"]
                && popup["root_owner_id"] == *root
                && matches!(popup["kind"].as_str(), Some("menu" | "popup")))
        });
    }
    fn current_menu_items(&mut self, root: u64, owner: &Value, menu: &Value) -> Result<Vec<Value>> {
        let (current, items, _) = self.menu_items(root, &owner["pid"], false).map_err(|_| {
            fail(
                "MENU_SEARCH_INCOMPLETE",
                "El submenÃº dejÃ³ de estar disponible.",
                json!({}),
            )
        })?;
        if handle(&current)? != handle(menu)?
            || current["identity"] != menu["identity"]
            || windowing::gui(root as isize)["menu_mode"] != true
        {
            return Err(fail(
                "MENU_SEARCH_INCOMPLETE",
                "El submenÃº cambiÃ³ durante la navegaciÃ³n.",
                json!({}),
            ));
        }
        Ok(items)
    }

    fn position_menu_item(
        &mut self,
        root: u64,
        owner: &Value,
        view: (&Value, &[Value], bool),
        request: &str,
        prefix: bool,
        deadline: Instant,
    ) -> Result<(Value, Vec<Value>)> {
        let (menu, items, complete) = view;
        let incomplete = |reason: &str| {
            fail(
                "MENU_SEARCH_INCOMPLETE",
                reason,
                json!({"requested":request}),
            )
        };
        let same_label = |a: &Value, b: &Value| {
            normalized_menu(a["name"].as_str().unwrap_or(""))
                == normalized_menu(b["name"].as_str().unwrap_or(""))
        };
        if complete {
            let index = choose_menu(items, request, prefix)?;
            let selected = &items[index];
            let remaining = items.len() - index - 1;
            let (edge, direction, steps) = if index <= remaining {
                ("Home", "ArrowDown", index)
            } else {
                ("End", "ArrowUp", remaining)
            };
            self.current_menu_items(root, owner, menu)?;
            self.menu_keys(root, owner.clone(), vec![edge])?;
            let mut pending = steps;
            while pending > 0 {
                if Instant::now() >= deadline {
                    return Err(incomplete("Se agotÃ³ el tiempo de navegaciÃ³n del menÃº."));
                }
                self.current_menu_items(root, owner, menu)?;
                let chunk = pending.min(32);
                self.menu_keys(root, owner.clone(), vec![direction; chunk])?;
                pending -= chunk;
            }
            let current = self.current_menu_items(root, owner, menu)?;
            if current.iter().any(|row| {
                row["is_highlighted"] == true
                    && row["position"] == selected["position"]
                    && same_label(row, selected)
            }) {
                return Ok((selected.clone(), current));
            }
            // Some menu providers handle Home/End differently. Continue
            // using observed selection rather than trusting the key count.
        } else if prefix {
            // A match in the viewport cannot establish prefix uniqueness.
            if let Err(error) = choose_menu(items, request, true)
                && errors::value(&error)["code"] == "MENU_ITEM_AMBIGUOUS"
            {
                return Err(error);
            }
            return Err(incomplete(
                "El menÃº ofrece un inventario parcial. Usa la etiqueta exacta.",
            ));
        }
        self.current_menu_items(root, owner, menu)?;
        self.menu_keys(root, owner.clone(), vec!["Home"])?;
        let mut visited = std::collections::HashSet::new();
        for _ in 0..160 {
            if Instant::now() >= deadline {
                break;
            }
            let current = self.current_menu_items(root, owner, menu)?;
            let selected = match choose_menu(&current, request, prefix) {
                Ok(index) => Some(&current[index]),
                Err(error) if errors::value(&error)["code"] == "MENU_ITEM_NOT_FOUND" => None,
                Err(error) => return Err(error),
            };
            let mut highlighted_rows = current.iter().filter(|row| row["is_highlighted"] == true);
            let highlighted = highlighted_rows.next();
            if highlighted_rows.next().is_some() {
                return Err(incomplete(
                    "Hay varias opciones resaltadas en este submenÃº.",
                ));
            }
            if let Some(row) = highlighted {
                if let Some(target) = selected
                    && same_label(row, target)
                {
                    return Ok((row.clone(), current));
                }
                let key = json!([
                    row["name"],
                    row["position"],
                    row["runtime_id"],
                    row["bounds"]
                ])
                .to_string();
                if !visited.insert(key) {
                    break;
                }
            } else {
                return Err(incomplete("No se pudo verificar la opciÃ³n resaltada."));
            }
            self.menu_keys(root, owner.clone(), vec!["ArrowDown"])?;
        }
        Err(incomplete(
            "La bÃºsqueda terminÃ³ antes de verificar una opciÃ³n resaltada Ãºnica.",
        ))
    }
    fn close_menus(&mut self, id: u64, w: &Value, baseline: usize) {
        for _ in 0..12 {
            let count = self
                .inventory(&json!({"pid":w["pid"],"owned_by":id}))
                .map(|v| {
                    v.iter()
                        .filter(|w| w["kind"] == "menu" || w["kind"] == "popup")
                        .count()
                })
                .unwrap_or(0);
            if windowing::gui(id as isize)["menu_mode"] != true
                || (baseline > 0 && count <= baseline)
            {
                break;
            }
            if self.call("dismiss_menu", json!({"window":w})).is_err() {
                break;
            }
            self.states.remove(&id);
            self.invalidate_menu_views(w);
            if desktop_engine::operation::sleep(Duration::from_millis(50)).is_err() {
                return;
            }
        }
    }
    fn select_menu(&mut self, id: u64, w: Value, p: &Value) -> Result<Value> {
        let path = p["path"].as_array().ok_or_else(|| {
            fail(
                "INVALID_PARAMS",
                "path debe contener al menos una etiqueta de menÃº.",
                json!({}),
            )
        })?;
        if path.is_empty() || path.len() > 10 {
            return Err(fail(
                "INVALID_PARAMS",
                "A menu path has 1..10 labels.",
                json!({}),
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(25);
        if windowing::gui(id as isize)["menu_mode"] == true {
            self.close_menus(id, &w, 0);
        }
        let baseline = self
            .inventory(&json!({"pid":w["pid"],"owned_by":id}))?
            .iter()
            .filter(|w| w["kind"] == "menu" || w["kind"] == "popup")
            .count();
        // The pointer highlights and closes popups: an Enter could run another entry.
        let _pointer = desktop_engine::user_input::hold_pointer();
        let mut levels = Vec::new();
        let dry = p["dry_run"] == true;
        let full_levels = dry || p["include_levels"] == true;
        let cap = p["max_items"].as_u64().unwrap_or(100) as usize;
        let result = (|| -> Result<Value> {
            for (level, name) in path.iter().enumerate() {
                if Instant::now() > deadline {
                    return Err(fail(
                        "MENU_TIMEOUT",
                        "Se agotÃ³ el tiempo de navegaciÃ³n del menÃº.",
                        json!({"levels":levels}),
                    ));
                }
                let name = name.as_str().ok_or_else(|| {
                    fail(
                        "INVALID_PARAMS",
                        "Las etiquetas del menÃº deben ser texto.",
                        json!({}),
                    )
                })?;
                let started = Instant::now();
                let (menu, items, complete) = loop {
                    match self.menu_items(id, &w["pid"], level == 0) {
                        Ok(v) => break v,
                        Err(_) if started.elapsed() < Duration::from_millis(1200) => {
                            desktop_engine::operation::sleep(Duration::from_millis(80))?
                        }
                        Err(e) => return Err(e),
                    }
                };
                let (selected, current) = if level == 0 {
                    (
                        items[choose_menu(&items, name, p["match"] == "prefix")?].clone(),
                        items.clone(),
                    )
                } else {
                    self.position_menu_item(
                        id,
                        &w,
                        (&menu, &items, complete),
                        name,
                        p["match"] == "prefix",
                        deadline,
                    )?
                };
                let same_item = |row: &Value| {
                    row["name"] == selected["name"]
                        && if selected["position"].is_number() {
                            row["position"] == selected["position"]
                        } else {
                            row["runtime_id"] == selected["runtime_id"]
                        }
                };
                let initial = items.iter().find(|row| same_item(row));
                let offscreen = initial.and_then(|row| row["offscreen"].as_bool());
                let index = current.iter().position(same_item).map(|i| i + 1);
                levels.push(json!({
                    "name":selected["name"],"index":index,"count":current.len(),
                    "inventory_complete":complete,"was_offscreen":offscreen,
                    "navigation":if level == 0 {"header"} else {"keyboard"},
                    "items":menu_level_items(&current,cap),"items_truncated":current.len()>cap
                }));
                let final_level = level + 1 == path.len();
                if dry && final_level && selected["has_submenu"] != true {
                    return Ok(json!({"dry_run":true,"levels":levels,"invoked":Value::Null}));
                }
                if level == 0 {
                    let mh = handle(&menu)?;
                    if !final_level && selected["has_submenu"] != true {
                        return Err(fail(
                            "MENU_STATE_UNVERIFIED",
                            "La primera etiqueta de la ruta debe identificar un submenÃº verificable.",
                            json!({"requested":selected["name"]}),
                        ));
                    }
                    if final_level && !dry && selected["has_submenu"] != true {
                        self.physical_element(mh, menu.clone(), &selected)?;
                        continue;
                    }
                    self.raw_state(
                        mh,
                        menu.clone(),
                        &json!({"include_screenshot":false,"include_text":true,"max_nodes":500}),
                    )?;
                    let snapshot = self.states[&mh]["observation_id"].clone();
                    let fresh_index = self.states[&mh]["accessibility"]["elements"]
                        .as_array()
                        .and_then(|rows| {
                            rows.iter().find(|e| {
                                e["runtime_id"] == selected["runtime_id"]
                                    && e["name"] == selected["name"]
                                    && e["control_type_id"] == selected["control_type_id"]
                                    && e["has_submenu"] == true
                            })
                        })
                        .map(|e| e["index"].clone())
                        .ok_or_else(|| {
                            fail(
                                "SNAPSHOT_STALE",
                                "La cabecera del menÃº cambiÃ³ antes de abrirlo.",
                                json!({}),
                            )
                        })?;
                    let action = self.execute_target(
                        "click_element",
                        json!({"snapshot_id":snapshot,"element_index":fresh_index}),
                        mh,
                        menu.clone(),
                    );
                    if let Err(error) = action {
                        let reason = errors::value(&error);
                        if reason["context"]["automatic_retry"] == false
                            || matches!(
                                reason["code"].as_str(),
                                Some(
                                    "CANCELLED"
                                        | "WAIT_TIMEOUT"
                                        | "UIA_HOST_FAILED"
                                        | "UIA_HOST_TIMEOUT"
                                )
                            )
                        {
                            return Err(error);
                        }
                    }
                    desktop_engine::operation::sleep(Duration::from_millis(120))?;
                    let opened = self
                        .inventory(&json!({"pid":w["pid"],"owned_by":id}))?
                        .iter()
                        .any(|v| v["kind"] == "menu" || v["kind"] == "popup");
                    // A provider can time out after opening the menu. Only
                    // fall back if the observed submenu is still absent.
                    if !opened {
                        self.physical_element(mh, menu.clone(), &selected)?;
                    }
                } else {
                    if !final_level && selected["has_submenu"] != true {
                        return Err(fail(
                            "MENU_STATE_UNVERIFIED",
                            "La opciÃ³n intermedia carece de submenÃº.",
                            json!({"requested":selected["name"]}),
                        ));
                    }
                    self.menu_keys(
                        id,
                        w.clone(),
                        vec![if !final_level || dry || selected["has_submenu"] == true {
                            "ArrowRight"
                        } else {
                            "Enter"
                        }],
                    )?;
                }

                desktop_engine::operation::sleep(Duration::from_millis(130))?;
                if dry && final_level {
                    if let Ok((_, children, complete)) = self.menu_items(id, &w["pid"], false) {
                        levels.push(json!({"name":selected["name"],"count":children.len(),"inventory_complete":complete,"items":menu_level_items(&children,cap),"items_truncated":children.len()>cap}));
                    }
                    return Ok(json!({"dry_run":true,"levels":levels,"invoked":Value::Null}));
                }
            }
            if !full_levels {
                for level in &mut levels {
                    if let Some(row) = level.as_object_mut() {
                        row.remove("items");
                        row.remove("items_truncated");
                    }
                }
            }
            Ok(
                json!({"invoked":path.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" > "),"levels":levels,"dry_run":false}),
            )
        })();
        if dry || result.is_err() {
            self.close_menus(id, &w, baseline);
            if windowing::gui(id as isize)["menu_mode"] == true {
                return Err(fail(
                    "MENU_CLEANUP_FAILED",
                    "El menÃº sigue activo. ObsÃ©rvalo antes de continuar.",
                    json!({"cause":result.as_ref().err().map(errors::value),"levels":levels}),
                ));
            }
        }
        result.map_err(|error| {
            let mut value = errors::value(&error);
            value["context"]["levels"] = json!(levels);
            if let Some(candidates) = value["context"]["candidates"].as_array_mut() {
                candidates.truncate(cap);
            }
            anyhow::Error::new(Failure(value))
        })
    }
    fn wait_condition(&mut self, p: &Value) -> Result<Value> {
        let started = Instant::now();
        let timeout = p["timeout_ms"].as_u64().unwrap_or(30000).min(60000);
        // timeout=0 retains its historical single-probe semantics. Otherwise
        // the same deadline also bounds child UIA workers and interruptible sleeps.
        let _deadline = (timeout > 0).then(|| {
            desktop_engine::operation::DeadlineScope::enter(Duration::from_millis(timeout))
        });
        self.wait_condition_inner(p).map_err(|error| {
            let mut value = errors::value(&error);
            if value["code"] == "WAIT_TIMEOUT" {
                value["retriable"] = json!(true);
                value["context"]["until"] = p["until"].clone();
                value["context"]["waited_ms"] = json!(started.elapsed().as_millis() as u64);
                value["context"]["foreground_id"] = json!(foreground());
                if value["context"].get("windows").is_none() {
                    value["context"]["windows"] = json!([]);
                }
            }
            anyhow::Error::new(Failure(value))
        })
    }
    fn wait_condition_inner(&mut self, p: &Value) -> Result<Value> {
        let until = p["until"]
            .as_object()
            .filter(|v| v.len() == 1)
            .ok_or_else(|| {
                fail(
                    "INVALID_PARAMS",
                    "until debe contener una sola condiciÃ³n admitida.",
                    json!({}),
                )
            })?;
        let timeout = p["timeout_ms"].as_u64().unwrap_or(30000).min(60000);
        let started = Instant::now();
        let mut last = Vec::new();
        let mut idle: Option<(Instant, u64, u64)> = None;
        let mut idle_since = None;
        let mut closing_identity = None;
        let mut element_identity = None;
        let mut form_hint_used = false;
        let foreground_target = until
            .get("foreground")
            .map(|target| self.target(&json!({"window":target})))
            .transpose()?;
        loop {
            desktop_engine::operation::check()?;
            let mut answer = None;
            if let Some((id, target)) = &foreground_target {
                if !windowing::exists(*id as isize) {
                    return Err(fail(
                        "WINDOW_CHANGED",
                        "La ventana se cerrÃ³ mientras se esperaba el foco.",
                        json!({"id":id}),
                    ));
                }
                if foreground() == *id {
                    let (_, current) =
                        self.target(&json!({"window":{"id":id,"pid":target["pid"]}}))?;
                    if current["identity"] != target["identity"] {
                        return Err(fail(
                            "WINDOW_CHANGED",
                            "CambiÃ³ la identidad de la ventana que se esperaba.",
                            json!({"id":id}),
                        ));
                    }
                    answer = Some(json!({"window":public_window(current)?}));
                }
            } else if let Some(filter) = until.get("window_appears") {
                last = self.inventory(filter)?;
                if let Some(w) = last.first() {
                    answer = Some(json!({"window":w}));
                }
            } else if let Some(target) = until.get("window_closes") {
                let id = handle(target)?;
                match self.call("get_window", json!({"id":format!("0x{id:x}")})) {
                    Err(_) if !windowing::exists(id as isize) => {
                        answer = Some(json!({"closed_id":id}))
                    }
                    Err(e) => return Err(e),
                    Ok(w) => {
                        if let Some(identity) = closing_identity.as_ref() {
                            if identity != &w["identity"] {
                                answer = Some(json!({"closed_id":id}));
                            }
                        } else {
                            closing_identity = Some(w["identity"].clone());
                        }
                        if started.elapsed() >= Duration::from_millis(timeout) {
                            last = self.inventory(&json!({"pid":w["pid"]}))?;
                        }
                    }
                }
            } else if let Some(condition) = until.get("element") {
                let (id, w) = self.target(condition)?;
                if element_identity.get_or_insert_with(|| w["identity"].clone()) != &w["identity"] {
                    return Err(fail(
                        "WINDOW_CHANGED",
                        "CambiÃ³ la ventana durante la espera.",
                        json!({"id":id}),
                    ));
                }
                if !form_hint_used
                    && self.form.is_some()
                    && condition["enabled"].is_boolean()
                    && timeout > 0
                {
                    form_hint_used = true;
                    // This waits briefly on a known, previously disabled proxy.
                    // Even a positive hint must be confirmed by raw_state/find.
                    let remaining =
                        Duration::from_millis(timeout).saturating_sub(started.elapsed());
                    let budget = (remaining / 4).min(Duration::from_millis(180));
                    if remaining >= Duration::from_millis(750) {
                        // The hint has no authority. A failed optional read
                        // is followed by the same live observation as before.
                        let _ = self.engine.hint_form_wait(
                            id as isize,
                            condition,
                            budget.as_millis() as u64,
                        );
                        desktop_engine::operation::check()?;
                    }
                }
                let mut options = json!({"include_screenshot":false,"include_text":true,"max_nodes":500,"find":condition});
                // The observation that ends the wait also serves the next writes.
                if let Some(form) = self.form.as_ref() {
                    let mut queries = form.selectors.clone();
                    queries.push(condition.clone());
                    options["find_many"] = json!(queries);
                }
                let raw = self.raw_state(id, w.clone(), &options)?;
                let found = observation::find(&raw, condition);
                let unique = found["matched_count"] == 1 && found["truncated"] == false;
                let strict =
                    condition.get("enabled").is_some() || condition.get("within").is_some();
                let element = (!strict || unique)
                    .then(|| found["matches"].as_array().and_then(|m| m.first()).cloned())
                    .flatten();
                if let Some(element) = element {
                    answer = Some(
                        json!({"window":public_window(w.clone())?,"snapshot_id":raw["snapshot_id"],"element":element,"reference_safe":unique}),
                    );
                } else if started.elapsed() >= Duration::from_millis(timeout) {
                    last = self.inventory(&json!({"pid":w["pid"]}))?;
                }
            } else if let Some(condition) = until.get("idle") {
                let pid = condition["pid"]
                    .as_u64()
                    .ok_or_else(|| fail("INVALID_PARAMS", "idle.pid is required.", json!({})))?
                    as u32;
                let (creation, cpu) = windowing::process_times(pid)?;
                let now = Instant::now();
                if let Some((time, old_cpu, old_creation)) = idle {
                    if creation != old_creation {
                        return Err(fail(
                            "PROCESS_CHANGED",
                            "El PID cambiÃ³ de proceso durante la espera.",
                            json!({"pid":pid}),
                        ));
                    }
                    let seconds = now.duration_since(time).as_secs_f64();
                    let percent = (cpu.saturating_sub(old_cpu) as f64)
                        / 10_000_000.0
                        / seconds
                        / std::thread::available_parallelism()
                            .map(|v| v.get())
                            .unwrap_or(1) as f64
                        * 100.0;
                    if percent <= condition["cpu_below_pct"].as_f64().unwrap_or(1.0) {
                        let since = idle_since.get_or_insert(now);
                        if now.duration_since(*since)
                            >= Duration::from_millis(condition["for_ms"].as_u64().unwrap_or(1500))
                        {
                            answer = Some(json!({"pid":pid,"cpu_pct":percent}));
                        }
                    } else {
                        idle_since = None;
                    }
                }
                idle = Some((now, cpu, creation));
                if started.elapsed() >= Duration::from_millis(timeout) {
                    last = self.inventory(&json!({"pid":pid}))?;
                }
            } else {
                return Err(fail(
                    "INVALID_PARAMS",
                    "CondiciÃ³n de espera desconocida.",
                    json!({}),
                ));
            }
            if let Some(mut value) = answer {
                value["matched"] = json!(true);
                value["waited_ms"] = json!(started.elapsed().as_millis() as u64);
                return Ok(value);
            }
            if started.elapsed() >= Duration::from_millis(timeout) {
                last.truncate(64);
                return Err(fail(
                    "WAIT_TIMEOUT",
                    "La condiciÃ³n no se cumpliÃ³ dentro del plazo.",
                    json!({"waited_ms":started.elapsed().as_millis() as u64,"windows":last,"foreground_id":foreground(),"until":until}),
                ));
            }
            desktop_engine::operation::sleep(
                Duration::from_millis(100)
                    .min(Duration::from_millis(timeout).saturating_sub(started.elapsed())),
            )?;
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.output);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_matching_does_not_confuse_similar_labels() {
        let items = vec![
            json!({"name":"&Pedido"}),
            json!({"name":"Pago Pedido"}),
            json!({"name":"Pedido Manual"}),
        ];
        assert_eq!(choose_menu(&items, "pedido", false).unwrap(), 0);
        assert_eq!(
            errors::value(&choose_menu(&items, "Pedido", true).unwrap_err())["code"],
            "MENU_ITEM_AMBIGUOUS"
        );
        assert_eq!(
            errors::value(&choose_menu(&items, "Missing", false).unwrap_err())["code"],
            "MENU_ITEM_NOT_FOUND"
        );
    }
}
