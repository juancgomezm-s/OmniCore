use serde_json::{Value, json};
#[derive(Debug)]
pub struct Failure(pub Value);
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {}",
            self.0["code"].as_str().unwrap_or("ERROR"),
            self.0["message"].as_str().unwrap_or("Falló la operación")
        )
    }
}
impl std::error::Error for Failure {}
pub fn fail(code: &str, message: &str, context: Value) -> anyhow::Error {
    anyhow::Error::new(Failure(
        json!({"code":code,"message":message,"retriable":matches!(code,"SESSION_NOT_READY"|"INPUT_BUSY"|"FOCUS_DENIED"|"FOCUS_CHANGED"|"WAIT_TIMEOUT"|"SNAPSHOT_STALE"|"NO_EFFECT"),"context":context}),
    ))
}
pub fn value(error: &anyhow::Error) -> Value {
    localize(raw_value(error))
}

fn raw_value(error: &anyhow::Error) -> Value {
    if let Some(e) = error.downcast_ref::<Failure>() {
        return e.0.clone();
    }
    if let Some(e) = error.downcast_ref::<desktop_engine::server::Error>() {
        return e.value();
    }
    let message = error.to_string();
    let prefix = message.split(':').next().unwrap_or("");
    let code = if !prefix.is_empty()
        && prefix.len() < 50
        && prefix.chars().all(|c| c.is_ascii_uppercase() || c == '_')
    {
        prefix
    } else {
        "OPERATION_FAILED"
    };
    let mut result = value_of(code, &message);
    result["context"] = json!({});
    result
}

fn localize(mut value: Value) -> Value {
    let code = value["code"].as_str().unwrap_or_default();
    let (message, hint) = match code {
        "FOREGROUND_LOCKED" => (
            "Windows no concedió el cambio de foco.",
            "Pide al usuario que haga clic en la ventana indicada y espera con desktop_wait hasta que esté en primer plano.",
        ),
        "TASK_SWITCHER_UNAVAILABLE" => (
            "No se pudo seleccionar la ventana en el selector de Windows.",
            "Revisa el detalle y confirma si hay una tarjeta visible con título único.",
        ),
        "FOCUS_DENIED" | "FOCUS_CHANGED" | "FOCUS_LOST" => (
            "La ventana de destino no está en primer plano.",
            "Pide al usuario que enfoque el propietario de la ventana o del menú. Usa desktop_wait y toma un estado nuevo.",
        ),
        "TARGET_BLOCKED_BY_MODAL" => (
            "Hay un diálogo modal que bloquea el destino.",
            "Lee dialog e informa el aviso. Actúa sobre el diálogo sólo cuando corresponda.",
        ),
        "WAIT_TIMEOUT" => (
            "Se agotó el tiempo de espera.",
            "Revisa la condición y las ventanas devueltas. Si esperabas un clic del usuario, dile cuál es la ventana.",
        ),
        "USER_CANCELLED" => (
            "La entrada está pausada por intervención humana.",
            "Observa el estado. Reanuda sólo cuando el usuario lo indique expresamente, con resume_after_user_cancel:true.",
        ),
        "INPUT_MONITOR_UNAVAILABLE" => (
            "No está disponible el observador de intervención humana.",
            "Comprueba que la sesión interactiva de Windows esté conectada y desbloqueada.",
        ),
        "UIA_HOST_TIMEOUT" | "UIA_HOST_FAILED" => (
            "El proceso de accesibilidad no respondió correctamente.",
            "Observa el estado actual. El host se volverá a iniciar en la próxima consulta. Si una acción pudo completarse, verifica el resultado antes de continuar.",
        ),
        "SNAPSHOT_STALE" | "STALE_OBSERVATION" | "STALE_SCREENSHOT" => (
            "La observación ya no se puede usar.",
            "Llama a desktop_get_window_state y utiliza el nuevo snapshot_id o screenshotId.",
        ),
        "WINDOW_CHANGED" | "WINDOW_NOT_FOUND" | "WINDOW_NOT_VISIBLE" | "WINDOW_UNAVAILABLE" => (
            "El destino cambió o ya no está disponible.",
            "Restaura o vuelve a localizar la ventana por id y pid antes de observarla.",
        ),
        "WINDOW_LAYOUT_UNAVAILABLE"
        | "WINDOW_LAYOUT_UNSUPPORTED"
        | "WINDOW_LAYOUT_NOT_CONFIRMED" => (
            "No se pudo aplicar el tamaño o estado de ventana solicitado.",
            "Comprueba que sea una ventana principal redimensionable y observa su tamaño real antes de continuar.",
        ),
        "POINTER_CHANGED" => (
            "El puntero se apartó del punto verificado.",
            "Comprueba el estado del control y toma una observación nueva antes de repetir.",
        ),
        "MENU_ITEM_AMBIGUOUS" => (
            "Hay más de una coincidencia en el menú.",
            "Revisa candidates y proporciona una etiqueta exacta y única.",
        ),
        "OPTION_AMBIGUOUS" => (
            "Hay varias opciones con la misma etiqueta.",
            "Observa la lista y distingue la opción con su contexto antes de seleccionarla.",
        ),
        "OPTION_NOT_EXPOSED" | "OPTION_SEARCH_INCOMPLETE" => (
            "La opción no se pudo identificar por accesibilidad.",
            "Observa el combo o la lista. Si hace falta, desplázate dentro de ese control y vuelve a buscar o recorta el área visible.",
        ),
        "MENU_ITEM_NOT_FOUND" => (
            "La opción no aparece en el inventario consultado.",
            "Revisa candidates y confirma la ruta desde su menú padre.",
        ),
        "MENU_NOT_ACTIVE"
        | "MENU_SEARCH_INCOMPLETE"
        | "MENU_STATE_UNVERIFIED"
        | "MENU_CLEANUP_FAILED"
        | "MENU_TIMEOUT" => (
            "La navegación del menú no pudo verificarse.",
            "Abre el menú padre y observa el desplegable actual. Usa OCR local si faltan etiquetas.",
        ),
        "INPUT_BUSY" => (
            "Otro cliente controla el escritorio o hay teclas o botones físicos presionados.",
            "Suelta las teclas modificadoras y los botones del ratón, y espera a que termine el otro cliente antes de observar de nuevo.",
        ),
        "INPUT_BLOCKED"
        | "INPUT_DISABLED"
        | "INPUT_CLEANUP_FAILED"
        | "INPUT_LOCK_FAILED"
        | "SESSION_NOT_READY" => (
            "La sesión no está disponible para enviar entrada.",
            "Ejecuta doctor y comprueba que el escritorio esté visible, activo y desbloqueado.",
        ),
        "OUTSIDE_TARGET" | "POINT_NOT_TARGET" | "POINT_OUTSIDE_DESKTOP" => (
            "El punto está fuera del destino autorizado.",
            "Usa una captura reciente y comprueba el HWND y el sistema de coordenadas antes de pulsar.",
        ),
        "OCR_UNAVAILABLE" => (
            "El motor OCR local no está disponible.",
            "Extrae el paquete completo y comprueba ocr.ready con doctor.",
        ),
        "OCR_TIMEOUT" | "OCR_FAILED" | "OCR_CAPTURE_REQUIRED" => (
            "No se pudo completar el OCR local.",
            "Toma una captura nueva de la ventana y prueba un recorte más pequeño que incluya líneas completas.",
        ),
        "EVIDENCE_WRITE_FAILED" => (
            "No se pudo guardar la evidencia.",
            "Usa una ruta absoluta con permiso de escritura y un nombre PNG nuevo.",
        ),
        "INVALID_PARAMS" | "INVALID_REQUEST" => (
            "Los parámetros no cumplen el esquema de la herramienta.",
            "Revisa tools/list. En OCR, comprueba region_space, image_scale y los límites del rectángulo.",
        ),
        "CAPTURE_FAILED" | "WGC_FAILED" | "CAPTURE_TOO_LARGE" | "IMAGE_TOO_LARGE" | "DPI_ERROR" => {
            (
                "La captura de la ventana no se completó.",
                "Comprueba que la ventana esté visible y prueba PrintWindow o una escala de imagen menor.",
            )
        }
        "UIA_FAILED"
        | "UIA_TIMEOUT"
        | "UIA_ACTION_FAILED"
        | "ELEMENT_NOT_FOUND"
        | "ELEMENT_CHANGED"
        | "ELEMENT_IDENTITY_UNAVAILABLE"
        | "ELEMENT_UNAVAILABLE" => (
            "No se pudo confirmar el elemento por accesibilidad.",
            "Observa de nuevo la ventana y revisa el índice, el estado y la identidad del elemento.",
        ),
        "PASSWORD_EXCLUDED" | "PATTERN_UNSUPPORTED" | "READ_ONLY" => (
            "El control no admite esta acción semántica.",
            "Revisa el tipo de control y sus patrones de accesibilidad antes de elegir otra acción.",
        ),
        "NO_EFFECT" => (
            "No se observó el efecto esperado.",
            "Observa la ventana para confirmar el estado antes de decidir si corresponde reintentar.",
        ),
        "BATCH_TARGET_UNRESOLVED" => (
            "El lote no pudo identificar un destino único.",
            "Acota por título exacto, PID o id. No se ejecutó ningún paso.",
        ),
        "BATCH_PRECONDITION_FAILED" => (
            "La condición del control no se pudo verificar.",
            "Comprueba coincidencia, estado y foco antes de continuar.",
        ),
        "BATCH_STEP_FAILED" => (
            "El lote se detuvo en el primer paso fallido.",
            "Revisa completed_steps, results y step_error. Verifica qué ocurrió antes de enviar sólo los pasos pendientes.",
        ),
        "BATCH_RESULT_LIMIT" => (
            "El resultado del lote superó el límite.",
            "Acota las observaciones. Comprueba si el último paso ya ocurrió.",
        ),
        "CANCELLED" => (
            "Se canceló la operación.",
            "Vuelve a observar el destino antes de continuar.",
        ),
        _ => (
            "No se completó la operación.",
            "Revisa el detalle y el código del error antes de repetir la llamada.",
        ),
    };
    let focus_locked = code == "FOREGROUND_LOCKED";
    if value.get("detail").is_none() && value["message"] != message {
        value["detail"] = value["message"].clone();
    }
    value["message"] = json!(message);
    value["hint"] = if focus_locked {
        value["retriable"] = json!(true);
        let title = value["context"]["target"]["title"]
            .as_str()
            .filter(|title| !title.is_empty())
            .unwrap_or("la ventana seleccionada");
        json!(format!(
            "Pide al usuario que haga clic en «{title}». Espera con desktop_wait usando context.until y vuelve a observar la ventana."
        ))
    } else {
        json!(hint)
    };
    if let Some(foreground) = value
        .get_mut("context")
        .and_then(|context| context.get_mut("effects"))
        .and_then(|effects| effects.get_mut("foreground"))
        .and_then(Value::as_object_mut)
    {
        foreground.retain(|key, _| matches!(key.as_str(), "id" | "title" | "pid" | "kind"));
    }
    value
}
fn value_of(code: &str, message: &str) -> Value {
    let e = fail(code, message, json!({}));
    e.downcast_ref::<Failure>().unwrap().0.clone()
}
