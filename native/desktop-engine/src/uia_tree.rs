//! Incremental, connection-scoped transport of freshly observed UIA rows.
//! The producer never treats the previous tree as evidence about live state.
use serde_json::{Value, json};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Key {
    window: i64,
    identity: String,
    maximum: u64,
}

pub(crate) fn enabled() -> bool {
    std::env::var_os("OMNIDESKTOP_UIA_INCREMENTAL").is_none_or(|v| v != "0")
}

pub(crate) fn key(data: &Value) -> Option<Key> {
    data["observation_id"].as_str()?;
    Some(Key {
        window: data["hwnd"].as_i64()?,
        identity: data["tree_identity"].as_str()?.to_owned(),
        maximum: data["max_elements"].as_u64()?,
    })
}

struct Base {
    key: Key,
    request: u64,
    rows: Vec<Value>,
}

#[derive(Default)]
pub(crate) struct Tree {
    base: Option<Base>,
}

impl Tree {
    pub(crate) fn reset(&mut self) {
        self.base = None;
    }

    pub(crate) fn encode(&mut self, key: Key, request: u64, result: &mut Value) {
        let Some(rows) = result["elements"].as_array() else {
            self.reset();
            return;
        };
        let next = Base {
            key,
            request,
            rows: rows.clone(),
        };
        if let Some(base) = self.base.take().filter(|base| base.key == next.key) {
            let changes: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(index, row)| base.rows.get(*index) != Some(*row))
                .map(|(index, row)| json!([index, row]))
                .collect();
            // Keep the full format for replacements with little common state.
            if changes.len() * 4 < rows.len() * 3 {
                result["tree_delta"] = json!({
                    "base":base.request,"length":rows.len(),"changes":changes
                });
                result.as_object_mut().unwrap().remove("elements");
            }
        }
        self.base = Some(next);
    }

    /// Rebuild an ordinary snapshot before exposing it to any engine caller.
    /// Reject mismatched bases, duplicate/out-of-range patches and missing rows.
    pub(crate) fn decode(&mut self, key: Key, request: u64, result: &mut Value) -> Option<usize> {
        let changed = if let Some(delta) = result.as_object_mut()?.remove("tree_delta") {
            let previous = self.base.take()?;
            if previous.key != key || delta["base"].as_u64()? != previous.request {
                return None;
            }
            let length = usize::try_from(delta["length"].as_u64()?).ok()?;
            if length > 500 || result.get("elements").is_some() {
                return None;
            }
            let mut rows = previous.rows;
            rows.resize(length, Value::Null);
            let changes = delta["changes"].as_array()?;
            let mut last = None;
            for patch in changes {
                let parts = patch.as_array()?;
                let [index, row] = parts.as_slice() else {
                    return None;
                };
                let index = usize::try_from(index.as_u64()?).ok()?;
                if index >= length || last.is_some_and(|last| last >= index) {
                    return None;
                }
                rows[index] = row.clone();
                last = Some(index);
            }
            result["elements"] = Value::Array(rows);
            changes.len()
        } else {
            result["elements"].as_array()?.len()
        };
        let rows = result["elements"].as_array()?;
        if rows.len() > 500
            || rows
                .iter()
                .enumerate()
                .any(|(i, row)| row["index"].as_u64() != Some(i as u64))
        {
            return None;
        }
        self.base = Some(Base {
            key,
            request,
            rows: rows.clone(),
        });
        Some(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(window: i64) -> Key {
        Key {
            window,
            identity: "first".into(),
            maximum: 200,
        }
    }

    fn snapshot(names: &[&str]) -> Value {
        json!({"elements":names.iter().enumerate().map(|(i,n)| json!({"index":i,"name":n})).collect::<Vec<_>>(),
            "document_text":"fresh"})
    }

    #[test]
    fn fresh_snapshots_round_trip_edits_deletion_and_reordering() {
        let mut producer = Tree::default();
        let mut consumer = Tree::default();
        for (i, names) in [
            &["root", "a", "b", "c", "d"][..],
            &["root", "a", "[redacted]", "c", "d"][..],
            &["root", "a", "[redacted]", "d"][..],
            &["root", "a", "d", "[redacted]", "new"][..],
            &["root", "a", "d", "[redacted]", "new"][..],
        ]
        .into_iter()
        .enumerate()
        {
            let before = snapshot(names);
            let mut wire = before.clone();
            producer.encode(key(1), i as u64, &mut wire);
            if i == 1 || i == 4 {
                assert!(wire.get("elements").is_none());
            }
            assert!(consumer.decode(key(1), i as u64, &mut wire).is_some());
            assert_eq!(wire, before);
        }
    }

    #[test]
    fn wrong_base_or_window_cannot_reuse_rows() {
        let mut producer = Tree::default();
        let mut consumer = Tree::default();
        let mut full = snapshot(&["root", "a", "b"]);
        producer.encode(key(1), 1, &mut full);
        consumer.decode(key(1), 1, &mut full).unwrap();
        let mut patch = snapshot(&["root", "a", "b"]);
        producer.encode(key(1), 2, &mut patch);
        assert!(consumer.decode(key(2), 2, &mut patch).is_none());
        let mut patch = snapshot(&["root", "a", "b"]);
        producer.encode(key(1), 3, &mut patch);
        assert!(consumer.decode(key(1), 3, &mut patch).is_none());
    }
}
