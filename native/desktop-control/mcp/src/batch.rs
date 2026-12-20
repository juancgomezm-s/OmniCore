//! A bounded, single-window workflow. Individual operations retain their original validators.
use crate::errors::{self, fail};
use anyhow::Result;
use serde_json::{Value, json};

pub const MAX_STEPS: usize = 20;
pub const MAX_FORM_FIELDS: usize = 48;
pub const MAX_RESULT_BYTES: usize = 1024 * 1024;
const METHODS: &[&str] = &[
    "get_window_state",
    "activate_window",
    "set_window_layout",
    "click_element",
    "set_value",
    "select_menu",
    "click",
    "scroll",
    "drag",
    "press_key",
    "type_text",
    "wait",
];

pub fn tool() -> Value {
    json!({
        "name":"desktop_execute",
        "description":"Ejecuta un flujo en una ventana exacta (target título o id/PID). Para formularios usa form: hasta 48 controles en orden, {name,value} escribe, {name,option} selecciona, {name} lee; control_type/within desambiguan, within_ref fija un contenedor único para todo el lote, wait_until espera dependencias. Activa una vez si escribe, verifica todos al terminar y devuelve fields compactos. Para otros flujos usa actions (20 pasos, nombres sin desktop_ y args sin window), find_many para lecturas simultáneas, menu.format=outline para inventarios, element/from_step para acciones semánticas. Una captura sólo al final. Detiene al fallar y conserva resultados parciales.",
        "inputSchema":{
            "type":"object","additionalProperties":false,"required":["target"],
            "oneOf":[{"required":["actions"],"not":{"required":["form"]}},{"required":["form"],"not":{"required":["actions"]}}],
            "properties":{
                "target":{"type":"object","additionalProperties":false,
                    "properties":{"id":{"type":"integer","minimum":1},"pid":{"type":"integer","minimum":1,"maximum":4294967295u64},
                        "title":{"type":"string","minLength":1,"maxLength":1024},"app":{"type":"string","minLength":1,"maxLength":1024}},
                    "oneOf":[{"required":["id"],"not":{"required":["title"]}},{"required":["title"],"not":{"required":["id"]}}]},
                "actions":{"type":"array","minItems":1,"maxItems":MAX_STEPS,
                    "items":{"type":"object","additionalProperties":false,"required":["action"],
                        "properties":{
                            "action":{"type":"string","enum":METHODS},
                            "args":{"type":"object","description":"Argumentos de la herramienta homónima. Omite window. Para wait usa until.element:{name,control_type,enabled} o until.foreground:{}; el lote fija el destino. Sin save_to. Sólo el paso final puede pedir captura."},
                            "element":{"type":"object","additionalProperties":false,"required":["name"],
                                "description":"Localiza un control visible exacto y único antes de actuar. En type_text y press_key comprueba que tiene foco; type_text lo requiere.",
                                "properties":{"name":{"type":"string","minLength":1,"maxLength":512},"control_type":{"type":"string","minLength":1,"maxLength":40},
                                    "within":{"type":"object","additionalProperties":false,"required":["name"],
                                        "properties":{"name":{"type":"string","minLength":1,"maxLength":512},"control_type":{"type":"string","minLength":1,"maxLength":40}}}}},
                            "from_step":{"type":"integer","minimum":0,"maximum":MAX_STEPS-1,
                                "description":"Resultado anterior de find exacto único o postcondition vigente, sólo click_element/set_value."}
                        }}},
                "form":{"type":"array","minItems":1,"maxItems":MAX_FORM_FIELDS,
                    "description":"Formulario ordenado. Una entrada por control: value para editar, option para seleccionar, omite ambos para leer. Verificación final automática.",
                    "items":{"type":"object","additionalProperties":false,"required":["name"],
                        "not":{"anyOf":[{"required":["value","option"]},{"required":["within","within_ref"]}]},
                        "properties":{
                            "name":{"type":"string","minLength":1,"maxLength":512},
                            "control_type":{"type":"string","minLength":1,"maxLength":40},
                            "within":{"type":"object","additionalProperties":false,"required":["name"],"properties":{"name":{"type":"string","minLength":1,"maxLength":512},"control_type":{"type":"string","minLength":1,"maxLength":40}}},
                            "within_ref":{"type":"object","additionalProperties":false,"required":["name","control_type"],
                                "properties":{"name":{"type":"string","minLength":1,"maxLength":512},"control_type":{"type":"string","minLength":1,"maxLength":40}}},
                            "value":{"type":"string","maxLength":256},
                            "option":{"type":"string","minLength":1,"maxLength":256},
                            "wait_until":{"type":"object","additionalProperties":false,"required":["name"],"properties":{"name":{"type":"string","minLength":1,"maxLength":512},"control_type":{"type":"string","maxLength":40},"enabled":{"type":"boolean"}}},
                            "wait_timeout_ms":{"type":"integer","minimum":1,"maximum":60000}
                        }}},
                "return":{"type":"string","enum":["all","last"],"default":"all","description":"Para actions: all devuelve cada resultado; last sólo el último, más estados por paso. form devuelve campos verificados compactos."},
                "include_effects":{"type":"boolean","description":"Resumen de cambios del lote completo. Por defecto sólo si termina con una acción sin verificación posterior. Los efectos explícitos por paso se conservan."},
                "stop_on_error":{"type":"boolean","enum":[true],"default":true},
                "timeout_ms":{"type":"integer","minimum":100,"maximum":60000,"default":15000},
                "include_timing":{"type":"boolean","default":false},
                "resume_after_user_cancel":{"type":"boolean","description":"Sólo tras una nueva instrucción del usuario y una observación actual."},
                "response_format":{"type":"string","enum":["both","text"],"default":"text"}
            }},
        "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true}
    })
}

pub struct Step {
    pub method: String,
    pub args: Value,
    pub element: Option<Value>,
    pub from_step: Option<usize>,
}
impl Step {
    pub fn mutates(&self) -> bool {
        !matches!(self.method.as_str(), "get_window_state" | "wait")
    }
    pub fn scoped_args(&self, window: &Value) -> Value {
        let mut args = self.args.clone();
        if self.method == "wait" {
            if args["until"].get("element").is_some() {
                args["until"]["element"]["window"] = window.clone();
            } else {
                args["until"]["foreground"]["id"] = window["id"].clone();
            }
        } else {
            args["window"] = window.clone();
        }
        args
    }
}

fn invalid(index: usize, message: &str) -> anyhow::Error {
    fail("INVALID_PARAMS", message, json!({"step":index}))
}

fn selector(field: &Value) -> Value {
    let mut result = json!({"name":field["name"]});
    for key in ["control_type", "within", "within_ref"] {
        if let Some(value) = field.get(key) {
            result[key] = value.clone();
        }
    }
    result
}

fn selector_key(field: &Value) -> Vec<String> {
    let scope = field.get("within_ref").unwrap_or(&field["within"]);
    [
        &field["name"],
        &field["control_type"],
        &scope["name"],
        &scope["control_type"],
    ]
    .into_iter()
    .map(|v| v.as_str().unwrap_or("").trim().to_lowercase())
    .collect()
}

/// Materialize only existing, independently validated steps. The form
/// shorthand has a bounded budget and always retains final readback.
pub fn expand_form(p: &Value) -> Result<Option<Value>> {
    let Some(fields) = p.get("form") else {
        return Ok(None);
    };
    let fields = fields
        .as_array()
        .filter(|v| (1..=MAX_FORM_FIELDS).contains(&v.len()))
        .ok_or_else(|| invalid(0, "form requiere entre 1 y 48 controles."))?;
    if p.get("actions").is_some() {
        return Err(invalid(0, "Usa form o actions."));
    }
    let mut keys = std::collections::HashSet::new();
    let mut selectors = Vec::with_capacity(fields.len());
    let mut mutations = Vec::new();
    for (i, field) in fields.iter().enumerate() {
        let element = selector(field);
        if !desktop_engine::form_scopes::valid(field) {
            return Err(invalid(
                i,
                "within_ref requiere nombre y tipo válidos y excluye within.",
            ));
        }
        if element["name"].as_str().is_none_or(|s| s.trim().is_empty())
            || !keys.insert(selector_key(&element))
        {
            return Err(invalid(
                i,
                "Cada selector del formulario debe ser único y tener nombre.",
            ));
        }
        let mut query = element.clone();
        // Public find_many keeps its original schema. Scope identity is checked
        // separately on the whole observation before any proof is projected.
        if let Some(scope) = query.as_object_mut().unwrap().remove("within_ref") {
            query["within"] = scope;
        }
        query["include_value"] = json!(true);
        query["max_results"] = json!(2);
        selectors.push(query);
        let value = field.get("value");
        let option = field.get("option");
        if value.is_some() && option.is_some() {
            return Err(invalid(i, "Indica value u option."));
        }
        if value.is_none() && option.is_none() {
            if field.get("wait_until").is_some() || field.get("wait_timeout_ms").is_some() {
                return Err(invalid(
                    i,
                    "La espera del formulario sigue a una escritura o selección.",
                ));
            }
            continue;
        }
        let (action, mut args) = if let Some(value) = value {
            ("set_value", json!({"value":value,"settle_ms":0}))
        } else {
            (
                "click_element",
                json!({"option":option.unwrap(),"settle_ms":0}),
            )
        };
        for key in ["wait_until", "wait_timeout_ms"] {
            if let Some(v) = field.get(key) {
                args[key] = v.clone();
            }
        }
        mutations.push(json!({"action":action,"element":element,"args":args}));
    }
    let mut actions = Vec::new();
    if !mutations.is_empty() {
        actions.push(json!({"action":"activate_window","args":{"fallback":"task_switcher","include_effects":false}}));
        actions.extend(mutations);
    }
    // One observation proves every field against the same state of the window.
    actions.push(json!({"action":"get_window_state","args":{"find_many":selectors}}));
    let mut expanded = p.clone();
    expanded.as_object_mut().unwrap().remove("form");
    expanded["actions"] = json!(actions);
    expanded["return"] = json!("all");
    if p.get("timeout_ms").is_none() {
        expanded["timeout_ms"] = json!(60_000);
    }
    Ok(Some(expanded))
}

/// Selectors of every control the form writes, in order, for shared observations.
pub fn form_writes(fields: &[Value]) -> Vec<Value> {
    fields
        .iter()
        .filter(|f| f.get("value").is_some() || f.get("option").is_some())
        .map(selector)
        .collect()
}

/// The engine rejected the reference before invoking anything on the control, so
/// resolving it again cannot repeat an action.
pub fn rejected_before_acting(error: &anyhow::Error) -> bool {
    let value = errors::value(error);
    value["context"]["action_started"] == false
        || value["context"]["native_code"] == "STALE_OBSERVATION"
}

/// Another window was in the foreground before the step could act.
pub fn focus_lost_before_acting(error: &anyhow::Error) -> bool {
    let value = errors::value(error);
    value["context"]["action_started"] == false
        && matches!(
            value["code"].as_str(),
            Some("FOCUS_CHANGED" | "FOCUS_DENIED")
        )
}

/// Compact the final independent read, verifying exact actual values after
/// all dependencies have run. Missing or ambiguous data cannot be success.
pub fn compact_form(fields: &[Value], mut result: Value) -> Value {
    let findings: Vec<_> = result["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|step| step["result"]["findings"].as_array())
        .flatten()
        .cloned()
        .collect();
    let mut proof = Vec::with_capacity(fields.len());
    for (i, field) in fields.iter().enumerate() {
        let expected = field.get("value").or_else(|| field.get("option"));
        let mut item = selector(field);
        let status = match findings.get(i) {
            Some(f) if f["truncated"] == true => "incomplete",
            Some(f) if f["matched_count"] == 0 => "missing",
            Some(f) if f["matched_count"] != 1 => "ambiguous",
            Some(f) if f["matches"][0]["value_truncated"] == true => "incomplete",
            Some(f) => {
                let property = if field.get("option").is_some() {
                    "selected_option"
                } else {
                    "value"
                };
                if let Some(actual) = f["matches"][0].get(property).filter(|v| v.is_string()) {
                    item["value"] = actual.clone();
                    if expected.is_some_and(|e| e != actual) {
                        item["expected"] = expected.unwrap().clone();
                        "mismatch"
                    } else {
                        "ok"
                    }
                } else {
                    "value_unavailable"
                }
            }
            None => "incomplete",
        };
        if status != "ok" {
            item["status"] = json!(status);
        }
        proof.push(item);
    }
    desktop_engine::form_scopes::compact(&mut proof);
    let verified = proof.iter().filter(|f| f.get("status").is_none()).count();
    result.as_object_mut().unwrap().remove("results");
    result["verified"] = json!(verified == fields.len());
    result["verified_fields"] = json!(verified);
    result["fields"] = json!(proof);
    if verified != fields.len() {
        result["automatic_retry"] = json!(false);
    }
    result
}

pub fn form_failure(fields: &[Value], error: anyhow::Error) -> anyhow::Error {
    let mut value = errors::value(&error);
    let Some(completed) = value["context"]["completed_steps"].as_u64() else {
        return error;
    };
    let writes: Vec<_> = fields
        .iter()
        .filter(|f| f.get("value").is_some() || f.get("option").is_some())
        .collect();
    let offset = usize::from(!writes.is_empty());
    let completed_writes = (completed as usize)
        .saturating_sub(offset)
        .min(writes.len());
    let ctx = &mut value["context"];
    ctx["completed_field_actions"] = json!(
        writes[..completed_writes]
            .iter()
            .map(|f| selector(f))
            .collect::<Vec<_>>()
    );
    if let Some(index) = ctx["failed_step"]
        .as_u64()
        .and_then(|step| (step as usize).checked_sub(offset))
        && let Some(field) = writes.get(index)
    {
        ctx["failed_field"] = selector(field);
    }
    // The step error and uncertain-action flag remain intact; these actions
    // returned, but the final form readback did not necessarily run.
    if let Some(results) = ctx["results"].as_array_mut() {
        for entry in results {
            if let Some(object) = entry.as_object_mut() {
                object.remove("result");
            }
        }
    }
    ctx["verified"] = json!(false);
    ctx["automatic_retry"] = json!(false);
    anyhow::Error::new(errors::Failure(value))
}

/// Validate every step before dispatching any input. Use placeholders only for
/// references that are resolved and validated again against the live window.
pub fn plan(p: &Value) -> Result<Vec<Step>> {
    let expanded = expand_form(p)?;
    let p = expanded.as_ref().unwrap_or(p);
    let actions = p["actions"]
        .as_array()
        .ok_or_else(|| invalid(0, "Falta actions."))?;
    let mut steps = Vec::with_capacity(actions.len());
    let mut mutated = false;
    for (index, action) in actions.iter().enumerate() {
        let method = action["action"].as_str().unwrap_or("");
        if !METHODS.contains(&method) {
            return Err(invalid(index, "Acción de lote desconocida."));
        }
        let mut args = action.get("args").cloned().unwrap_or_else(|| json!({}));
        let element = action.get("element").cloned();
        let from_step = action["from_step"].as_u64().map(|i| i as usize);
        if args.get("window").is_some() || args.get("save_to").is_some() {
            return Err(invalid(index, "El lote fija window y no admite save_to."));
        }
        if args.get("include_timing").is_some()
            || args.get("response_format").is_some()
            || args.get("resume_after_user_cancel").is_some()
        {
            return Err(invalid(
                index,
                "Indica tiempos y formato en el lote, no en cada paso.",
            ));
        }
        let semantic = matches!(method, "click_element" | "set_value");
        let focused = matches!(method, "type_text" | "press_key");
        if (element.is_some() && !(semantic || focused))
            || (from_step.is_some() && !semantic)
            || (element.is_some() && from_step.is_some())
            || from_step.is_some_and(|previous| previous >= index)
            || (method == "type_text" && element.is_none())
        {
            return Err(invalid(
                index,
                "Referencia de elemento inválida; type_text requiere element con foco.",
            ));
        }
        let resolve = semantic && (element.is_some() || from_step.is_some());
        if resolve && (args.get("snapshot_id").is_some() || args.get("element_index").is_some()) {
            return Err(invalid(
                index,
                "Usa una sola forma de identificar el control.",
            ));
        }
        if let Some(selector) = &element {
            if selector["name"]
                .as_str()
                .is_none_or(|v| v.trim().is_empty())
            {
                return Err(invalid(
                    index,
                    "El nombre del control no puede estar vacío.",
                ));
            }
        }
        if let Some(previous) = from_step {
            let prior = &actions[previous];
            if prior["args"]["find"]["match"] == "contains" {
                return Err(invalid(index, "from_step requiere una búsqueda exacta."));
            }
            if !(prior["action"] == "get_window_state" && prior["args"].get("find").is_some())
                && prior["args"].get("wait_until").is_none()
                && !(prior["action"] == "wait" && prior["args"]["until"].get("element").is_some())
            {
                return Err(invalid(
                    index,
                    "from_step requiere find, wait por elemento o wait_until.",
                ));
            }
            if steps[previous + 1..].iter().any(Step::mutates) {
                return Err(invalid(
                    index,
                    "from_step no puede atravesar una acción que invalida la observación.",
                ));
            }
        }
        if method == "get_window_state" {
            let wants_image = args["include_screenshot"] == true
                || args.get("visual").is_some()
                || args.get("screenshot_region").is_some();
            if wants_image && index + 1 != actions.len() {
                return Err(invalid(
                    index,
                    "Una captura sólo se admite en la última observación.",
                ));
            }
            if args["visual"] == "changes" {
                return Err(invalid(
                    index,
                    "Usa desktop_get_window_state para visual:changes.",
                ));
            }
            if args.get("menu").is_some()
                && (args.get("find").is_some()
                    || args.get("find_many").is_some()
                    || args.get("ocr").is_some()
                    || wants_image)
                || args.get("find").is_some()
                    && (args.get("ocr").is_some() || args["include_text"] == false)
                || args.get("find_many").is_some()
                    && (args.get("find").is_some()
                        || args.get("ocr").is_some()
                        || args["include_text"] == false
                        || wants_image)
                || args.get("screenshot_region").is_some()
                    && (args["include_screenshot"] == false || args.get("ocr").is_some())
            {
                return Err(invalid(
                    index,
                    "La combinación de observaciones requiere pasos separados.",
                ));
            }
            if !wants_image && args.get("include_screenshot").is_none() {
                args["include_screenshot"] = json!(false);
            }
        }
        if method == "wait" {
            let until = args["until"].as_object();
            if !until.is_some_and(|o| {
                o.len() == 1 && (o.contains_key("element") || o.contains_key("foreground"))
            }) || args["until"]["element"].get("window").is_some()
                || args["until"]
                    .get("foreground")
                    .is_some_and(|x| x.as_object().is_none_or(|o| !o.is_empty()))
            {
                return Err(invalid(
                    index,
                    "wait sólo admite until.element o until.foreground:{} del destino.",
                ));
            }
        }
        if method == "activate_window" && mutated {
            return Err(invalid(
                index,
                "Activa la ventana antes de la primera acción de entrada.",
            ));
        }
        if args.get("option").is_some() && args["fallback_click"] == true
            || args["activation"] == "task_switcher_only" && args["activate"] == "never"
        {
            return Err(invalid(
                index,
                "Combinación de argumentos de acción inválida.",
            ));
        }
        // A following observation or explicit wait is the evidence for a
        // sequence, so avoid collecting global window changes after every step.
        // Calls outside a batch and explicitly requested per-step effects retain
        // their existing behavior.
        if !matches!(method, "get_window_state" | "wait" | "set_window_layout") {
            if args.get("include_effects").is_none() {
                args["include_effects"] = json!(false);
            }
            if args.get("settle_ms").is_none()
                && actions.get(index + 1).is_some_and(|next| {
                    next["action"] == "wait"
                        || method == "set_value"
                            && (next["action"] == "set_value"
                                || next["action"] == "get_window_state")
                })
            {
                args["settle_ms"] = json!(0);
            }
        }
        let step = Step {
            method: method.to_owned(),
            args,
            element,
            from_step,
        };
        let mut check = step.scoped_args(&json!({"id":1,"pid":1}));
        if resolve {
            check["snapshot_id"] = json!("batch-reference");
            check["element_index"] = json!(0);
        }
        if step.mutates() && method != "activate_window" && method != "set_window_layout" {
            if check.get("activate").is_some_and(|v| v != "never") {
                return Err(invalid(
                    index,
                    "Usa activate_window explícito al inicio del lote.",
                ));
            }
            check["activate"] = json!("never");
        }
        crate::protocol::validate_method(method, &check).map_err(|e| {
            invalid(
                index,
                errors::value(&e)["detail"]
                    .as_str()
                    .unwrap_or("Argumentos de paso inválidos."),
            )
        })?;
        mutated |= step.mutates();
        steps.push(step);
    }
    Ok(steps)
}

pub fn reference(value: &Value) -> Result<(String, Value)> {
    let (snapshot, element) = if value.get("matches").is_some() {
        if value["matched_count"] != 1
            || value["truncated"] != false
            || value["matches"][0]["enabled"] != true
        {
            return Err(fail(
                "BATCH_PRECONDITION_FAILED",
                "El control debe ser único, visible y habilitado.",
                json!({"matched_count":value["matched_count"],"truncated":value["truncated"]}),
            ));
        }
        (&value["snapshot_id"], &value["matches"][0]["element_index"])
    } else if value["postcondition"]["matched"] == true
        && value["requires_fresh_observation"] == false
    {
        (
            &value["postcondition"]["snapshot_id"],
            &value["postcondition"]["element_index"],
        )
    } else if value["matched"] == true
        && value["reference_safe"] == true
        && value["element"]["enabled"] == true
    {
        (&value["snapshot_id"], &value["element"]["element_index"])
    } else {
        return Err(fail(
            "BATCH_PRECONDITION_FAILED",
            "La referencia anterior no quedó verificada.",
            json!({}),
        ));
    };
    let snapshot = snapshot.as_str().ok_or_else(|| {
        fail(
            "SNAPSHOT_STALE",
            "No hay una referencia vigente.",
            json!({}),
        )
    })?;
    if element.as_u64().is_none() {
        return Err(fail(
            "SNAPSHOT_STALE",
            "No hay un índice vigente.",
            json!({}),
        ));
    }
    Ok((snapshot.to_owned(), element.clone()))
}

pub fn step_failure(
    index: usize,
    method: &str,
    error: anyhow::Error,
    completed: usize,
    results: Vec<Value>,
    may_have_acted: bool,
) -> anyhow::Error {
    let detail = errors::value(&error);
    let mut value = fail(
        "BATCH_STEP_FAILED",
        "El lote se detuvo en el primer fallo.",
        json!({
            "failed_step":index,"action":method,"completed_steps":completed,
            "results":results,"step_error":detail,"failed_action_may_have_completed":may_have_acted,
            "automatic_retry":false
        }),
    );
    // Preserve cancellation as a terminal request outcome while retaining partial results.
    if detail["code"] == "CANCELLED" {
        value = fail(
            "CANCELLED",
            "El lote fue cancelado.",
            errors::value(&value)["context"].clone(),
        );
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forms_expand_beyond_legacy_budget_and_verify_in_one_observation() {
        let fields: Vec<_> = (1..=32)
            .map(|i| json!({"name":format!("Campo {i}"),"value":format!("QA-{i}")}))
            .collect();
        let request = json!({"target":{"title":"Fixture"},"form":fields});
        crate::protocol::validate_method("execute", &request).unwrap();
        let expanded = expand_form(&request).unwrap().unwrap();
        let steps = plan(&request).unwrap();
        assert_eq!(steps.len(), 34);
        assert_eq!(steps[0].method, "activate_window");
        assert_eq!(
            expanded["actions"][33]["args"]["find_many"]
                .as_array()
                .unwrap()
                .len(),
            32
        );
        let full: Vec<_> = (1..=MAX_FORM_FIELDS)
            .map(|i| json!({"name":format!("Campo {i}")}))
            .collect();
        assert_eq!(
            plan(&json!({"target":{"title":"Fixture"},"form":full}))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(expanded["timeout_ms"], 60000);
        let read = json!({"target":{"title":"Fixture"},"form":[{"name":"X"},{"name":"Y"}]});
        assert_eq!(plan(&read).unwrap().len(), 1);
        let duplicate =
            json!({"target":{"id":1},"form":[{"name":"X","value":"1"},{"name":" x ","value":"2"}]});
        assert!(plan(&duplicate).is_err());
        let both = json!({"target":{"id":1},"form":[{"name":"X","value":"1","option":"2"}]});
        assert!(crate::protocol::validate_method("execute", &both).is_err());
    }
    #[test]
    fn form_container_contract() {
        let scope = json!({"name":"Grupo","control_type":"Pane"});
        let mut p = json!({"target":{"id":1},"form":[{"name":"X","value":"1","within_ref":scope}]});
        crate::protocol::validate_method("execute", &p).unwrap();
        let steps = plan(&p).unwrap();
        assert_eq!(steps[1].element.as_ref().unwrap()["within_ref"], scope);
        assert_eq!(steps[2].args["find_many"][0]["within"], scope);
        p["form"][0]["within"] = scope;
        assert!(crate::protocol::validate_method("execute", &p).is_err());
        assert!(plan(&p).is_err());
    }
    #[test]
    fn only_a_rejection_before_the_action_can_be_resolved_again() {
        let error = |context| fail("SNAPSHOT_STALE", "x", context);
        assert!(rejected_before_acting(&error(
            json!({"action_started":false})
        )));
        assert!(rejected_before_acting(&error(
            json!({"native_code":"STALE_OBSERVATION"})
        )));
        for context in [
            json!({}),
            json!({"native_code":"ELEMENT_CHANGED"}),
            json!({"action_may_have_completed":true}),
        ] {
            assert!(!rejected_before_acting(&error(context)));
        }
        let fields = json!([{"name":"A","value":"1"},{"name":"Read only"},
            {"name":"B","control_type":"List","option":"2","wait_until":{"name":"C"}}]);
        assert_eq!(
            json!(form_writes(fields.as_array().unwrap())),
            json!([{"name":"A"},{"name":"B","control_type":"List"}])
        );
    }
    #[test]
    fn form_proof_distinguishes_selection_mismatch_and_missing_value() {
        let fields =
            json!([{"name":"X","value":"ok"},{"name":"Region","option":"North"},{"name":"Y"}]);
        let result = json!({"completed":true,"results":[{"result":{"findings":[
            {"matched_count":1,"truncated":false,"matches":[{"value":"ok"}]},
            {"matched_count":1,"truncated":false,"matches":[{"value":"North","selected_option":"South"}]},
            {"matched_count":1,"truncated":false,"matches":[{}]}
        ]}}]});
        let proof = compact_form(fields.as_array().unwrap(), result);
        assert_eq!(proof["verified_fields"], 1);
        assert_eq!(proof["verified"], false);
        assert_eq!(proof["fields"][1]["status"], "mismatch");
        assert_eq!(proof["fields"][2]["status"], "value_unavailable");
        assert!(proof.get("results").is_none());
        assert_eq!(proof["automatic_retry"], false);
    }
    #[test]
    fn form_partial_failure_preserves_completion_and_uncertainty() {
        let fields =
            json!([{"name":"A","value":"1"},{"name":"Read only"},{"name":"B","option":"2"}]);
        let error = step_failure(
            2,
            "click_element",
            fail("WAIT_TIMEOUT", "timeout", json!({})),
            2,
            vec![
                json!({"step":0,"ok":true,"result":{"activated":true}}),
                json!({"step":1,"ok":true,"result":{"performed":"set_value"}}),
            ],
            true,
        );
        let value = errors::value(&form_failure(fields.as_array().unwrap(), error));
        assert_eq!(
            value["context"]["completed_field_actions"],
            json!([{"name":"A"}])
        );
        assert_eq!(value["context"]["failed_field"]["name"], "B");
        assert_eq!(value["context"]["failed_action_may_have_completed"], true);
        assert_eq!(value["context"]["automatic_retry"], false);
        assert!(value["context"]["results"][0].get("result").is_none());
    }
    #[test]
    fn whole_plan_validates_before_dispatch() {
        let good = json!({"target":{"title":"Fixture","pid":5},"actions":[
            {"action":"get_window_state","args":{"menu":{"path":["Mantenimientos"]}}},
            {"action":"set_value","element":{"name":"Test input","control_type":"Edit"},"args":{"value":"QA"}},
            {"action":"wait","args":{"until":{"element":{"name":"Button","enabled":true}}}}
        ]});
        crate::protocol::validate_method("execute", &good).unwrap();
        assert_eq!(plan(&good).unwrap().len(), 3);
        let mut bad = good.clone();
        bad["actions"][2]["args"]["until"]["element"]["window"] = json!({"id":2});
        assert!(plan(&bad).is_err());
        bad = good.clone();
        bad["actions"][1]["args"]["activate"] = json!("auto");
        assert!(plan(&bad).is_err());
        bad = good.clone();
        bad["actions"][0]["args"]["include_screenshot"] = json!(true);
        assert!(plan(&bad).is_err());
    }
    #[test]
    fn rejects_ambiguous_reference_and_retains_partial_results() {
        assert!(reference(&json!({"matched_count":2,"truncated":false,"matches":[]})).is_err());
        let e = step_failure(
            1,
            "set_value",
            fail("WAIT_TIMEOUT", "timeout", json!({})),
            1,
            vec![json!({"step":0,"ok":true})],
            true,
        );
        let v = errors::value(&e);
        assert_eq!(v["context"]["completed_steps"], 1);
        assert_eq!(v["context"]["failed_action_may_have_completed"], true);
        assert_eq!(v["retriable"], false);
    }
}
