//! Visual routing for a single observation. No frame survives the request.
use crate::observation::{find_controls, is_offscreen};
use desktop_engine::server::CapturePlan;
use serde_json::{Value, json};

pub const MODEL_INPUT: &str = "omnidesktop.local/modelInput";
pub const MAX_CHANGE_PIXELS: u64 = 307_200;

/// A missing declaration preserves existing defaults. Zero is a hard limit.
pub fn max_images(host: &Value) -> Result<Option<u8>, &'static str> {
    let Some(model) = host.get(MODEL_INPUT) else {
        return Ok(None);
    };
    let n = model["maxImages"]
        .as_u64()
        .ok_or("maxImages debe ser un entero no negativo.")?;
    Ok(Some(n.min(2) as u8))
}

pub fn limit(session: Option<u8>, request: Option<u8>) -> Option<u8> {
    match (session, request) {
        (Some(s), Some(r)) => Some(s.min(r)),
        _ => session.or(request),
    }
}

// Explicit capture and evidence options keep their original contracts.
pub fn automatic(p: &Value) -> bool {
    p["visual"] == "auto"
        && p.get("include_screenshot").is_none()
        && p.get("save_to").is_none()
        && p.get("ocr").is_none()
        && p.get("menu").is_none()
        && p["include_text"] != false
}

pub fn unsafe_geometry(a: &Value) -> bool {
    a["truncated"] != false
        || a["elements"].as_array().is_none_or(|rows| {
            rows.is_empty()
                || rows.iter().any(|e| {
                    e["is_password"] != false && {
                        let b = &e["bounds"];
                        b["x"].as_i64().is_none()
                            || b["y"].as_i64().is_none()
                            || b["width"].as_u64().unwrap_or(0) == 0
                            || b["height"].as_u64().unwrap_or(0) == 0
                    }
                })
        })
}

fn group_region(w: &Value, hits: &Value) -> Option<Value> {
    let rows = hits["matches"].as_array()?;
    if rows.is_empty() || hits["truncated"] != false {
        return None;
    }
    let width = w["bounds"]["width"].as_i64()?;
    let height = w["bounds"]["height"].as_i64()?;
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for row in rows {
        let b = &row["bounds"];
        let (x, y) = (b["x"].as_i64()?, b["y"].as_i64()?);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + b["width"].as_i64()?);
        bottom = bottom.max(y + b["height"].as_i64()?);
    }
    // Include nearby labels to distinguish repeated controls.
    let (left, top) = ((left - 64).max(0), (top - 32).max(0));
    let (right, bottom) = ((right + 64).min(width), (bottom + 32).min(height));
    (right > left && bottom > top && (right - left) * (bottom - top) < width * height * 4 / 5)
        .then(|| json!({"x":left,"y":top,"width":right-left,"height":bottom-top}))
}

// Window chrome alone cannot describe the application underneath.
fn title_bar<'a>(rows: &'a [Value], mut e: &'a Value) -> bool {
    for _ in 0..16 {
        if e["control_type_id"] == 50037 {
            return true;
        }
        let Some(parent) = e["parent_index"]
            .as_u64()
            .and_then(|i| rows.get(i as usize))
        else {
            break;
        };
        e = parent;
    }
    false
}

/// Use the same matching rules as the returned UIA results. Never widen an
/// explicit pixel region. A type-only inventory can legitimately match many rows.
pub fn decide(p: &Value, w: &Value, a: &Value) -> Option<CapturePlan> {
    if unsafe_geometry(a) {
        return None;
    }
    let mut region = p.get("screenshot_region").cloned();
    if let Some(find) = p.get("find") {
        let mut query = find.clone();
        query["include_bounds"] = json!(true);
        query["include_value"] = json!(false);
        query["max_results"] = json!(30);
        let hits = find_controls(w, a, &query);
        if hits["matched_count"] == 1 || (hits["matched_count"] != 0 && find.get("name").is_none())
        {
            return None;
        }
        if region.is_none() {
            region = group_region(w, &hits);
            if region.is_none()
                && let Some(scope) = find.get("within")
            {
                let mut group = scope.clone();
                group["include_bounds"] = json!(true);
                let parents = find_controls(w, a, &group);
                if parents["matched_count"] == 1 {
                    region = parents["matches"][0].get("bounds").cloned();
                }
            }
        }
    } else if p["visual"] != "changes" && region.is_none() {
        let rows = a["elements"].as_array()?;
        let useful = rows.iter().any(|e| {
            e["is_password"] == false
                && !is_offscreen(rows, e, w)
                && !title_bar(rows, e)
                && e["name"].as_str().is_some_and(|s| !s.trim().is_empty())
                && matches!(
                    e["control_type_id"].as_i64(),
                    Some(
                        50000 | 50002
                            ..=50005 | 50007 | 50011 | 50013 | 50019 | 50024 | 50029 | 50034
                    )
                )
        });
        if useful {
            return None;
        }
    }
    let size = region.as_ref().unwrap_or(&w["bounds"]);
    let width = size["width"].as_f64()?;
    let height = size["height"].as_f64()?;
    // Bound unsolicited context; preserve the caller's explicit resolution.
    let scale = p["image_scale"].as_f64().unwrap_or_else(|| {
        (1_048_576.0 / (width * height))
            .sqrt()
            .min(1600.0 / width.max(height))
            .clamp(0.1, 1.0)
    });
    Some(CapturePlan {
        region,
        scale,
        optional: p["visual"] == "auto",
    })
}

/// At most two images, old first. Only the final observation can be acted on.
/// An A→B→A transition must retain B, even if its endpoints are identical.
pub fn summarize(frames: [Value; 3], offsets: [u64; 3]) -> (Vec<Value>, Value) {
    let [first, middle, last] = frames;
    let previous = if first["url"] != last["url"] {
        Some((first, 0))
    } else if middle["url"] != last["url"] {
        Some((middle, 1))
    } else {
        None
    };
    let mut shots = Vec::with_capacity(2);
    let mut summary = json!({"sample_ms":offsets,"changed":previous.is_some()});
    if let Some((mut old, index)) = previous {
        shots.push(json!({"historical":true,"url":old["url"].take()}));
        summary["previous_sample"] = json!(index);
    }
    shots.push(last);
    (shots, summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_buttons_alone_do_not_suppress_visual_fallback() {
        let w = json!({"bounds":{"x":0,"y":0,"width":640,"height":400}});
        let a = json!({"truncated":false,"elements":[
            {"is_password":false,"control_type_id":50037},
            {"is_password":false,"name":"Close","control_type_id":50000,"parent_index":0}]});
        assert!(decide(&json!({"visual":"auto"}), &w, &a).unwrap().optional);
    }
    #[test]
    fn auto_uses_visible_matches_and_respects_explicit_bounds() {
        let w = json!({"bounds":{"x":-1200,"y":10,"width":1000,"height":800}});
        let row = |x: i32| {
            json!({"index":1,"name":"Caja","is_password":false,"control_type_id":50000,
            "bounds":{"x":x,"y":130,"width":70,"height":20}})
        };
        let mut a = json!({"truncated":false,"elements":[row(-1000)]});
        let mut p = json!({"visual":"auto","find":{"name":"Caja"}});
        assert!(decide(&p, &w, &a).is_none());
        a["elements"].as_array_mut().unwrap().push(row(-800));
        assert_eq!(
            decide(&p, &w, &a).unwrap().region.unwrap(),
            json!({"x":136,"y":88,"width":398,"height":84})
        );
        p["screenshot_region"] = json!({"x":10,"y":30,"width":200,"height":150});
        assert_eq!(
            decide(&p, &w, &a).unwrap().region.unwrap(),
            p["screenshot_region"]
        );
        a["truncated"] = json!(true);
        assert!(decide(&p, &w, &a).is_none());
    }
    #[test]
    fn auto_limits_large_windows_but_preserves_explicit_scale() {
        let w = json!({"bounds":{"width":3840,"height":2160}});
        let a =
            json!({"truncated":false,"elements":[{"is_password":false,"control_type_id":50032}]});
        assert!(decide(&json!({}), &w, &a).unwrap().scale < 0.4);
        assert_eq!(decide(&json!({"image_scale":1}), &w, &a).unwrap().scale, 1.);
        assert!(unsafe_geometry(
            &json!({"truncated":false,"elements":[{"is_password":true}]})
        ));
    }
    #[test]
    fn transient_change_is_retained_without_a_stale_action_id() {
        let frame = |s: &str| json!({"url":s,"id":s});
        let (shots, meta) = summarize([frame("a"), frame("b"), frame("a")], [10, 20, 30]);
        assert_eq!(meta["previous_sample"], 1);
        assert_eq!(shots[0]["url"], "b");
        assert!(shots[0].get("id").is_none());
        assert_eq!(shots[1]["id"], "a");
        assert_eq!(
            summarize([frame("a"), frame("a"), frame("a")], [1, 2, 3])
                .0
                .len(),
            1
        );
    }
}
