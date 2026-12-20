use serde_json::{Value, json};
pub fn control_type(id: i64) -> &'static str {
    control_types(id).0
}

fn control_types(id: i64) -> (&'static str, &'static str) {
    const TYPES: [(&str, &str); 41] = [
        ("Button", "Botón"),
        ("Calendar", "Calendario"),
        ("CheckBox", "Casilla"),
        ("ComboBox", "Lista desplegable"),
        ("Edit", "Campo editable"),
        ("Hyperlink", "Enlace"),
        ("Image", "Imagen"),
        ("ListItem", "Elemento de lista"),
        ("List", "Lista"),
        ("Menu", "Menú"),
        ("MenuBar", "Barra de menús"),
        ("MenuItem", "Opción de menú"),
        ("ProgressBar", "Barra de progreso"),
        ("RadioButton", "Botón de opción"),
        ("ScrollBar", "Barra de desplazamiento"),
        ("Slider", "Deslizador"),
        ("Spinner", "Selector numérico"),
        ("StatusBar", "Barra de estado"),
        ("Tab", "Pestañas"),
        ("TabItem", "Pestaña"),
        ("Text", "Texto"),
        ("ToolBar", "Barra de herramientas"),
        ("ToolTip", "Información emergente"),
        ("Tree", "Árbol"),
        ("TreeItem", "Elemento de árbol"),
        ("Custom", "Control personalizado"),
        ("Group", "Grupo"),
        ("Thumb", "Tirador"),
        ("DataGrid", "Cuadrícula"),
        ("DataItem", "Elemento de datos"),
        ("Document", "Documento"),
        ("SplitButton", "Botón dividido"),
        ("Window", "Ventana"),
        ("Pane", "Panel"),
        ("Header", "Cabecera"),
        ("HeaderItem", "Elemento de cabecera"),
        ("Table", "Tabla"),
        ("TitleBar", "Barra de título"),
        ("Separator", "Separador"),
        ("SemanticZoom", "Zoom semántico"),
        ("AppBar", "Barra de aplicaciones"),
    ];
    id.checked_sub(50000)
        .and_then(|n| TYPES.get(n as usize).copied())
        .unwrap_or(("Unknown", "Desconocido"))
}
fn relative(bounds: &Value, window: &Value) -> Value {
    json!({"x":bounds["x"].as_i64().unwrap_or(0)-window["bounds"]["x"].as_i64().unwrap_or(0),"y":bounds["y"].as_i64().unwrap_or(0)-window["bounds"]["y"].as_i64().unwrap_or(0),"width":bounds["width"],"height":bounds["height"]})
}

#[derive(Clone, Copy)]
struct Bounds {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Bounds {
    fn read(value: &Value) -> Option<Self> {
        let (left, top) = (value["x"].as_i64()?, value["y"].as_i64()?);
        let (width, height) = (value["width"].as_i64()?, value["height"].as_i64()?);
        (width > 0 && height > 0).then_some(Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        })
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    fn empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    fn json(self) -> Value {
        json!({"x":self.left,"y":self.top,"width":self.right-self.left,"height":self.bottom-self.top})
    }
}

fn visible_bounds(rows: &[Value], row: &Value, window: &Value) -> Option<Bounds> {
    let mut bounds = Bounds::read(&row["bounds"])?;
    if let Some(outer) = Bounds::read(&window["bounds"]) {
        bounds = bounds.intersect(outer);
    }
    let mut element = row;
    for _ in 0..16 {
        // A nonclient scrollbar can sit outside the client rectangle of its Pane.
        if element["control_type_id"] == 50014 {
            break;
        }
        let Some(parent) = element["parent_index"]
            .as_u64()
            .and_then(|i| rows.get(i as usize))
        else {
            break;
        };
        if matches!(
            parent["control_type_id"].as_i64(),
            Some(50008 | 50023 | 50028 | 50033 | 50036)
        ) && let Some(clip) = Bounds::read(&parent["bounds"])
        {
            bounds = bounds.intersect(clip);
        }
        element = parent;
    }
    Some(bounds)
}

pub fn is_offscreen(rows: &[Value], row: &Value, window: &Value) -> bool {
    row["offscreen"] == true || visible_bounds(rows, row, window).is_some_and(Bounds::empty)
}

pub fn dialog(window: &Value, accessibility: &Value) -> Value {
    let rows = accessibility["elements"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut text = Vec::<String>::new();
    let mut buttons = Vec::new();
    for e in rows {
        if e["is_password"] != false {
            continue;
        }
        let kind = e["control_type_id"].as_i64().unwrap_or(0);
        if kind == 50000 {
            buttons.push(json!({"name":e["name"],"element_index":e["index"],"is_default":e["is_default"]==true}));
        } else if [50020, 50004, 50030].contains(&kind) {
            for field in ["name", "value"] {
                if let Some(value) = e[field].as_str().filter(|s| !s.is_empty())
                    && value != window["title"].as_str().unwrap_or("")
                    && !text.iter().any(|v| v == value)
                {
                    text.push(value.chars().take(8192).collect());
                }
            }
        }
    }
    json!({"title":window["title"],"icon":window["dialog_icon"].as_str().unwrap_or("unknown"),"text":text.join("\n"),"buttons":buttons})
}

fn inside(rows: &[Value], element: &Value, within: &Value) -> bool {
    let mut parent = element["parent_index"].as_u64();
    let name = within["name"].as_str().unwrap_or("").trim().to_lowercase();
    for _ in 0..16 {
        let Some(row) = parent.and_then(|index| rows.get(index as usize)) else {
            return false;
        };
        if row["is_password"] == false
            && row["name"]
                .as_str()
                .is_some_and(|s| s.trim().to_lowercase() == name)
            && within["control_type"].as_str().is_none_or(|kind| {
                kind.eq_ignore_ascii_case(control_type(
                    row["control_type_id"].as_i64().unwrap_or(0),
                ))
            })
        {
            return true;
        }
        parent = row["parent_index"].as_u64();
    }
    false
}

pub fn find(state: &Value, options: &Value) -> Value {
    let mut result = find_controls(&state["window"], &state["accessibility"], options);
    result["snapshot_id"] = state["snapshot_id"].clone();
    for key in ["screenshots", "saved_to", "visual_omitted"] {
        if let Some(value) = state.get(key)
            && !value.as_array().is_some_and(Vec::is_empty)
        {
            result[key] = value.clone();
        }
    }
    result
}

pub(crate) fn find_controls(w: &Value, accessibility: &Value, options: &Value) -> Value {
    let name = options["name"].as_str().map(|s| s.trim().to_lowercase());
    let partial = options["match"] == "contains";
    let kind = options["control_type"].as_str();
    let include_value = options["include_value"] == true;
    let cap = options["max_results"].as_u64().unwrap_or(5) as usize;
    let mut matches = Vec::new();
    let mut matched_count = 0;
    let rows = accessibility["elements"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    for row in rows {
        if row["is_password"] != false || row["offscreen"] == true {
            continue;
        }
        let Some(label) = row["name"].as_str() else {
            continue;
        };
        let control = control_type(row["control_type_id"].as_i64().unwrap_or(0));
        let candidate = label.trim().to_lowercase();
        if kind.is_some_and(|kind| !kind.eq_ignore_ascii_case(control))
            || name
                .as_ref()
                .is_some_and(|name| candidate != *name && !(partial && candidate.contains(name)))
            || options["enabled"]
                .as_bool()
                .is_some_and(|enabled| row["enabled"].as_bool() != Some(enabled))
            || options
                .get("within")
                .or_else(|| options.get("within_ref"))
                .is_some_and(|scope| !inside(rows, row, scope))
        {
            continue;
        }
        let visible = visible_bounds(rows, row, w);
        if visible.is_some_and(Bounds::empty) {
            continue;
        }
        matched_count += 1;
        if matches.len() == cap {
            continue;
        }
        let mut item = json!({"element_index":row["index"],"name":label,
            "control_type":control,"enabled":row["enabled"]==true});
        if options["include_bounds"] == true
            && let Some(visible) = visible
        {
            item["bounds"] = relative(&visible.json(), w);
        }
        if include_value && let Some(value) = row["value"].as_str() {
            item["value"] = json!(value.chars().take(256).collect::<String>());
            if value.chars().count() > 256 || row["value_truncated"] == true {
                item["value_truncated"] = json!(true);
            }
        }
        if include_value && let Some(option) = row["selected_option"].as_str() {
            item["selected_option"] = json!(option);
        }
        matches.push(item);
    }
    json!({
        "window":{"id":w["id"],"pid":w["pid"],"title":w["title"]},
        "matches":matches,"matched_count":matched_count,
        "truncated":accessibility["truncated"]==true || matched_count > cap,
    })
}

pub fn render(mut state: Value, detail: &str) -> Value {
    let w = state["window"].clone();
    let a = state["accessibility"].take();
    let rows = a["elements"].as_array().cloned().unwrap_or_default();
    let mut tree = Vec::new();
    let mut elements = Vec::new();
    for raw in &rows {
        let (control, label) = control_types(raw["control_type_id"].as_i64().unwrap_or(0));
        let mut e = json!({"element_index":raw["index"],"name":raw["name"],"control_type":control,"bounds":relative(&raw["bounds"],&w)});
        let mut flags = Vec::new();
        for (source, name, description) in [
            ("has_keyboard_focus", "focused", "enfocado"),
            ("has_submenu", "has_submenu", "con submenú"),
            ("is_highlighted", "highlighted", "resaltado"),
            ("expanded", "expanded", "expandido"),
            ("is_password", "password", "contraseña"),
        ] {
            if raw[source] == true {
                e[name] = json!(true);
                flags.push(description);
            }
        }
        if is_offscreen(&rows, raw, &w) {
            e["offscreen"] = json!(true);
            flags.push("fuera de vista");
        }
        if raw["enabled"] == false {
            e["disabled"] = json!(true);
            flags.push("deshabilitado");
        }
        for field in ["access_key", "accelerator_key"] {
            if let Some(v) = raw[field].as_str().filter(|s| !s.is_empty()) {
                e[field] = json!(v);
            }
        }
        let b = &e["bounds"];
        tree.push(
            format!(
                "[{}] {} {:?} ({},{} {}x{}) {}",
                raw["index"],
                label,
                if raw["is_password"] == false {
                    e["name"].as_str().unwrap_or("")
                } else {
                    "[oculto]"
                },
                b["x"],
                b["y"],
                b["width"],
                b["height"],
                flags.join(" ")
            )
            .trim_end()
            .to_owned(),
        );
        if detail == "full" {
            e["screen_bounds"] = raw["bounds"].clone();
            e["runtime_id"] = raw["runtime_id"].clone();
            e["control_type_id"] = raw["control_type_id"].clone();
            e["parent_index"] = raw["parent_index"].clone();
            e["is_password"] = raw["is_password"].clone();
            e["has_keyboard_focus"] = raw["has_keyboard_focus"].clone();
            if raw["is_password"] == false {
                for field in ["value", "selected_text"] {
                    if !raw[field].is_null() {
                        e[field] = raw[field].clone();
                    }
                }
            }
        }
        elements.push(e);
    }
    state.as_object_mut().unwrap().remove("accessibility");
    state.as_object_mut().unwrap().remove("observation_id");
    state["detail"] = json!(detail);
    state["truncated"] = a["truncated"].clone();
    state["coordinate_space"] = json!("window-relative-physical-pixels");
    if detail != "elements" {
        state["text"] = json!(tree.join("\n"));
    }
    if detail != "tree" {
        state["elements"] = json!(elements);
    }
    if detail != "full"
        && let Some(text) = a["document_text"].as_str().filter(|s| !s.is_empty())
    {
        state["document_text"] = json!(text.chars().take(2048).collect::<String>());
        if text.chars().count() > 2048 {
            state["text_truncated"] = json!(true);
        }
    }
    if detail == "full" {
        for field in [
            "document_text",
            "selected_text",
            "focused_element",
            "text_truncated",
        ] {
            state[field] = a[field].clone();
        }
    }
    if matches!(w["class_name"].as_str(), Some("#32770" | "ProAlertBox")) {
        state["dialog"] = dialog(&w, &a);
    }
    if detail != "full" {
        state["window"] = json!({"id":w["id"],"pid":w["pid"],"title":w["title"],"kind":w["kind"],"bounds":w["bounds"],"enabled":w["enabled"],"root_owner_id":w["root_owner_id"]});
    }
    state
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_tree_has_no_duplicate_elements_or_password_values() {
        let s = json!({"window":{"bounds":{"x":100,"y":200}},"accessibility":{"elements":[{"index":0,"name":"[redacted]","is_password":true,"value":"NEVER_COPY","control_type_id":50004,"bounds":{"x":110,"y":220,"width":20,"height":30}}]}});
        let r = render(s, "tree");
        assert!(r.get("elements").is_none());
        assert!(r.get("accessibility").is_none());
        assert!(!r.to_string().contains("NEVER_COPY"));
        assert!(r["text"].as_str().unwrap().contains("(10,20"));
        assert!(r["text"].as_str().unwrap().contains("Campo editable"));
    }

    #[test]
    fn find_filters_and_caps_without_leaking_passwords_or_unrequested_values() {
        let state = json!({"snapshot_id":"observación","window":{"id":4,"pid":5,"title":"Formulario"},
        "screenshots":[],"accessibility":{"document_text":"NO MOSTRAR","elements":[
            {"index":1,"name":"Aceptar","control_type_id":50000,"is_password":false,"enabled":true,"value":"PRIVADO"},
            {"index":2,"name":"Aceptar todo","control_type_id":50000,"is_password":false,"enabled":false},
            {"index":3,"name":"Aceptar","control_type_id":50000,"is_password":true,"value":"SECRETO"},
            {"index":4,"name":"Aceptar","control_type_id":50000,"is_password":false,"offscreen":true}
        ]}});
        let result = find(
            &state,
            &json!({"name":" ACEPTAR ","match":"contains","max_results":1}),
        );
        assert_eq!(result["matched_count"], 2);
        assert_eq!(result["truncated"], true);
        assert_eq!(
            result["matches"],
            json!([{"element_index":1,"name":"Aceptar","control_type":"Button","enabled":true}])
        );
        assert!(result.get("screenshots").is_none());
        let result = find(&state, &json!({"name":"Aceptar","include_value":true}));
        assert_eq!(result["matched_count"], 1);
        assert_eq!(result["matches"][0]["value"], "PRIVADO");
        assert!(!result.to_string().contains("SECRETO"));
    }

    #[test]
    fn find_clips_children_to_the_panel_and_keeps_its_nonclient_thumb() {
        let state = json!({"window":{"bounds":{"x":0,"y":0,"width":300,"height":350}},
        "accessibility":{"elements":[
            {"index":0,"name":"Panel","control_type_id":50033,"is_password":false,
                "bounds":{"x":10,"y":20,"width":180,"height":100}},
            {"index":1,"parent_index":0,"name":"Oculto","control_type_id":50004,"is_password":false,
                "offscreen":false,"bounds":{"x":20,"y":130,"width":60,"height":20}},
            {"index":2,"parent_index":0,"name":"Parcial","control_type_id":50004,"is_password":false,
                "bounds":{"x":20,"y":110,"width":60,"height":20}},
            {"index":3,"parent_index":0,"name":"","control_type_id":50014,"is_password":false,
                "bounds":{"x":190,"y":20,"width":17,"height":100}},
            {"index":4,"parent_index":3,"name":"","control_type_id":50027,"is_password":false,
                "bounds":{"x":190,"y":40,"width":17,"height":30}}
        ]}});
        let edits = find(
            &state,
            &json!({"control_type":"Edit","include_bounds":true}),
        );
        assert_eq!(edits["matched_count"], 1);
        assert_eq!(edits["matches"][0]["name"], "Parcial");
        assert_eq!(edits["matches"][0]["bounds"]["height"], 10);
        let thumb = find(
            &state,
            &json!({"control_type":"Thumb","within":{"name":"Panel"},"include_bounds":true}),
        );
        assert_eq!(thumb["matched_count"], 1);
        assert_eq!(thumb["matches"][0]["bounds"]["width"], 17);
        assert_eq!(render(state, "elements")["elements"][1]["offscreen"], true);
    }
}
