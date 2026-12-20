use crate::server::{Error, Result};
use serde_json::{Value, json};

fn name(value: &Value) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && value.chars().count() <= 512).then(|| value.to_lowercase())
}

pub(crate) fn validate(find: &Value) -> Result<u64> {
    let invalid = || Error::new("INVALID_PARAMS", "find requiere name y opciones válidas.");
    if name(&find["name"]).is_none()
        || find
            .get("within")
            .is_some_and(|scope| !scope.is_object() || name(&scope["name"]).is_none())
        || find
            .get("control_type")
            .is_some_and(|v| v.as_str().is_none())
        || find["within"]
            .get("control_type")
            .is_some_and(|v| v.as_str().is_none())
        || ["enabled", "include_bounds", "include_value"]
            .iter()
            .any(|key| find.get(key).is_some_and(|v| !v.is_boolean()))
    {
        return Err(invalid());
    }
    match find.get("wait_ms") {
        None => Ok(0),
        Some(value) => value.as_u64().filter(|v| *v <= 5000).ok_or_else(invalid),
    }
}

fn control_type(row: &Value) -> &'static str {
    const TYPES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    row["control_type_id"]
        .as_u64()
        .and_then(|v| v.checked_sub(50000))
        .and_then(|i| TYPES.get(i as usize))
        .copied()
        .unwrap_or("Unknown")
}

fn matches_label(row: &Value, label: &str, kind: Option<&str>) -> bool {
    row["is_password"] == false
        && name(&row["name"]).as_deref() == Some(label)
        && kind.is_none_or(|kind| kind.eq_ignore_ascii_case(control_type(row)))
}

fn inside(rows: &[Value], row: &Value, label: &str, kind: Option<&str>) -> bool {
    let mut parent = row["parent_index"].as_u64();
    for _ in 0..16 {
        let Some(row) = parent.and_then(|i| rows.get(i as usize)) else {
            return false;
        };
        if matches_label(row, label, kind) {
            return true;
        }
        parent = row["parent_index"].as_u64();
    }
    false
}

pub(crate) fn project(state: &mut Value, find: &Value) {
    let accessibility = state
        .as_object_mut()
        .unwrap()
        .remove("accessibility")
        .unwrap();
    let rows = accessibility["elements"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let label = name(&find["name"]).unwrap();
    let scope = find.get("within_ref").unwrap_or(&find["within"]);
    let within = name(&scope["name"]);
    let window = &state["window"]["bounds"];
    let mut count = 0;
    let mut matches = Vec::new();
    for row in rows {
        if row["offscreen"] != false
            || !matches_label(row, &label, find["control_type"].as_str())
            || within
                .as_deref()
                .is_some_and(|label| !inside(rows, row, label, scope["control_type"].as_str()))
            || find["enabled"]
                .as_bool()
                .is_some_and(|enabled| row["enabled"].as_bool() != Some(enabled))
        {
            continue;
        }
        count += 1;
        if matches.len() == 5 {
            continue;
        }
        let mut entry = json!({"element_index":row["index"],"name":row["name"],
            "control_type":control_type(row),"enabled":row["enabled"]});
        if find["include_bounds"] == true && row["bounds"].is_object() {
            let bounds = &row["bounds"];
            entry["bounds"] = json!({
                "x":bounds["x"].as_i64().unwrap_or(0)-window["x"].as_i64().unwrap_or(0),
                "y":bounds["y"].as_i64().unwrap_or(0)-window["y"].as_i64().unwrap_or(0),
                "width":bounds["width"],"height":bounds["height"]
            });
        }
        if find["include_value"] == true
            && let Some(value) = row["value"].as_str()
        {
            entry["value"] = json!(value.chars().take(256).collect::<String>());
            if value.chars().count() > 256 {
                entry["value_truncated"] = json!(true);
            }
        }
        if find["include_value"] == true {
            if let Some(option) = row["selected_option"].as_str() {
                entry["selected_option"] = json!(option.chars().take(256).collect::<String>());
                if option.chars().count() > 256 {
                    entry["value_truncated"] = json!(true);
                }
            }
            if row["value_truncated"] == true {
                entry["value_truncated"] = json!(true);
            }
        }
        matches.push(entry);
    }
    let truncated = count > matches.len() || accessibility["truncated"] != false;
    state["matches"] = json!(matches);
    state["matched_count"] = json!(count);
    state["truncated"] = json!(truncated);
    state["matched"] = json!(count == 1 && !truncated);
}

pub(crate) fn selector(field: &Value) -> Value {
    let mut query = json!({"name":field["name"]});
    for key in ["control_type", "within", "within_ref"] {
        if let Some(value) = field.get(key) {
            query[key] = value.clone();
        }
    }
    query
}

pub(crate) fn validate_form(p: &Value) -> Result<&[Value]> {
    let invalid = || {
        Error::new(
            "INVALID_PARAMS",
            "Usa form con 1 a 48 campos únicos, selectores y valores válidos.",
        )
    };
    let allowed = [
        "name",
        "control_type",
        "within",
        "within_ref",
        "value",
        "option",
        "wait_until",
        "wait_timeout_ms",
    ];
    if p.as_object().is_none_or(|o| {
        o.keys()
            .any(|k| !["window", "form", "include_timing"].contains(&k.as_str()))
    }) || p.get("include_timing").is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid());
    }
    let fields = p["form"]
        .as_array()
        .filter(|a| (1..=48).contains(&a.len()))
        .ok_or_else(invalid)?;
    let mut keys = std::collections::HashSet::new();
    for field in fields {
        if field
            .as_object()
            .is_none_or(|o| o.keys().any(|k| !allowed.contains(&k.as_str())))
        {
            return Err(invalid());
        }
        if !crate::form_scopes::valid(field) {
            return Err(invalid());
        }
        let scope = field.get("within_ref").unwrap_or(&field["within"]);
        validate(&selector(field))?;
        let key = [
            &field["name"],
            &field["control_type"],
            &scope["name"],
            &scope["control_type"],
        ]
        .map(|v| v.as_str().unwrap_or("").trim().to_lowercase());
        if !keys.insert(key) {
            return Err(invalid());
        }
        let value = field.get("value");
        let option = field.get("option");
        if value.is_some() && option.is_some()
            || value
                .or(option)
                .is_some_and(|v| v.as_str().is_none_or(|s| s.chars().count() > 256))
            || option.is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
        {
            return Err(invalid());
        }
        if let Some(wait) = field.get("wait_until") {
            if value.or(option).is_none()
                || wait.as_object().is_none_or(|o| {
                    o.keys().any(|k| {
                        !["name", "control_type", "within", "enabled"].contains(&k.as_str())
                    })
                })
            {
                return Err(invalid());
            }
            validate(wait)?;
        }
        if let Some(timeout) = field.get("wait_timeout_ms") {
            if field.get("wait_until").is_none() || timeout.as_u64().is_none_or(|v| v > 5000) {
                return Err(invalid());
            }
        }
    }
    Ok(fields)
}

pub(crate) fn proof(field: &Value, finding: &Value) -> Value {
    let mut item = selector(field);
    let property = if field.get("option").is_some() {
        "selected_option"
    } else {
        "value"
    };
    let expected = field.get("value").or_else(|| field.get("option"));
    let actual = finding["matches"][0]
        .get(property)
        .filter(|v| v.is_string());
    let status = if finding["truncated"] != false {
        "incomplete"
    } else if finding["matched_count"] == 0 {
        "missing"
    } else if finding["matched"] != true {
        "ambiguous"
    } else if finding["matches"][0]["value_truncated"] == true {
        "incomplete"
    } else if let Some(actual) = actual {
        item["value"] = actual.clone();
        if expected.is_some_and(|e| e != actual) {
            item["expected"] = expected.unwrap().clone();
            "mismatch"
        } else {
            "ok"
        }
    } else {
        "value_unavailable"
    };
    if status != "ok" {
        item["status"] = json!(status);
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_validates_all_fields_before_input() {
        let good = json!({"window":{"id":"1","pid":2,"identity":"a"},"form":[
            {"name":"Región","control_type":"List","option":"090",
             "wait_until":{"name":"Centro","enabled":true}},
            {"name":"Centro","control_type":"List","option":"010"},
            {"name":"Saldo","control_type":"Edit"}]});
        assert_eq!(validate_form(&good).unwrap().len(), 3);
        let mut duplicate = good.clone();
        duplicate["form"][2]["name"] = json!("región");
        duplicate["form"][2]["control_type"] = json!("List");
        assert!(validate_form(&duplicate).is_err());
        let mut mixed = good.clone();
        mixed["form"][1]["value"] = json!("010");
        assert!(validate_form(&mixed).is_err());
        let mut invalid_wait = good.clone();
        invalid_wait["form"][2]["wait_until"] = json!({"name":"Otra"});
        assert!(validate_form(&invalid_wait).is_err());
        let mut bad_timeout = good.clone();
        bad_timeout["form"][0]["wait_timeout_ms"] = json!(5001);
        assert!(validate_form(&bad_timeout).is_err());
    }

    #[test]
    fn form_proof_requires_current_selected_option_and_unique_match() {
        let f = json!({"name":"Región","option":"090"});
        let mut finding = json!({"matched":true,"matched_count":1,"truncated":false,
          "matches":[{"value":"090","selected_option":"080"}]});
        assert_eq!(proof(&f, &finding)["status"], "mismatch");
        finding["matches"][0]["selected_option"] = json!("090");
        assert!(proof(&f, &finding).get("status").is_none());
        finding["truncated"] = json!(true);
        assert_eq!(proof(&f, &finding)["status"], "incomplete");
    }

    #[test]
    fn scoped_enabled_find_preserves_the_element_index_and_window_relative_bounds() {
        let mut state = json!({"window":{"bounds":{"x":-500,"y":80}},"observation_id":"current",
        "accessibility":{"truncated":false,"elements":[
            {"index":0,"name":"Shipping","control_type_id":50026,"is_password":false},
            {"index":1,"parent_index":0,"name":"City","control_type_id":50003,"is_password":false,
                "offscreen":false,"enabled":true,"bounds":{"x":-490,"y":100,"width":80,"height":20}},
            {"index":2,"parent_index":0,"name":"City","control_type_id":50003,"is_password":true,
                "offscreen":false,"enabled":true,"value":"secret"},
            {"index":3,"name":"City","control_type_id":50003,"is_password":false,
                "offscreen":false,"enabled":true}
        ]}});
        let find = json!({"name":"city","control_type":"ComboBox","enabled":true,"include_bounds":true,
            "include_value":true,"within":{"name":"Shipping","control_type":"Group"},"wait_ms":5000});
        assert_eq!(validate(&find).unwrap(), 5000);
        project(&mut state, &find);
        assert_eq!(state["matched"], true);
        assert_eq!(state["observation_id"], "current");
        assert_eq!(state["matches"][0]["element_index"], 1);
        assert_eq!(
            state["matches"][0]["bounds"],
            json!({"x":10,"y":20,"width":80,"height":20})
        );
        assert!(!state.to_string().contains("secret"));
    }

    #[test]
    fn truncated_search_cannot_confirm_a_unique_match() {
        let mut state = json!({"accessibility":{"truncated":true,"elements":[
            {"index":0,"name":"City","is_password":false,"offscreen":false}
        ]}});
        project(&mut state, &json!({"name":"City"}));
        assert_eq!(state["matched_count"], 1);
        assert_eq!(state["matched"], false);
    }
}
