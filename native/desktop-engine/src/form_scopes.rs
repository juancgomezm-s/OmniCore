//! Request-local bindings. Never accept a RuntimeId or an ancestor path from a client.
use crate::{
    accessibility::form_control_type_id,
    server::{Error, Result},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Key = (i32, String);

fn key(scope: &Value) -> Option<Key> {
    let name = scope["name"].as_str()?.trim();
    if name.is_empty() || name.chars().count() > 512 || scope.as_object()?.len() != 2 {
        return None;
    }
    Some((
        form_control_type_id(scope["control_type"].as_str()?)?,
        name.to_lowercase(),
    ))
}

pub fn valid(field: &Value) -> bool {
    field
        .get("within_ref")
        .is_none_or(|scope| field.get("within").is_none() && key(scope).is_some())
}

#[derive(Default)]
pub struct Bindings {
    pid: Option<u64>,
    paths: BTreeMap<Key, Option<Value>>,
    written: Vec<Value>,
}
fn changed() -> Error {
    Error::new(
        "FORM_SCOPE_CHANGED",
        "No se pudo confirmar el contenedor original y único del formulario.",
    )
}
impl Bindings {
    pub fn new(fields: &[Value]) -> Self {
        let paths = fields
            .iter()
            .filter_map(|f| key(&f["within_ref"]))
            .map(|k| (k, None))
            .collect();
        Self {
            pid: None,
            paths,
            written: Vec::new(),
        }
    }
    pub fn types(&self) -> Value {
        let mut types: Vec<_> = self.paths.keys().map(|k| k.0).collect();
        types.dedup();
        json!(types)
    }
    // Resolve every scope (including read-only fields) before the first write.
    // Subsequent observations can confirm a binding but cannot replace it.
    pub fn observe(&mut self, state: &Value) -> Result<()> {
        if self.paths.is_empty() {
            return Ok(());
        }
        let tree = &state["accessibility"];
        if tree["truncated"] != false || !tree["process_id"].is_number() {
            return Err(changed());
        }
        let pid = tree["process_id"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or_else(changed)?;
        if *self.pid.get_or_insert(pid) != pid {
            return Err(changed());
        }
        let rows = tree["elements"].as_array().ok_or_else(changed)?;
        let mut counts = std::collections::HashMap::new();
        for row in rows {
            *counts.entry(&row["runtime_id"]).or_insert(0) += 1;
        }
        for ((kind, label), pinned) in &mut self.paths {
            let mut matches = rows.iter().filter(|row| {
                row["control_type_id"] == *kind
                    && row["is_password"] == false
                    && row["name"]
                        .as_str()
                        .is_some_and(|name| name.trim().to_lowercase() == *label)
            });
            let mut current = matches.next().ok_or_else(changed)?;
            if matches.next().is_some()
                || current["offscreen"] != false
                || current["enabled"] != true
            {
                return Err(changed());
            }
            let mut path = Vec::new();
            loop {
                if path.len() > 16
                    || current["is_password"] != false
                    || current["process_id"] != tree["process_id"]
                    || counts.get(&current["runtime_id"]) != Some(&1)
                    || current["runtime_id"]
                        .as_array()
                        .is_none_or(|ids| ids.is_empty())
                {
                    return Err(changed());
                }
                path.push(current["runtime_id"].clone());
                if current["index"] == 0 {
                    break;
                }
                current = current["parent_index"]
                    .as_u64()
                    .and_then(|i| rows.get(i as usize))
                    .ok_or_else(changed)?;
            }
            let path = Value::Array(path);
            if pinned.get_or_insert_with(|| path.clone()) != &path {
                return Err(changed());
            }
        }
        Ok(())
    }
    pub fn selector(&self, field: &Value) -> Result<Value> {
        let mut selector = field.clone();
        if let Some(scope) = field.get("within_ref") {
            selector["pinned_path"] = self
                .paths
                .get(&key(scope).ok_or_else(changed)?)
                .and_then(Option::as_ref)
                .ok_or_else(changed)?
                .clone();
        }
        Ok(selector)
    }
    // Selectors with different labels/scopes can still alias the same control.
    pub fn pending(&self, state: &Value, index: &Value) -> Result<Option<Value>> {
        if self.paths.is_empty() {
            return Ok(None);
        }
        let id = &state["accessibility"]["elements"][index.as_u64().ok_or_else(changed)? as usize]
            ["runtime_id"];
        if id.as_array().is_none_or(|ids| ids.is_empty())
            || self.written.contains(id)
            || state["accessibility"]["elements"]
                .as_array()
                .ok_or_else(changed)?
                .iter()
                .filter(|row| &row["runtime_id"] == id)
                .count()
                != 1
        {
            return Err(Error::new(
                "FORM_TARGET_CONFLICT",
                "El control carece de identidad o ya se modificó en este formulario.",
            ));
        }
        Ok(Some(id.clone()))
    }
    pub fn complete(&mut self, pending: Option<Value>) {
        self.written.extend(pending);
    }
}

/// Keep references for errors and repeated labels. A successful, uniquely
/// named field is already identified by name and position in the result.
pub fn compact(proof: &mut [Value]) {
    let mut counts = BTreeMap::new();
    let label = |f: &Value| f["name"].as_str().unwrap_or("").trim().to_lowercase();
    for item in proof.iter() {
        *counts.entry(label(item)).or_insert(0) += 1;
    }
    for item in proof {
        if item.get("status").is_none()
            && counts[&label(item)] == 1
            && let Some(object) = item.as_object_mut()
        {
            object.remove("within_ref");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_is_never_rebound() {
        let f = json!({"name":"X","within_ref":{"name":"Grupo","control_type":"Pane"}});
        let mut b = Bindings::new(&[f.clone()]);
        let mut s = json!({"accessibility":{"process_id":42,"truncated":false,"elements":[
            {"index":0,"runtime_id":[1],"process_id":42,"is_password":false},
            {"index":1,"runtime_id":[2],"process_id":42,"is_password":false,"parent_index":0},
            {"index":2,"runtime_id":[3],"process_id":42,"is_password":false,"parent_index":1,
             "name":" GRUPO ","control_type_id":50033,"offscreen":false,"enabled":true}]}});
        assert!(b.selector(&f).is_err());
        b.observe(&s).unwrap();
        assert_eq!(
            b.selector(&f).unwrap()["pinned_path"],
            json!([[3], [2], [1]])
        );
        for (i, k, v) in [
            (2, "runtime_id", json!([4])),
            (2, "parent_index", json!(0)),
            (1, "runtime_id", json!([9])),
            (1, "is_password", json!(true)),
            (2, "enabled", json!(false)),
            (1, "process_id", json!(7)),
        ] {
            let mut bad = s.clone();
            bad["accessibility"]["elements"][i as usize][k] = v;
            assert!(b.observe(&bad).is_err());
        }
        b.observe(&s).unwrap();
        let mut duplicate = s.clone();
        duplicate["accessibility"]["elements"][1]["runtime_id"] = json!([3]);
        assert!(b.observe(&duplicate).is_err());
        assert!(b.pending(&duplicate, &json!(2)).is_err());
        let mut other = s.clone();
        other["accessibility"]["process_id"] = json!(43);
        for row in other["accessibility"]["elements"].as_array_mut().unwrap() {
            row["process_id"] = json!(43);
        }
        assert!(b.observe(&other).is_err());
        s["accessibility"]["truncated"] = json!(true);
        assert!(b.observe(&s).is_err());
    }
    #[test]
    fn no_scope_alias_or_client_supplied_path() {
        let r = json!({"name":"Group","control_type":"Group"});
        assert!(!valid(&json!({"within_ref":r,"within":r})));
        assert!(!valid(
            &json!({"within_ref":{"name":"G","control_type":"Pane","pinned_path":[]}})
        ));
        assert!(!valid(
            &json!({"within_ref":{"name":"G","control_type":"Bogus"}})
        ));
        let mut rows = vec![
            json!({"name":"A","within_ref":r}),
            json!({"name":"a","within_ref":r}),
            json!({"name":"B","within_ref":r}),
            json!({"name":"C","within_ref":r,"status":"missing"}),
        ];
        compact(&mut rows);
        assert!(rows[2].get("within_ref").is_none());
        for i in [0, 1, 3] {
            assert_eq!(rows[i]["within_ref"], r);
        }
    }
}
