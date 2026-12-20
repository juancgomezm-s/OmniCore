use crate::{input, native};
use base64::Engine;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
#[derive(Debug)]
pub struct Error {
    code: String,
    message: String,
    hint: String,
    retriable: bool,
    context: Value,
}
pub type Result<T> = std::result::Result<T, Error>;

/// Called by trusted adapters after the UIA pass. The same observation owns
/// both element references and (when requested) the image coordinates.
pub struct CapturePlan {
    pub region: Option<Value>,
    pub scale: f64,
    pub optional: bool,
}
type CapturePolicy<'a> = dyn Fn(&Value, &Value) -> Option<CapturePlan> + 'a;
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for Error {}
impl Error {
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: "Observa de nuevo el destino y sus ventanas relacionadas antes de reintentar."
                .into(),
            retriable: matches!(
                code,
                "FOCUS_CHANGED"
                    | "FOCUS_LOST"
                    | "FOCUS_DENIED"
                    | "FOREGROUND_LOCKED"
                    | "STALE_OBSERVATION"
                    | "ELEMENT_CHANGED"
                    | "WINDOW_CHANGED"
                    | "INPUT_BUSY"
            ),
            context: json!({}),
        }
    }
    pub fn value(&self) -> Value {
        json!({"code":self.code,"message":self.message,"hint":self.hint,"retriable":self.retriable,"context":self.context})
    }
}
impl Error {
    pub fn context(mut self, context: Value) -> Self {
        self.context = context;
        self
    }
    pub fn from_value(v: &Value) -> Self {
        let mut e = Self::new(
            v["code"].as_str().unwrap_or("WORKER_FAILED"),
            v["message"]
                .as_str()
                .unwrap_or("Falló el proceso auxiliar."),
        );
        if let Some(h) = v["hint"].as_str() {
            e.hint = h.into();
        }
        if let Some(r) = v["retriable"].as_bool() {
            e.retriable = r;
        }
        if v["context"].is_object() {
            e.context = v["context"].clone();
        }
        e
    }
}
pub fn integer(p: &Value, key: &str, default: i64, min: i64, max: i64) -> Result<i64> {
    p.get(key)
        .map_or(Some(default), Value::as_i64)
        .filter(|n| *n >= min && *n <= max)
        .ok_or_else(|| {
            Error::new(
                "INVALID_PARAMS",
                &format!("{key} debe ser un entero entre {min} y {max}."),
            )
        })
}
fn boolean(p: &Value, key: &str, default: bool) -> Result<bool> {
    p.get(key)
        .map_or(Some(default), Value::as_bool)
        .ok_or_else(|| Error::new("INVALID_PARAMS", &format!("{key} debe ser booleano.")))
}
fn uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
fn worker(kind: &str, data: Value) -> Result<Value> {
    crate::operation::check()?;
    let _worker_time = crate::operation::span(match kind {
        "accessibility" => "worker.uia",
        "focus" => "worker.focus",
        "capture" => "worker.capture",
        "uia_action" => "worker.uia_action",
        _ => "worker.menu",
    });
    let spawn_time = crate::operation::span("worker.spawn");
    let mut child =
        Command::new(std::env::current_exe().map_err(|_| {
            Error::new("WORKER_FAILED", "No se pudo localizar el proceso auxiliar.")
        })?)
        .args(["--worker", kind])
        .arg(crate::user_input::cookie().to_string())
        // Read-only COM workers use redirected pipes and need no console host.
        // Capture and action workers keep their established flags until their
        // backend-specific compatibility matrices have also been measured.
        .creation_flags(if matches!(kind, "accessibility" | "focus" | "menu") {
            0x00000008
        } else {
            0x08000000
        })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::new("WORKER_FAILED", "No se pudo iniciar el proceso auxiliar."))?;
    drop(spawn_time);
    let sent = child
        .stdin
        .take()
        .unwrap()
        .write_all(data.to_string().as_bytes());
    if sent.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Error::new(
            "WORKER_FAILED",
            "No se pudo enviar la solicitud al proceso auxiliar.",
        ));
    }
    let stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        stdout
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut data)
            .map(|_| data)
    });
    let started = Instant::now();
    let wait_time = crate::operation::span("worker.io_wait");
    loop {
        if crate::indicator::cancelled() || crate::operation::check().is_err() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return crate::indicator::check().map(|_| Value::Null);
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < Duration::from_secs(8) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(Error::new(
                    &format!("{}_TIMEOUT", kind.to_uppercase()),
                    "Se agotó el tiempo del proceso auxiliar y se cerró.",
                ));
            }
        }
    }
    let raw = reader
        .join()
        .ok()
        .and_then(|v| v.ok())
        .filter(|v| v.len() <= 4 * 1024 * 1024)
        .ok_or_else(|| {
            Error::new(
                "WORKER_FAILED",
                "La salida del proceso auxiliar es inválida.",
            )
        })?;
    drop(wait_time);
    let _decode_time = crate::operation::span("worker.decode_json");
    let answer: Value = serde_json::from_slice(&raw).map_err(|_| {
        Error::new(
            "WORKER_FAILED",
            "No se pudo interpretar la salida del proceso auxiliar.",
        )
    })?;
    if answer["ok"] != true {
        return Err(Error::from_value(&answer["error"]));
    }
    Ok(answer["result"].clone())
}
/// A whole form, its dependency wait and spare room, in one observation.
const LOOKUP_QUERIES: usize = 64;
#[derive(Clone)]
struct Observation {
    window: Value,
    created: Instant,
    accessibility: Value,
    image: Value,
    ttl: f64,
}
pub struct Server {
    output: PathBuf,
    ttl: f64,
    allow_input: bool,
    visible_pixels_allowed: bool,
    allow_owned_popups: bool,
    bindings: HashMap<String, (String, String)>,
    observations: HashMap<String, Observation>,
    persistent_uia: bool,
    retain_writes: bool,
    uia_host: RefCell<Option<crate::uia_worker::Worker>>,
}
impl Server {
    pub fn new(output: PathBuf, ttl: f64, allow_input: bool) -> Self {
        Self {
            output,
            ttl,
            allow_input,
            visible_pixels_allowed: false,
            allow_owned_popups: false,
            bindings: HashMap::new(),
            observations: HashMap::new(),
            persistent_uia: false,
            retain_writes: false,
            uia_host: RefCell::new(None),
        }
    }
    /// Adapter policy, never supplied by tool arguments. OmniCore leaves this disabled.
    pub fn allow_visible_pixel_capture(&mut self) {
        self.visible_pixels_allowed = true;
    }
    pub fn validate_key_sequence(&self, p: &Value) -> Result<()> {
        input::validate_sequence(p)
    }
    pub fn allow_owned_popup_input(&mut self) {
        self.allow_owned_popups = true;
    }
    /// The embedded adapter opts in. The shared driver's one-shot mode
    /// remains available to its existing callers.
    pub fn enable_persistent_uia(&mut self) {
        self.persistent_uia = true;
    }
    /// Keep the current observation across consecutive successful set_value
    /// actions of one form. Never supplied by tool arguments. Every write still
    /// proves window identity, focus, modality and the live element itself.
    /// Returns whether it applies: the one-shot workers keep no elements.
    pub fn retain_form_writes(&mut self, retain: bool) -> bool {
        self.retain_writes = retain && self.persistent_uia;
        self.retain_writes
    }
    fn uia(&self, kind: &str, data: Value) -> Result<Value> {
        if !self.persistent_uia {
            return worker(kind, data);
        }
        crate::operation::check()?;
        let _span = crate::operation::span(match kind {
            "accessibility" => "worker.uia",
            "focus" => "worker.focus",
            "uia_action" => "worker.uia_action",
            "form_wait_hint" => "worker.form_wait_hint",
            _ => "worker.menu",
        });
        let mut host = self.uia_host.borrow_mut();
        if host.as_mut().is_some_and(|worker| !worker.available()) {
            host.take();
        }
        if host.is_none() {
            *host = Some(crate::uia_worker::Worker::start()?);
        }
        let worker = host.as_mut().unwrap();
        let result = worker.call(kind, data);
        if !worker.available() {
            host.take();
        }
        result
    }
    /// A hint only; the adapter must still take a current observation.
    pub fn hint_form_wait(&self, h: isize, condition: &Value, budget_ms: u64) -> Result<Value> {
        if !self.persistent_uia || budget_ms == 0 {
            return Ok(json!({"hint":"unavailable"}));
        }
        self.uia(
            "form_wait_hint",
            json!({"hwnd":h,"condition":condition,"budget_ms":budget_ms}),
        )
    }
    pub fn inspect_accessibility(&self, h: isize, maximum: usize) -> Result<Value> {
        native::validate_target(h)?;
        self.uia(
            "accessibility",
            json!({"hwnd":h,"max_elements":maximum.min(500)}),
        )
    }
    pub fn inspect_focus(&self, h: isize) -> Result<Value> {
        native::validate_target(h)?;
        self.uia("focus", json!({"hwnd":h}))
    }
    pub fn inspect_menu(&self, h: isize) -> Result<Value> {
        native::validate_target(h)?;
        self.uia("menu", json!({"hwnd":h}))
    }
    pub fn inspect_task_switcher(&self, h: isize, title: &str) -> Result<Value> {
        native::validate_target(h)?;
        self.uia(
            "accessibility",
            json!({"hwnd":h,"max_elements":500,"task_switcher_title":title}),
        )
    }
    pub fn activate_task_switcher_card(&self, h: isize, card: &Value, stamp: u32) -> Result<Value> {
        if !self.allow_input {
            return Err(Error::new(
                "INPUT_DISABLED",
                "La entrada de escritorio está desactivada.",
            ));
        }
        let window = native::describe(h)?;
        self.uia(
            "uia_action",
            json!({"hwnd":h,"identity":native::identity(&window)?,"element":card,
                "operation":"task_switcher",
                "input_stamp":(!crate::user_input::guarded()).then_some(stamp)}),
        )
    }
    fn invalidate(&mut self, id: &str) {
        self.observations.retain(|_, o| o.window["id"] != id);
    }
    fn bind(&mut self, h: native::Handle) -> Result<Value> {
        self.bind_at(h, None)
    }
    fn bind_at(&mut self, h: native::Handle, rank: Option<u32>) -> Result<Value> {
        native::validate_target(h)?;
        let mut w = native::describe_at(h, rank)?;
        let key = native::identity(&w)?;
        let id = w["id"].as_str().unwrap().to_string();
        if self.bindings.get(&id).is_none_or(|a| a.0 != key) {
            self.bindings.insert(id.clone(), (key, uid()));
            self.invalidate(&id)
        }
        w["identity"] = json!(self.bindings[&id].1);
        Ok(w)
    }
    fn resolve(&mut self, p: &Value) -> Result<(native::Handle, Value)> {
        let supplied = p.get("window").unwrap_or(&p["id"]);
        let h = native::hwnd(supplied)?;
        let w = self.bind(h)?;
        crate::indicator::target(h);
        if supplied.is_object()
            && (supplied["pid"] != w["pid"] || supplied["identity"] != w["identity"])
        {
            return Err(Error::new(
                "WINDOW_CHANGED",
                "La identidad de la ventana cambió desde el listado.",
            ));
        }
        Ok((h, w))
    }
    fn observed(&mut self, p: &Value) -> Result<(native::Handle, Value, Observation)> {
        if !self.allow_input {
            return Err(Error::new(
                "INPUT_DISABLED",
                "Inicia con --allow-input para habilitar la entrada.",
            ));
        }
        let o = p["observation_id"]
            .as_str()
            .and_then(|id| self.observations.get(id))
            .cloned()
            .ok_or_else(|| {
                Error::new(
                    "STALE_OBSERVATION",
                    "Llama a get_window_state para obtener una observación actual.",
                )
            })?;
        let (h, w) = self.resolve(p)?;
        if w["id"] != o.window["id"] || w["identity"] != o.window["identity"] {
            return Err(Error::new(
                "WINDOW_CHANGED",
                "La observación pertenece a otro destino.",
            ));
        }
        if o.created.elapsed().as_secs_f64() > o.ttl && p["revalidate_expired"] != true {
            self.invalidate(w["id"].as_str().unwrap());
            return Err(Error::new("STALE_OBSERVATION", "La observación caducó."));
        }
        if w["bounds"] != o.window["bounds"] {
            self.invalidate(w["id"].as_str().unwrap());
            return Err(Error::new(
                "WINDOW_CHANGED",
                "Cambió la geometría del destino.",
            ));
        }
        if w["visible"] != true || w["minimized"] == true {
            return Err(Error::new(
                "WINDOW_NOT_VISIBLE",
                "El destino debe estar visible.",
            ));
        }
        if !crate::windowing::focus_matches(h, self.allow_owned_popups) {
            return Err(
                Error::new("FOCUS_CHANGED", "Activa el destino y vuelve a observar.")
                    .context(json!({"action_started":false})),
            );
        }
        if let Some(modal) = crate::windowing::blocked_by(h) {
            return Err(Error::new(
                "TARGET_BLOCKED_BY_MODAL",
                "Un diálogo modal bloquea la ventana seleccionada.",
            )
            .context(json!({"blocked_by":modal})));
        }
        if p.get("screenshot_id")
            .is_some_and(|id| id != &o.image["id"])
        {
            return Err(Error::new(
                "STALE_SCREENSHOT",
                "La captura no coincide con la observación.",
            ));
        }
        Ok((h, w, o))
    }
    fn point(&self, p: &Value, w: &Value, o: &Observation, prefix: &str) -> Result<(i32, i32)> {
        let b = &w["bounds"];
        let x = b["x"].as_i64().unwrap();
        let y = b["y"].as_i64().unwrap();
        let (point_x, point_y) = if prefix.is_empty() && p.get("element_index").is_some() {
            let index = integer(p, "element_index", 0, 0, 499)?;
            let element = o.accessibility["elements"]
                .as_array()
                .and_then(|a| a.iter().find(|e| e["index"] == index))
                .ok_or_else(|| {
                    Error::new(
                        "ELEMENT_NOT_FOUND",
                        "La observación no contiene ese elemento.",
                    )
                })?;
            if element["enabled"] == false || element["offscreen"] == true {
                return Err(Error::new(
                    "ELEMENT_UNAVAILABLE",
                    "El elemento está deshabilitado o fuera de vista.",
                ));
            }
            if element["runtime_id"]
                .as_array()
                .is_none_or(|a| a.is_empty())
            {
                return Err(Error::new(
                    "ELEMENT_IDENTITY_UNAVAILABLE",
                    "Usa las coordenadas observadas.",
                ));
            }
            let fresh = self.uia(
                "accessibility",
                json!({"hwnd":native::hwnd(w)?,"max_elements":500}),
            )?;
            let found = fresh["elements"]
                .as_array()
                .and_then(|a| a.iter().find(|e| e["runtime_id"] == element["runtime_id"]));
            if found.is_none_or(|e| {
                e["bounds"] != element["bounds"] || e["enabled"] == false || e["offscreen"] == true
            }) {
                return Err(Error::new(
                    "ELEMENT_CHANGED",
                    "El elemento cambió. Observa de nuevo.",
                ));
            }
            let eb = &element["bounds"];
            let width = eb["width"].as_f64().unwrap_or(0.0);
            let height = eb["height"].as_f64().unwrap_or(0.0);
            if width <= 0.0 || height <= 0.0 {
                return Err(Error::new(
                    "ELEMENT_UNAVAILABLE",
                    "El elemento carece de geometría utilizable.",
                ));
            }
            (
                (eb["x"].as_f64().unwrap_or(0.0) + width / 2.0).round() as i64,
                (eb["y"].as_f64().unwrap_or(0.0) + height / 2.0).round() as i64,
            )
        } else {
            let coordinate = |name: &str| -> Result<i64> {
                p[name]
                    .as_f64()
                    .filter(|v| v.is_finite() && v.abs() < 1000000.0)
                    .map(|v| v.round() as i64)
                    .ok_or_else(|| {
                        Error::new(
                            "INVALID_PARAMS",
                            "Las coordenadas deben ser números finitos.",
                        )
                    })
            };
            (
                if p.get("screenshot_id").is_some() {
                    crate::capture::map_coordinate(
                        &o.image,
                        coordinate(&format!("{prefix}x"))?,
                        true,
                    )?
                } else {
                    x + coordinate(&format!("{prefix}x"))?
                },
                if p.get("screenshot_id").is_some() {
                    crate::capture::map_coordinate(
                        &o.image,
                        coordinate(&format!("{prefix}y"))?,
                        false,
                    )?
                } else {
                    y + coordinate(&format!("{prefix}y"))?
                },
            )
        };
        if point_x < x
            || point_y < y
            || point_x >= x + b["width"].as_i64().unwrap()
            || point_y >= y + b["height"].as_i64().unwrap()
        {
            if self.allow_owned_popups
                && crate::windowing::point_matches(
                    native::hwnd(w)?,
                    point_x as i32,
                    point_y as i32,
                    true,
                )
            {
                return Ok((point_x as i32, point_y as i32));
            }
            let hit = unsafe {
                native::GetAncestor(
                    native::WindowFromPoint(native::Point {
                        x: point_x as i32,
                        y: point_y as i32,
                    }),
                    2,
                )
            };
            let other = native::describe(hit)
                .ok()
                .map(|v| json!({"id":hit,"kind":v["kind"],"same_pid":v["pid"]==w["pid"]}));
            return Err(Error::new("OUTSIDE_TARGET","El punto queda fuera de la ventana de destino.").context(json!({"target_bounds":b,"point_screen":{"x":point_x,"y":point_y},"window_at_point":other})));
        }
        Ok((point_x as i32, point_y as i32))
    }
    pub fn observe_adaptive(&mut self, p: &Value, decide: &CapturePolicy<'_>) -> Result<Value> {
        crate::indicator::check()?;
        self.state(p, Some(decide))
    }
    fn state(&mut self, p: &Value, policy: Option<&CapturePolicy<'_>>) -> Result<Value> {
        let (h, w) = self.resolve(p)?;
        let image = boolean(p, "include_screenshot", true)?;
        let ttl = p
            .get("snapshot_ttl_s")
            .and_then(Value::as_f64)
            .unwrap_or(self.ttl);
        if !ttl.is_finite() || !(1.0..=600.0).contains(&ttl) {
            return Err(Error::new(
                "INVALID_PARAMS",
                "snapshot_ttl_s debe estar entre 1 y 600.",
            ));
        }
        let text = policy.is_some() || boolean(p, "include_text", false)?;
        if !image && !text && !(self.allow_input && p["input_only"] == true) {
            return Err(Error::new(
                "INVALID_PARAMS",
                "Solicita una captura, texto o ambos.",
            ));
        }
        if w["visible"] != true || w["minimized"] == true {
            return Err(Error::new(
                "WINDOW_NOT_VISIBLE",
                "Observa una ventana visible y restaurada.",
            ));
        }
        let oid = uid();
        let path = self.output.join(format!("{oid}.png"));
        std::fs::create_dir_all(&self.output).map_err(|_| {
            Error::new("CAPTURE_FAILED", "No se pudo crear la carpeta de capturas.")
        })?;
        let result = (|| {
            let mut shots = Vec::new();
            let mut inspection = json!({"hwnd":h,"max_elements":integer(p,"max_elements",200,1,500)?,"observation_id":oid,"tree_identity":w["identity"]});
            if self.persistent_uia
                && !image
                && policy.is_none()
                && let Some(queries) = p["lookup_queries"].as_array()
                && (1..=LOOKUP_QUERIES).contains(&queries.len())
                && serde_json::to_vec(queries).is_ok_and(|data| data.len() <= 48 * 1024)
            {
                inspection["lookup_queries"] = json!(queries);
                inspection["form_lookup"] = json!(p["form_lookup"] == true);
                inspection["scope_types"] = p["scope_types"].clone();
            }
            let early = policy
                .map(|_| self.uia("accessibility", inspection.clone()))
                .transpose()?;
            let plan = policy.and_then(|select| select(&w, early.as_ref().unwrap()));
            let mut visual_error = None;
            if image && (policy.is_none() || plan.is_some()) {
                let optional = plan.as_ref().is_some_and(|p| p.optional);
                let mut capture = json!({"hwnd":h,"bounds":w["bounds"],"output_path":path,
                    "visible_pixels_allowed":self.visible_pixels_allowed,
                    "capture_backend":p.get("capture_backend").cloned().unwrap_or(json!("wgc")),
                    "image_scale":p.get("image_scale").cloned().unwrap_or(json!(1.0))});
                if let Some(plan) = plan {
                    let now = self.bind(h)?;
                    if now["identity"] != w["identity"] || now["bounds"] != w["bounds"] {
                        return Err(Error::new(
                            "WINDOW_CHANGED",
                            "El destino cambió antes de capturarlo.",
                        ));
                    }
                    capture["image_scale"] = json!(plan.scale);
                    if let Some(region) = plan.region {
                        capture["screenshot_region"] = region;
                    }
                    capture["masks"] = Value::Array(
                        early.as_ref().unwrap()["elements"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|e| e["is_password"] != false)
                            .map(|e| e["bounds"].clone())
                            .collect(),
                    );
                } else if let Some(region) = p.get("screenshot_region") {
                    capture["screenshot_region"] = region.clone();
                }
                let capture_result = (|| -> Result<Value> {
                    let mut metadata = worker("capture", capture)?;
                    let read_time = crate::operation::span("capture.read_png");
                    let bytes = std::fs::read(&path)
                        .map_err(|_| Error::new("CAPTURE_FAILED", "No se pudo leer la captura."))?;
                    drop(read_time);
                    if bytes.len() > 8 * 1024 * 1024 {
                        return Err(Error::new("IMAGE_TOO_LARGE", "El PNG supera 8 MiB."));
                    }
                    metadata["id"] = json!(format!("{oid}:image"));
                    let encode_time = crate::operation::span("capture.base64");
                    metadata["url"] = json!(format!(
                        "data:image/png;base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(bytes)
                    ));
                    drop(encode_time);
                    metadata["originX"] = metadata["bounds"]["x"].clone();
                    metadata["originY"] = metadata["bounds"]["y"].clone();
                    metadata["coordinate_space"] = json!("physical-pixels");
                    Ok(metadata)
                })();
                match capture_result {
                    Ok(shot) => shots.push(shot),
                    Err(e)
                        if optional
                            && matches!(
                                e.code.as_str(),
                                "CAPTURE_FAILED"
                                    | "CAPTURE_TOO_LARGE"
                                    | "WGC_FAILED"
                                    | "IMAGE_TOO_LARGE"
                            ) =>
                    {
                        // Preserve semantic matches when only optional pixels failed.
                        visual_error = Some(e.code);
                    }
                    Err(e) => return Err(e),
                }
            }
            let a = if let Some(a) = early {
                a
            } else if text {
                self.uia("accessibility", inspection)?
            } else {
                Value::Null
            };
            let now = self.bind(h)?;
            if now["identity"] != w["identity"] || now["bounds"] != w["bounds"] {
                return Err(Error::new(
                    "WINDOW_CHANGED",
                    "El destino cambió durante la observación.",
                ));
            }
            self.invalidate(w["id"].as_str().unwrap());
            self.observations
                .retain(|_, o| o.created.elapsed().as_secs_f64() <= o.ttl.max(600.0));
            if self.observations.len() >= 64 {
                self.observations.clear()
            }
            self.observations.insert(
                oid.clone(),
                Observation {
                    window: w.clone(),
                    created: Instant::now(),
                    ttl,
                    accessibility: a.clone(),
                    image: shots
                        .first()
                        .and_then(Value::as_object)
                        .map(|s| {
                            Value::Object(
                                s.iter()
                                    .filter(|(k, _)| !matches!(k.as_str(), "url" | "path"))
                                    .map(|(k, v)| (k.clone(), v.clone()))
                                    .collect(),
                            )
                        })
                        .unwrap_or(Value::Null),
                },
            );
            let mut state = json!({"window":w,"observation_id":oid,"expires_in_seconds":ttl,"limitations":["El contenido puede cambiar entre observaciones. Vuelve a observar después de enviar entrada."]});
            state["screenshots"] = Value::Array(shots);
            state["accessibility"] = a;
            if let Some(code) = visual_error {
                state["visual_omitted"] = json!(code);
            }
            Ok(state)
        })();
        let _ = std::fs::remove_file(path);
        result
    }
    fn call(&mut self, method: &str, p: &Value) -> Result<Value> {
        crate::indicator::check()?;
        match method {
            "capabilities" => Ok(
                json!({"protocol":"ndjson-v2-independent","implementation":"rust","product":"OmniDesktop Control","input_enabled":self.allow_input,"observation_ttl_seconds":self.ttl,"capture_backend":"wgc","capture_backends":["wgc","printwindow"],"engine_version":env!("CARGO_PKG_VERSION"),"capture_scope":"window-only","activity_indicator":"topmost-window-frame","cancellation":["button","Escape"],"accessibility_backend":"Microsoft UI Automation","input_backend":"SendInput","methods":["list_windows","get_window","activate_window","set_window_layout","get_window_state","click","scroll","drag","type_text","press_key","invoke","set_value"]}),
            ),
            "list_windows" => {
                let hidden = boolean(p, "include_hidden", false)?;
                let ranks = crate::windowing::z_order();
                let pid = p["pid"].as_u64();
                let list: Vec<_> = native::windows(hidden)
                    .into_iter()
                    .filter(|h| pid.is_none_or(|pid| native::pid(*h) as u64 == pid))
                    .filter_map(|h| self.bind_at(h, ranks.get(&h).copied()).ok())
                    .collect();
                Ok(json!(list))
            }
            "get_window" => Ok(self.resolve(p)?.1),
            "set_window_layout" => {
                if !self.allow_input {
                    return Err(Error::new(
                        "INPUT_DISABLED",
                        "La entrada está deshabilitada.",
                    ));
                }
                let (h, w) = self.resolve(p)?;
                let id = w["id"].as_str().unwrap();
                self.invalidate(id);
                crate::layout::apply(h, &w, &self.bindings[id].0, p)
            }
            "get_window_state" => self.state(p, None),
            "activate_window" => {
                let timeout_ms = integer(p, "timeout_ms", 500, 0, 2000)? as u64;
                if !self.allow_input {
                    return Err(Error::new(
                        "INPUT_DISABLED",
                        "La entrada está deshabilitada.",
                    ));
                }
                let (h, w) = self.resolve(p)?;
                unsafe {
                    if native::IsIconic(h) != 0 {
                        native::ShowWindow(h, 9);
                    }
                    native::SetForegroundWindow(h);
                }
                let started = Instant::now();
                let deadline = started + Duration::from_millis(timeout_ms);
                let mut asked_again = false;
                loop {
                    crate::operation::check()?;
                    if !asked_again
                        && started.elapsed() >= Duration::from_millis(40)
                        && crate::user_input::guarded()
                        && unsafe { native::GetForegroundWindow() } != h
                    {
                        // Windows grants the foreground to the process behind the
                        // last input, which was somebody's click on another window.
                        asked_again = true;
                        crate::operation::count("activation.requested_again", 1);
                        if crate::input::claim_last_input() {
                            unsafe { native::SetForegroundWindow(h) };
                        }
                    }
                    if unsafe { native::GetForegroundWindow() } == h {
                        self.invalidate(w["id"].as_str().unwrap());
                        return Ok(
                            json!({"window":self.bind(h)?,"activated":true,"requires_fresh_observation":true}),
                        );
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    crate::operation::sleep(remaining.min(Duration::from_millis(20)))?;
                }
                let title = w["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("la ventana seleccionada");
                Err(Error::new(
                    "FOREGROUND_LOCKED",
                    "Windows no concedió el cambio de foco.",
                )
                .context(json!({
                    "target":{"id":h,"pid":w["pid"],"title":title,"kind":w["kind"]},
                    "until":{"foreground":{"id":h}}
                })))
            }
            "dismiss_menu" | "navigate_menu" => {
                if !self.allow_input || !self.allow_owned_popups {
                    return Err(Error::new(
                        "RESERVED_CANCEL_KEY",
                        "Este adaptador carece de entrada para menús vinculados.",
                    ));
                }
                let (h, w) = self.resolve(p)?;
                if !crate::windowing::focus_matches(h, true)
                    || crate::windowing::gui(h)["menu_mode"] != true
                    || w["visible"] != true
                    || w["enabled"] != true
                    || w["minimized"] == true
                {
                    return Err(Error::new(
                        "MENU_NOT_ACTIVE",
                        "El menú vinculado no está activo.",
                    ));
                }
                let (operation, args) = if method == "navigate_menu" {
                    let keys = p["keys"]
                        .as_array()
                        .filter(|keys| {
                            (1..=33).contains(&keys.len())
                                && keys.iter().all(|key| {
                                    matches!(
                                        key.as_str(),
                                        Some(
                                            "Home"
                                                | "End"
                                                | "ArrowUp"
                                                | "ArrowDown"
                                                | "ArrowRight"
                                                | "Enter"
                                        )
                                    )
                                })
                        })
                        .ok_or_else(|| {
                            Error::new(
                                "INVALID_PARAMS",
                                "Usa una secuencia acotada para navegar el menú.",
                            )
                        })?;
                    (
                        "press_key",
                        json!({"keys":keys,"delay_ms":16,"allow_owned_popups":true,"require_menu":true}),
                    )
                } else {
                    (
                        "dismiss_menu",
                        json!({"allow_owned_popups":true,"require_menu":true}),
                    )
                };
                let result = input::perform(h, operation, &args, &[])?;
                self.invalidate(w["id"].as_str().unwrap());
                Ok(json!({"performed":method,"details":result}))
            }
            "invoke" | "set_value" | "select_option" => {
                let (h, w, o) = self.observed(p)?;
                let index = integer(p, "element_index", -1, 0, 499)?;
                let element = o.accessibility["elements"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|e| e["index"] == index))
                    .ok_or_else(|| {
                        Error::new(
                            "ELEMENT_NOT_FOUND",
                            "Renueva la observación antes de actuar sobre el elemento.",
                        )
                    })?;
                let retain = self.retain_writes && method == "set_value";
                let result = self.uia(
                    "uia_action",
                    json!({"hwnd":h,"identity":native::identity(&w)?,"element":element,"operation":method,"observation_id":p["observation_id"],
                        "value":p.get("value"),"option":p.get("option"),"allow_owned_popups":self.allow_owned_popups,
                        "refresh_expired":o.created.elapsed().as_secs_f64()>o.ttl,"retain_registry":retain,"form_selector":p.get("form_selector").filter(|s| retain || s["pinned_path"].is_array()),"form_hint":self.retain_writes}),
                );
                if !retain || result.is_err() {
                    self.invalidate(w["id"].as_str().unwrap());
                }
                Ok(
                    json!({"performed":method,"window_id":w["id"],"details":result?,"requires_fresh_observation":true}),
                )
            }
            "click" | "scroll" | "drag" | "type_text" | "press_key" => {
                let (h, w, o) = self.observed(p)?;
                let mut points = Vec::new();
                if matches!(method, "click" | "scroll") {
                    points.push(self.point(p, &w, &o, "")?)
                }
                if method == "drag" {
                    points.push(self.point(p, &w, &o, "start_")?);
                    points.push(self.point(p, &w, &o, "end_")?)
                }
                let result = (|| {
                    self.observed(p)?;
                    if method == "dismiss_menu"
                        && (!self.allow_owned_popups
                            || crate::windowing::gui(h)["menu_mode"] != true)
                    {
                        return Err(Error::new(
                            "MENU_NOT_ACTIVE",
                            "El cierre automático requiere un menú activo.",
                        ));
                    }
                    let mut input_params = p.clone();
                    input_params["allow_owned_popups"] = json!(self.allow_owned_popups);
                    input::perform(h, method, &input_params, &points)
                })();
                self.invalidate(w["id"].as_str().unwrap());
                Ok(
                    json!({"performed":method,"window_id":w["id"],"details":result?,"requires_fresh_observation":true}),
                )
            }
            _ => Err(Error::new(
                "METHOD_NOT_IMPLEMENTED",
                "Método desconocido. Consulta capabilities.",
            )),
        }
    }
    pub fn dispatch(&mut self, r: Value) -> Value {
        let id = r["id"].clone();
        let result = if !r.is_object() || !(id.is_string() || id.is_i64() || id.is_u64()) {
            Err(Error::new(
                "INVALID_REQUEST",
                "La solicitud requiere un id entero o de texto.",
            ))
        } else if r.get("params").is_some_and(|v| !v.is_object()) {
            Err(Error::new("INVALID_PARAMS", "params debe ser un objeto."))
        } else {
            self.call(
                r["method"].as_str().unwrap_or(""),
                r.get("params").unwrap_or(&json!({})),
            )
        };
        match result {
            Ok(v) => json!({"id":id,"ok":true,"result":v}),
            Err(e) => json!({"id":id,"ok":false,"error":e.value()}),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_disabled_before_target() {
        let mut s = Server::new(std::env::temp_dir(), 30.0, false);
        let r = s.dispatch(json!({"id":1,"method":"click","params":{}}));
        assert_eq!(r["error"]["code"], "INPUT_DISABLED")
    }
    #[test]
    fn validation() {
        assert!(integer(&json!({"n":true}), "n", 0, 0, 5).is_err());
        let mut s = Server::new(std::env::temp_dir(), 30.0, false);
        assert_eq!(
            s.dispatch(json!({"id":false}))["error"]["code"],
            "INVALID_REQUEST"
        );
    }
}
