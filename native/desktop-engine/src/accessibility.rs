use crate::{
    native,
    server::{Error, Result},
};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Instant};
use windows::Win32::{
    Foundation::{HWND, POINT},
    System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        Ole::{
            SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetLBound,
            SafeArrayGetUBound,
        },
    },
    UI::Accessibility::*,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
struct Registry {
    observation: String,
    window: isize,
    pid: i32,
    created: Instant,
    entries: HashMap<u64, IUIAutomationElement>,
    wait_hints: Vec<(String, i32, u64, bool)>,
}

/// All COM objects are confined to the worker's single MTA thread. Drop the
/// element registry and automation object before uninitializing COM.
pub(crate) struct Context {
    registry: Option<Registry>,
    hint_registry: Option<Registry>,
    automation: IUIAutomation,
    _apartment: Apartment,
    registry_hit: bool,
    lookup_reads: Option<u64>,
}
impl Context {
    pub(crate) fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|_| Error::new("UIA_FAILED", "No se pudo iniciar COM."))?;
            let apartment = Apartment;
            let automation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| Error::new("UIA_FAILED", "No se pudo iniciar UI Automation."))?;
            Ok(Self {
                registry: None,
                hint_registry: None,
                automation,
                _apartment: apartment,
                registry_hit: false,
                lookup_reads: None,
            })
        }
    }
    pub(crate) fn dispatch(&mut self, kind: &str, data: &Value) -> Result<Value> {
        self.registry_hit = false;
        self.lookup_reads = None;
        match kind {
            "accessibility" => snapshot(data, self),
            "focus" => focused(data, &self.automation),
            "menu" => menu_snapshot(data, &self.automation),
            "uia_action" => action(data, self),
            "form_wait_hint" => form_wait_hint(data, self),
            _ => Err(Error::new("INVALID_PARAMS", "Operación UIA desconocida.")),
        }
    }
    pub(crate) fn registry_hit(&self) -> bool {
        self.registry_hit
    }
    pub(crate) fn lookup_reads(&self) -> Option<u64> {
        self.lookup_reads
    }
}
fn limit(text: String, n: usize) -> String {
    text.chars().take(n).collect()
}
fn property<T>(
    use_cache: bool,
    cached: impl FnOnce() -> windows::core::Result<T>,
    live: impl FnOnce() -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    if use_cache {
        cached().or_else(|_| live())
    } else {
        live()
    }
}
/// Read focus directly, with a bounded ancestry/privacy check. Never traverse
/// or read the document just to populate post-action effects.
fn focused(data: &Value, automation: &IUIAutomation) -> Result<Value> {
    unsafe {
        let h = data["hwnd"]
            .as_i64()
            .ok_or_else(|| Error::new("INVALID_PARAMS", "Falta el HWND."))?
            as isize;
        native::validate_target(h)?;
        let pid = native::pid(h) as i32;
        let root = automation
            .ElementFromHandle(HWND(h as *mut _))
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo leer el destino."))?;
        let Ok(focus) = automation.GetFocusedElement() else {
            return Ok(
                json!({"focused_element":null,"scope":"target-window","status":"unavailable"}),
            );
        };
        let walker = automation
            .RawViewWalker()
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo validar el foco."))?;
        let mut ancestor = focus.clone();
        let mut contained = false;
        let mut sensitive = false;
        for _ in 0..64 {
            if ancestor.CurrentProcessId().ok() != Some(pid) {
                break;
            }
            sensitive |= ancestor
                .CurrentIsPassword()
                .ok()
                .is_none_or(|v| v.as_bool());
            if automation
                .CompareElements(&ancestor, &root)
                .is_ok_and(|v| v.as_bool())
            {
                contained = true;
                break;
            }
            let Ok(parent) = walker.GetParentElement(&ancestor) else {
                break;
            };
            ancestor = parent;
        }
        if !contained || native::pid(h) as i32 != pid {
            return Ok(json!({"focused_element":null,"scope":"target-window"}));
        }
        let name = if sensitive {
            "[redacted]".into()
        } else {
            limit(
                focus
                    .CurrentName()
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                512,
            )
        };
        Ok(
            json!({"focused_element":{"name":name,"control_type_id":focus.CurrentControlType().map(|v|v.0).unwrap_or(0),"is_password":sensitive},"scope":"target-window"}),
        )
    }
}
unsafe fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
    unsafe {
        let array = element.GetRuntimeId().ok()?;
        if array.is_null() {
            return None;
        }
        let result = (|| {
            if SafeArrayGetDim(array) != 1 {
                return None;
            }
            let lo = SafeArrayGetLBound(array, 1).ok()?;
            let hi = SafeArrayGetUBound(array, 1).ok()?;
            if hi < lo || hi - lo > 128 {
                return None;
            }
            let mut ids = Vec::new();
            for index in lo..=hi {
                let mut value = 0i32;
                SafeArrayGetElement(array, &index, &mut value as *mut _ as *mut _).ok()?;
                ids.push(value);
            }
            Some(ids)
        })();
        let _ = SafeArrayDestroy(array);
        result
    }
}
fn snapshot(data: &Value, context: &mut Context) -> Result<Value> {
    unsafe {
        let h = data["hwnd"]
            .as_i64()
            .ok_or_else(|| Error::new("INVALID_PARAMS", "Falta el HWND."))?
            as isize;
        let maximum = data["max_elements"].as_u64().unwrap_or(200).clamp(1, 500) as usize;
        let automation = &context.automation;
        let tree_key = crate::uia_tree::key(data).filter(|_| crate::uia_tree::enabled());
        let lookup = data["lookup_queries"]
            .as_array()
            .filter(|_| tree_key.is_some());
        let scopes = data["scope_types"].as_array().filter(|a| !a.is_empty());
        let mut lookup_reads = 0;
        let pid = native::pid(h) as i32;
        // Read the direct children in ControlView together. BuildUpdatedCache
        // applies TreeFilter to the cached view, including controls under raw
        // intermediate nodes. Never materialize the full subtree.
        let child_cache = if lookup.is_some() && data["form_lookup"] == true {
            (|| {
                let request = automation.CreateCacheRequest().ok()?;
                for property in [
                    UIA_ControlTypePropertyId,
                    UIA_BoundingRectanglePropertyId,
                    UIA_HasKeyboardFocusPropertyId,
                    UIA_IsEnabledPropertyId,
                    UIA_IsOffscreenPropertyId,
                    UIA_AccessKeyPropertyId,
                    UIA_AcceleratorKeyPropertyId,
                    UIA_NativeWindowHandlePropertyId,
                ] {
                    request.AddProperty(property).ok()?;
                }
                request
                    .SetTreeScope(TreeScope(TreeScope_Element.0 | TreeScope_Children.0))
                    .ok()?;
                request
                    .SetTreeFilter(&automation.ControlViewCondition().ok()?)
                    .ok()?;
                Some(request)
            })()
        } else {
            None
        };
        // Batch property retrieval at each tree navigation boundary. Full mode
        // preserves live pattern access and RuntimeIds needed by action checks.
        // Opt-in until provider-specific benchmarks justify a default. The
        // WinForms proxy in the paired baseline showed no consistent benefit.
        let cache = if std::env::var_os("OMNIDESKTOP_UIA_CACHE").is_some_and(|v| v == "1") {
            automation
                .CreateCacheRequest()
                .and_then(|cache| {
                    for property in [
                        UIA_ControlTypePropertyId,
                        UIA_BoundingRectanglePropertyId,
                        UIA_HasKeyboardFocusPropertyId,
                        UIA_IsEnabledPropertyId,
                        UIA_IsOffscreenPropertyId,
                        UIA_AccessKeyPropertyId,
                        UIA_AcceleratorKeyPropertyId,
                        UIA_NativeWindowHandlePropertyId,
                    ] {
                        cache.AddProperty(property)?;
                    }
                    cache.SetTreeScope(TreeScope_Element)?;
                    Ok(cache)
                })
                .ok()
        } else {
            None
        };
        let cached_root = cache.as_ref().and_then(|request| {
            automation
                .ElementFromHandleBuildCache(HWND(h as *mut _), request)
                .ok()
        });
        let root = cached_root
            .map_or_else(|| automation.ElementFromHandle(HWND(h as *mut _)), Ok)
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo leer la ventana seleccionada."))?;
        let walker = automation.ControlViewWalker().map_err(|_| {
            Error::new(
                "UIA_FAILED",
                "No se pudo recorrer el árbol de accesibilidad.",
            )
        })?;
        // Only actionable snapshots have an observation ID. Unscoped
        // diagnostics and task-switcher reads never create registered handles.
        let mut registry = data["observation_id"].as_str().map(|id| Registry {
            observation: id.to_owned(),
            window: h,
            pid,
            created: Instant::now(),
            entries: HashMap::with_capacity(maximum),
            wait_hints: Vec::new(),
        });
        let menu_metadata = crate::windowing::menu_items(h);
        let mut stack = vec![(root, 0usize, None::<usize>, false)];
        let mut elements = Vec::new();
        let mut lines = Vec::new();
        let mut document = String::new();
        let mut selected_text = String::new();
        let mut focused = None;
        let mut truncated = false;
        let mut redacted = 0;
        let mut examined = 0;
        while let Some((element, depth, parent, properties_cached)) = stack.pop() {
            examined += 1;
            if examined > 2000 || elements.len() >= maximum {
                truncated = true;
                break;
            }
            if element.CurrentProcessId().ok() != Some(pid) {
                continue;
            }
            let password = element.CurrentIsPassword().ok().map(|v| v.as_bool());
            let sensitive = password != Some(false);
            let index = elements.len();
            let control = property(
                properties_cached || cache.is_some(),
                || element.CachedControlType(),
                || element.CurrentControlType(),
            )
            .map(|id| id.0)
            .unwrap_or(0);
            let focus = property(
                properties_cached || cache.is_some(),
                || element.CachedHasKeyboardFocus(),
                || element.CurrentHasKeyboardFocus(),
            )
            .map(|b| b.as_bool())
            .unwrap_or(false);
            let relevant_name = data["form_lookup"] != true
                || scopes.is_some_and(|types| types.iter().any(|t| t == control))
                || focus
                || control == 50011
                || lookup.is_none_or(|queries| {
                    queries.iter().any(|query| {
                        query["control_type"].as_str().is_none_or(|kind| {
                            form_control_type_id(kind).is_none_or(|id| id == control)
                        }) || query.get("within").is_some_and(|scope| {
                            scope["control_type"].as_str().is_none_or(|kind| {
                                form_control_type_id(kind).is_none_or(|id| id == control)
                            })
                        })
                    })
                });
            let name = if sensitive {
                "[redacted]".to_string()
            } else if relevant_name {
                limit(
                    element
                        .CurrentName()
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    512,
                )
            } else {
                String::new()
            };
            let normalized_name = name.trim().to_lowercase();
            let matches_name = |q: &Value| {
                q["name"].as_str().is_none_or(|query| {
                    let query = query.trim().to_lowercase();
                    normalized_name == query
                        || q["match"] == "contains" && normalized_name.contains(&query)
                })
            };
            let lookup_candidate = lookup.is_none_or(|queries| queries.iter().any(matches_name));
            let read_value = lookup.is_none_or(|queries| {
                queries
                    .iter()
                    .any(|q| q["include_value"] == true && matches_name(q))
            });
            let menu_or_full = control == 50011 || lookup.is_none();
            let bounds = property(
                properties_cached || cache.is_some(),
                || element.CachedBoundingRectangle(),
                || element.CurrentBoundingRectangle(),
            )
            .ok()
            .map(|r| json!({"x":r.left,"y":r.top,"width":r.right-r.left,"height":r.bottom-r.top}));
            // Nonmatching rows still contribute topology, privacy, focus and
            // clipping. Only matching rows can become actionable references.
            let ids = (lookup_candidate || scopes.is_some())
                .then(|| runtime_id(&element))
                .flatten();
            let mut record = json!({"index":index,"parent_index":parent,"depth":depth,"name":name,"control_type_id":control,"bounds":bounds,"runtime_id":ids,"is_password":password,"process_id":pid,"has_keyboard_focus":focus,"enabled":property(properties_cached || cache.is_some(), ||element.CachedIsEnabled(), ||element.CurrentIsEnabled()).map(|b|b.as_bool()).unwrap_or(false),"offscreen":property(properties_cached || cache.is_some(), ||element.CachedIsOffscreen(), ||element.CurrentIsOffscreen()).map(|b|b.as_bool()).unwrap_or(true)});
            if data["task_switcher_title"].as_str() == Some(name.as_str())
                && matches!(control, 50007 | 50019 | 50029)
                && record["enabled"] == true
                && record["offscreen"] == false
            {
                let mut point = POINT::default();
                if element
                    .GetClickablePoint(&mut point)
                    .is_ok_and(|got| got.as_bool())
                {
                    record["clickable_point"] = json!({"x":point.x,"y":point.y});
                }
            }
            record["access_key"] = json!(if sensitive || !menu_or_full {
                String::new()
            } else {
                property(
                    properties_cached || cache.is_some(),
                    || element.CachedAccessKey(),
                    || element.CurrentAccessKey(),
                )
                .map(|v| limit(v.to_string(), 80))
                .unwrap_or_default()
            });
            record["accelerator_key"] = json!(if sensitive || !menu_or_full {
                String::new()
            } else {
                property(
                    properties_cached || cache.is_some(),
                    || element.CachedAcceleratorKey(),
                    || element.CurrentAcceleratorKey(),
                )
                .map(|v| limit(v.to_string(), 80))
                .unwrap_or_default()
            });
            record["native_hwnd"] = json!(if menu_or_full {
                property(
                    properties_cached || cache.is_some(),
                    || element.CachedNativeWindowHandle(),
                    || element.CurrentNativeWindowHandle(),
                )
                .map(|v| v.0 as isize)
                .unwrap_or(0)
            } else {
                0
            });
            let expand = menu_or_full
                .then(|| {
                    element
                        .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                            UIA_ExpandCollapsePatternId,
                        )
                        .ok()
                })
                .flatten()
                .and_then(|p| p.CurrentExpandCollapseState().ok())
                .map(|v| v.0);
            record["has_submenu"] = json!(control == 50011 && expand.is_some_and(|v| v != 3));
            record["expanded"] = json!(expand == Some(1));
            record["is_highlighted"] = json!(
                focus
                    || menu_or_full
                        && element
                            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                                UIA_SelectionItemPatternId,
                            )
                            .ok()
                            .and_then(|p| p.CurrentIsSelected().ok())
                            .is_some_and(|v| v.as_bool())
            );

            if control == 50011 && !sensitive {
                let matches: Vec<_> = menu_metadata
                    .iter()
                    .filter(|m| {
                        m["name"].as_str().is_some_and(|n| {
                            n.replace('&', "").to_lowercase()
                                == name.replace('&', "").to_lowercase()
                        })
                    })
                    .collect();
                if let [meta] = matches.as_slice() {
                    record["has_submenu"] = meta["has_submenu"].clone();
                    record["submenu_known"] = json!(true);
                    record["menu_position"] = meta["position"].clone();
                    record["is_highlighted"] =
                        json!(record["is_highlighted"] == true || meta["is_highlighted"] == true);
                    if meta["enabled"] == false {
                        record["enabled"] = json!(false);
                    }
                    for key in ["access_key", "accelerator_key"] {
                        if record[key].as_str().unwrap_or("").is_empty() {
                            record[key] = meta[key].clone();
                        }
                    }
                } else {
                    record["submenu_known"] = json!(expand.is_some());
                }
            }
            record["is_default"] = json!(
                lookup.is_none()
                    && element
                        .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                            UIA_LegacyIAccessiblePatternId,
                        )
                        .ok()
                        .and_then(|p| p.CurrentState().ok())
                        .is_some_and(|state| state & 0x100 != 0)
            );
            if sensitive {
                record["value"] = json!("[redacted]");
                redacted += 1;
            } else if read_value && (lookup.is_some() || document.len() < 16000) {
                lookup_reads += 1;
                let mut text = String::new();
                let mut value_available = false;
                let text_pattern = element
                    .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                    .ok();
                if let Some(pattern) = text_pattern.as_ref()
                    && let Ok(range) = pattern.DocumentRange()
                {
                    if let Ok(value) = range.GetText(2048) {
                        text = value.to_string();
                        value_available = true;
                    }
                }
                if lookup.is_none()
                    && selected_text.len() < 16000
                    && let Some(pattern) = text_pattern.as_ref()
                    && let Ok(ranges) = pattern.GetSelection()
                    && let Ok(count) = ranges.Length()
                {
                    let mut selected = String::new();
                    for i in 0..count.clamp(0, 4) {
                        if let Ok(range) = ranges.GetElement(i)
                            && let Ok(value) = range.GetText(512)
                        {
                            let value =
                                limit(value.to_string(), (16000 - selected_text.len()).min(512));
                            selected.push_str(&value);
                            selected_text.push_str(&value);
                        }
                    }
                    if !selected.is_empty() {
                        record["selected_text"] = json!(selected);
                    }
                }
                if text.is_empty()
                    && let Ok(pattern) =
                        element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                {
                    if let Ok(value) = pattern.CurrentValue() {
                        text = limit(value.to_string(), 2048);
                        value_available = true;
                    }
                }
                if matches!(control, 50003 | 50008)
                    && let Some(label) =
                        crate::choices::selected_label(automation, &walker, &element)
                {
                    record["selected_option"] = json!(label);
                    if text.is_empty() {
                        text = label;
                        value_available = true;
                    }
                }
                if value_available || !text.is_empty() {
                    if lookup.is_none() {
                        let cap = (16000 - document.len()).min(2048);
                        if text.chars().count() > cap {
                            record["value_truncated"] = json!(true);
                        }
                        text = limit(text, cap);
                    }
                    record["value"] = json!(text);
                    if lookup.is_none() && !text.is_empty() {
                        document.push_str(&text);
                        document.push('\n');
                    }
                }
            }
            lines.push(format!("{}[{}] {}", "  ".repeat(depth), index, name));
            if focus {
                focused = Some(record.clone());
            }
            if !sensitive
                && record["runtime_id"]
                    .as_array()
                    .is_some_and(|id| !id.is_empty())
                && let Some(registry) = registry.as_mut()
            {
                registry.entries.insert(index as u64, element.clone());
                if data["form_lookup"] == true && lookup.is_some() && record["offscreen"] == false {
                    registry.wait_hints.push((
                        normalized_name,
                        control,
                        index as u64,
                        record["enabled"] == true,
                    ));
                }
            }
            elements.push(record);
            if sensitive {
                continue;
            }
            if depth >= 16 {
                truncated = true;
                continue;
            }
            if let Some(request) = child_cache.as_ref() {
                let next = element
                    .BuildUpdatedCache(request)
                    .and_then(|updated| updated.GetCachedChildren());
                match next {
                    Ok(children) => {
                        if let Ok(count) = children.Length() {
                            if count as usize > maximum {
                                truncated = true;
                            }
                            for i in (0..count.min(maximum as i32)).rev() {
                                match children.GetElement(i) {
                                    Ok(child) => stack.push((child, depth + 1, Some(index), true)),
                                    Err(_) => truncated = true,
                                }
                            }
                            continue;
                        }
                    }
                    // UIA returns S_OK and a null child list for a cached leaf.
                    Err(error) if error.code().0 == 0 => continue,
                    Err(_) => {}
                }
            }
            let mut children = Vec::new();
            let first = cache.as_ref().map_or_else(
                || walker.GetFirstChildElement(&element),
                |cache| {
                    walker
                        .GetFirstChildElementBuildCache(&element, cache)
                        .or_else(|_| walker.GetFirstChildElement(&element))
                },
            );
            if let Ok(mut child) = first {
                loop {
                    children.push(child.clone());
                    if children.len() > maximum {
                        truncated = true;
                        break;
                    }
                    let next = cache.as_ref().map_or_else(
                        || walker.GetNextSiblingElement(&child),
                        |cache| {
                            walker
                                .GetNextSiblingElementBuildCache(&child, cache)
                                .or_else(|_| walker.GetNextSiblingElement(&child))
                        },
                    );
                    match next {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
            for child in children.into_iter().rev() {
                stack.push((child, depth + 1, Some(index), cache.is_some()));
            }
        }
        if native::pid(h) as i32 != pid {
            return Err(Error::new(
                "WINDOW_CHANGED",
                "El proceso cambió durante la consulta de accesibilidad.",
            ));
        }
        context.hint_registry = None;
        if registry.is_some() {
            context.registry = registry;
        }
        context.lookup_reads = lookup.map(|_| lookup_reads);
        Ok(
            json!({"tree":lines.join("\n"),"elements":elements,"focused_element":focused,"document_text":document,"selected_text":selected_text,"truncated":truncated,"text_truncated":document.len()>=16000,"process_id":pid,"scope":"target-window-control-view-same-process","coordinate_space":"uia-screen-coordinates","redacted_subtrees":redacted,"nodes_examined":examined}),
        )
    }
}

/// Read only the visible menu items, without reading documents or invoking patterns.
fn menu_snapshot(data: &Value, automation: &IUIAutomation) -> Result<Value> {
    use windows::Win32::System::Variant::VARIANT;
    unsafe {
        let h = data["hwnd"]
            .as_i64()
            .ok_or_else(|| Error::new("INVALID_PARAMS", "Falta el HWND."))?
            as isize;
        native::validate_target(h)?;
        let pid = native::pid(h) as i32;
        let root = automation
            .ElementFromHandle(HWND(h as *mut _))
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo leer la ventana del menú."))?;
        let condition = automation
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(50011i32))
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo filtrar las opciones del menú."))?;
        let elements = root
            .FindAll(TreeScope_Descendants, &condition)
            .map_err(|_| Error::new("UIA_FAILED", "No se pudieron leer las opciones del menú."))?;
        let count = elements
            .Length()
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo contar el menú."))?;
        let mut items = Vec::new();
        for index in 0..count.min(500) {
            let Ok(element) = elements.GetElement(index) else {
                continue;
            };
            if element.CurrentProcessId().ok() != Some(pid)
                || !element
                    .CurrentIsOffscreen()
                    .is_ok_and(|offscreen| !offscreen.as_bool())
                || !element
                    .CurrentIsPassword()
                    .is_ok_and(|password| !password.as_bool())
            {
                continue;
            }
            let name = element
                .CurrentName()
                .map(|name| limit(name.to_string(), 512))
                .unwrap_or_default();
            let submenu = element
                .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
                .ok()
                .and_then(|pattern| pattern.CurrentExpandCollapseState().ok())
                .map(|state| state.0 != 3);
            items.push(json!({"name":name,"has_submenu":submenu,
                "enabled":element.CurrentIsEnabled().is_ok_and(|enabled| enabled.as_bool()),
                "highlighted":element.CurrentHasKeyboardFocus().is_ok_and(|focus| focus.as_bool())}));
        }
        if native::pid(h) as i32 != pid {
            return Err(Error::new(
                "WINDOW_CHANGED",
                "El proceso cambió durante la lectura del menú.",
            ));
        }
        Ok(
            json!({"source":"accessibility_visible","read_only":true,"complete":false,
            "visible_only":true,"truncated":count>500,"node_count":items.len(),"items":items}),
        )
    }
}

/// Semantic mutations run in the same killable worker boundary as UIA reads.
fn registered_element(
    registry: &Registry,
    data: &Value,
    root: &IUIAutomationElement,
    walker: &IUIAutomationTreeWalker,
    automation: &IUIAutomation,
    h: isize,
) -> Option<IUIAutomationElement> {
    // A COM proxy is merely a fast path to the previously observed element.
    // RuntimeId, PID, live ancestry and password status must still be proven.
    if data["observation_id"].as_str() != Some(registry.observation.as_str())
        || registry.window != h
        || registry.pid != native::pid(h) as i32
        || registry.created.elapsed().as_secs() >= 120
    {
        return None;
    }
    let expected = &data["element"];
    let candidate = registry.entries.get(&expected["index"].as_u64()?)?.clone();
    unsafe {
        if json!(runtime_id(&candidate)) != expected["runtime_id"] {
            return None;
        }
        let mut ancestor = candidate.clone();
        for _ in 0..=16 {
            if ancestor.CurrentProcessId().ok() != Some(registry.pid)
                || ancestor
                    .CurrentIsPassword()
                    .ok()
                    .is_none_or(|v| v.as_bool())
            {
                return None;
            }
            if automation
                .CompareElements(&ancestor, root)
                .is_ok_and(|v| v.as_bool())
            {
                return Some(candidate);
            }
            ancestor = walker.GetParentElement(&ancestor).ok()?;
        }
    }
    None
}

/// Consume the registry on every semantic action, even if the action fails. Only
/// consecutive writes of one form keep it, and only after a write that succeeded.
fn action(data: &Value, context: &mut Context) -> Result<Value> {
    let registry = context.registry.take();
    let result = act(data, context, registry.as_ref());
    context.hint_registry = None;
    if result.is_ok() {
        if data["retain_registry"] == true {
            context.registry = registry;
        } else if data["form_hint"] == true {
            // A selection invalidates action references. Keep the prior proxy
            // only as a read-only hint for a dependent control's readiness.
            context.hint_registry = registry;
        }
    }
    result
}

/// A retained proxy can tell us when a previously disabled field is likely
/// ready. It cannot authorize an action or confirm a condition: the caller
/// ALWAYS observes the current tree afterwards, even if this hint is positive.
fn form_wait_hint(data: &Value, context: &Context) -> Result<Value> {
    use std::time::Duration;
    let Some(registry) = context.registry.as_ref().or(context.hint_registry.as_ref()) else {
        return Ok(json!({"hint":"unavailable"}));
    };
    let expected = &data["condition"];
    let Some(name) = expected["name"].as_str() else {
        return Ok(json!({"hint":"unavailable"}));
    };
    let Some(enabled) = expected["enabled"].as_bool() else {
        return Ok(json!({"hint":"unavailable"}));
    };
    if expected.get("within").is_some()
        || data["hwnd"].as_i64() != Some(registry.window as i64)
        || native::pid(registry.window) as i32 != registry.pid
        || registry.created.elapsed().as_secs() >= 120
    {
        return Ok(json!({"hint":"unavailable"}));
    }
    let label = name.trim().to_lowercase();
    let kind = expected["control_type"].as_str().map(form_control_type_id);
    let matches: Vec<_> = registry
        .wait_hints
        .iter()
        .filter(|(candidate, control, _, _)| {
            *candidate == label && kind.is_none_or(|id| id == Some(*control))
        })
        .collect();
    let [(_, _, index, was_enabled)] = matches.as_slice() else {
        return Ok(json!({"hint":"unavailable"}));
    };
    if *was_enabled == enabled {
        return Ok(json!({"hint":"probe_now"}));
    }
    let Some(element) = registry.entries.get(index) else {
        return Ok(json!({"hint":"unavailable"}));
    };
    let budget = Duration::from_millis(data["budget_ms"].as_u64().unwrap_or(0).min(180));
    let started = Instant::now();
    unsafe {
        if element.CurrentProcessId().ok() != Some(registry.pid)
            || element.CurrentIsPassword().ok().is_none_or(|v| v.as_bool())
        {
            return Ok(json!({"hint":"unavailable"}));
        }
        loop {
            match element.CurrentIsEnabled() {
                Ok(value) if value.as_bool() == enabled => return Ok(json!({"hint":"ready"})),
                Err(_) => return Ok(json!({"hint":"unavailable"})),
                _ => {}
            }
            if started.elapsed() >= budget {
                return Ok(json!({"hint":"probe_now"}));
            }
            std::thread::sleep(
                Duration::from_millis(15).min(budget.saturating_sub(started.elapsed())),
            );
        }
    }
}

/// The element was rejected before any pattern was invoked, so resolving it
/// again cannot repeat an action.
fn not_started(code: &str, message: &str, mut context: Value) -> Error {
    context["action_started"] = json!(false);
    Error::new(code, message).context(context)
}

pub(crate) fn form_control_type_id(kind: &str) -> Option<i32> {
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
    TYPES
        .iter()
        .position(|t| t.eq_ignore_ascii_case(kind))
        .map(|i| 50000 + i as i32)
}

/// A retained form observation proves the identity of a control, but not that
/// its selector is still unique. Read only the properties needed for matching;
/// a provider failure forces a fresh observation before any write.
fn unique_form_selector(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    walker: &IUIAutomationTreeWalker,
    target: &IUIAutomationElement,
    selector: &Value,
    pid: i32,
) -> Option<bool> {
    let label = selector["name"].as_str()?.trim().to_lowercase();
    unsafe {
        let pinned;
        let (root, search) = if let Some(scope) = selector.get("within_ref") {
            // Resolve only by walking up from the live target. A replacement
            // with the same caption elsewhere must never receive the action.
            let path = selector["pinned_path"].as_array()?;
            let kind = form_control_type_id(scope["control_type"].as_str()?)?;
            let name = scope["name"].as_str()?.trim().to_lowercase();
            let mut node = target.clone();
            let mut anchor = None;
            let mut pos = 0;
            for depth in 0..=16 {
                if node.CurrentProcessId().ok()? != pid || node.CurrentIsPassword().ok()?.as_bool()
                {
                    return None;
                }
                let id = json!(runtime_id(&node)?);
                if depth > 0 && anchor.is_none() && path.first()? == &id {
                    if node.CurrentControlType().ok()?.0 != kind
                        || node.CurrentName().ok()?.to_string().trim().to_lowercase() != name
                        || !node.CurrentIsEnabled().ok()?.as_bool()
                        || node.CurrentIsOffscreen().ok()?.as_bool()
                    {
                        return None;
                    }
                    anchor = Some(node.clone());
                }
                if anchor.is_some() {
                    if path.get(pos)? != &id {
                        return None;
                    }
                    pos += 1;
                }
                if automation.CompareElements(&node, root).ok()?.as_bool() {
                    break;
                }
                if depth == 16 {
                    return None;
                }
                node = walker.GetParentElement(&node).ok()?;
            }
            if pos != path.len() {
                return None;
            }
            pinned = anchor?;
            (&pinned, TreeScope_Descendants)
        } else {
            (root, TreeScope_Subtree)
        };
        let view = automation.ControlViewCondition().ok()?;
        let typed = selector["control_type"].as_str().map(form_control_type_id);
        let (condition, typed_query) = match typed {
            Some(Some(kind)) => {
                let value = windows::Win32::System::Variant::VARIANT::from(kind);
                let type_condition = automation
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &value)
                    .ok()?;
                let process_condition = automation
                    .CreatePropertyCondition(
                        UIA_ProcessIdPropertyId,
                        &windows::Win32::System::Variant::VARIANT::from(pid),
                    )
                    .ok()?;
                let password_condition = automation
                    .CreatePropertyCondition(
                        UIA_IsPasswordPropertyId,
                        &windows::Win32::System::Variant::VARIANT::from(false),
                    )
                    .ok()?;
                let condition = automation
                    .CreateAndCondition(&type_condition, &process_condition)
                    .ok()?;
                (
                    automation
                        .CreateAndCondition(&condition, &password_condition)
                        .ok()?,
                    true,
                )
            }
            Some(None) => return None,
            None => (view.clone(), false),
        };
        // A typed search retrieves all controls of that type, avoiding expensive
        // string comparisons by the provider for every node. Compare the exact
        // normalized labels locally and validate only their actual matches.
        let cache = automation.CreateCacheRequest().ok()?;
        cache.AddProperty(UIA_NamePropertyId).ok()?;
        cache.AddProperty(UIA_IsControlElementPropertyId).ok()?;
        cache.AddProperty(UIA_ProcessIdPropertyId).ok()?;
        cache.AddProperty(UIA_IsPasswordPropertyId).ok()?;
        cache.SetTreeScope(TreeScope_Element).ok()?;
        cache
            .SetTreeFilter(&automation.RawViewCondition().ok()?)
            .ok()?;
        let candidates = if typed_query {
            root.FindAllBuildCache(search, &condition, &cache).ok()?
        } else {
            // For an untyped selector retain the bounded, normalized name search.
            let label_value = windows::Win32::System::Variant::VARIANT::from(
                windows::core::BSTR::from(selector["name"].as_str()?.trim()),
            );
            let name_condition = automation
                .CreatePropertyConditionEx(
                    UIA_NamePropertyId,
                    &label_value,
                    PropertyConditionFlags(
                        PropertyConditionFlags_IgnoreCase.0
                            | PropertyConditionFlags_MatchSubstring.0,
                    ),
                )
                .and_then(|filter| automation.CreateAndCondition(&view, &filter))
                .ok();
            name_condition
                .as_ref()
                .and_then(|filter| root.FindAllBuildCache(search, filter, &cache).ok())
                .or_else(|| root.FindAllBuildCache(search, &view, &cache).ok())?
        };
        let count = candidates.Length().ok()?;
        if !(0..=2000).contains(&count) {
            return None;
        }
        let mut found = false;
        for i in 0..count {
            let candidate = candidates.GetElement(i).ok()?;
            if !candidate.CachedIsControlElement().ok()?.as_bool()
                || candidate.CachedProcessId().ok()? != pid
                || candidate.CachedIsPassword().ok()?.as_bool()
                || candidate
                    .CachedName()
                    .ok()?
                    .to_string()
                    .trim()
                    .to_lowercase()
                    != label
            {
                continue;
            }
            if candidate.CurrentProcessId().ok()? != pid
                || candidate.CurrentIsPassword().ok()?.as_bool()
                || candidate.CurrentIsOffscreen().ok()?.as_bool()
            {
                continue;
            }
            if let Some(enabled) = selector["enabled"].as_bool() {
                if candidate.CurrentIsEnabled().ok()?.as_bool() != enabled {
                    continue;
                }
            }
            if let Some(scope) = selector.get("within") {
                let within = scope["name"].as_str()?.trim().to_lowercase();
                let scope_type = scope["control_type"].as_str().map(form_control_type_id);
                let mut parent = candidate.clone();
                let mut inside = false;
                for _ in 0..16 {
                    if automation.CompareElements(&parent, root).ok()?.as_bool() {
                        break;
                    }
                    parent = walker.GetParentElement(&parent).ok()?;
                    if parent.CurrentProcessId().ok()? != pid {
                        break;
                    }
                    if !parent.CurrentIsPassword().ok()?.as_bool()
                        && parent.CurrentName().ok()?.to_string().trim().to_lowercase() == within
                        && match scope_type {
                            None => true,
                            Some(Some(kind)) => parent.CurrentControlType().ok()?.0 == kind,
                            Some(None) => false,
                        }
                    {
                        inside = true;
                        break;
                    }
                }
                if !inside {
                    continue;
                }
            }
            if found
                || !automation
                    .CompareElements(&candidate, target)
                    .ok()?
                    .as_bool()
            {
                return Some(false);
            }
            found = true;
        }
        Some(found)
    }
}

fn act(data: &Value, context: &mut Context, registry: Option<&Registry>) -> Result<Value> {
    use std::time::{Duration, Instant};
    use windows::core::BSTR;
    unsafe {
        let h = data["hwnd"]
            .as_i64()
            .ok_or_else(|| Error::new("INVALID_PARAMS", "Falta el HWND."))?
            as isize;
        native::validate_target(h)?;
        let validate = || -> Result<()> {
            if native::identity(&native::describe(h)?)? != data["identity"].as_str().unwrap_or("") {
                return Err(Error::new(
                    "WINDOW_CHANGED",
                    "Cambió la identidad del proceso.",
                ));
            }
            if !crate::windowing::focus_matches(h, data["allow_owned_popups"] == true) {
                // Always verified before a control is written, selected or invoked.
                return Err(not_started(
                    "FOCUS_CHANGED",
                    "El destino debe seguir en primer plano.",
                    json!({}),
                ));
            }
            Ok(())
        };
        validate()?;
        let expected = &data["element"];
        if expected["runtime_id"]
            .as_array()
            .is_none_or(|a| a.is_empty())
        {
            return Err(Error::new(
                "ELEMENT_IDENTITY_UNAVAILABLE",
                "Renueva la observación de accesibilidad.",
            ));
        }
        let a = &context.automation;
        let root = a
            .ElementFromHandle(HWND(h as *mut _))
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo leer el destino."))?;
        let walker = a
            .ControlViewWalker()
            .map_err(|_| Error::new("UIA_FAILED", "No se pudo recorrer el árbol del destino."))?;
        let deadline = Instant::now() + Duration::from_secs(7);
        // On a missing or unverifiable entry perform the original bounded live
        // search, before sending any input.
        let cached =
            registry.and_then(|registry| registered_element(registry, data, &root, &walker, a, h));
        let mut stack = vec![(root.clone(), 0usize)];
        if let Some(element) = cached {
            context.registry_hit = true;
            stack.push((element, 16usize));
        }
        let mut count = 0;
        while let Some((element, depth)) = stack.pop() {
            count += 1;
            if count > 2000 || Instant::now() >= deadline {
                return Err(not_started(
                    "ELEMENT_CHANGED",
                    "Se agotó el límite de búsqueda del elemento.",
                    json!({}),
                ));
            }
            if element.CurrentProcessId().ok() != Some(native::pid(h) as i32) {
                continue;
            }
            let ids = runtime_id(&element);
            if json!(ids) == expected["runtime_id"] {
                let r = element.CurrentBoundingRectangle().map_err(|_| {
                    not_started("ELEMENT_CHANGED", "Falta la geometría.", json!({}))
                })?;
                let bounds =
                    json!({"x":r.left,"y":r.top,"width":r.right-r.left,"height":r.bottom-r.top});
                if bounds != expected["bounds"] && data["refresh_expired"] != true
                    || !element
                        .CurrentIsEnabled()
                        .map(|v| v.as_bool())
                        .unwrap_or(false)
                    || element
                        .CurrentIsOffscreen()
                        .map(|v| v.as_bool())
                        .unwrap_or(true)
                {
                    return Err(not_started(
                        "ELEMENT_CHANGED",
                        "Cambió la geometría o la disponibilidad del elemento.",
                        json!({}),
                    ));
                }
                let safe_name = if element.CurrentIsPassword().map(|v| v.as_bool()) == Ok(false) {
                    element
                        .CurrentName()
                        .map(|v| v.to_string())
                        .unwrap_or_default()
                } else {
                    "[redacted]".into()
                };
                if safe_name != expected["name"].as_str().unwrap_or("")
                    || element.CurrentControlType().map(|v| v.0).unwrap_or(0)
                        != expected["control_type_id"].as_i64().unwrap_or(0) as i32
                {
                    return Err(not_started(
                        "SNAPSHOT_STALE",
                        "Otro elemento reutilizó el RuntimeId.",
                        json!({"current_element":{"name":safe_name,"control_type_id":element.CurrentControlType().map(|v|v.0).unwrap_or(0)}}),
                    ));
                }
                let mut used = "invoke";
                validate()?;
                if Instant::now() >= deadline {
                    return Err(Error::new(
                        "UIA_TIMEOUT",
                        "La acción caducó antes de aplicarse.",
                    ));
                }
                match data["operation"].as_str() {
                    Some("task_switcher") => {
                        use windows::Win32::UI::Input::KeyboardAndMouse::{
                            GetLastInputInfo, LASTINPUTINFO,
                        };
                        let validate_input = || -> Result<()> {
                            validate()?;
                            let mut last = LASTINPUTINFO {
                                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                                dwTime: 0,
                            };
                            // A null stamp means that the parent's observer guards
                            // the request: it ignores the mouse and ends this host on
                            // a key.
                            if !data["input_stamp"].is_null()
                                && (!GetLastInputInfo(&mut last).as_bool()
                                    || data["input_stamp"] != last.dwTime)
                            {
                                return Err(Error::new(
                                    "INPUT_BUSY",
                                    "Cambió la entrada durante la selección.",
                                ));
                            }
                            if native::GetAsyncKeyState(27) < 0 {
                                return Err(Error::new("CANCELLED", "Se canceló la selección."));
                            }
                            if Instant::now() >= deadline {
                                return Err(Error::new(
                                    "UIA_TIMEOUT",
                                    "Caducó la selección de la tarjeta.",
                                ));
                            }
                            Ok(())
                        };
                        if let Ok(pattern) = element
                            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        {
                            validate_input()?;
                            pattern.Invoke().map_err(|_| {
                                Error::new(
                                    "UIA_ACTION_FAILED",
                                    "Windows rechazó la invocación de la tarjeta.",
                                )
                                .context(json!({"selection_method":"uia_invoke"}))
                            })?;
                            used = "uia_invoke";
                        } else if element
                            .CurrentIsKeyboardFocusable()
                            .is_ok_and(|v| v.as_bool())
                        {
                            validate_input()?;
                            element.SetFocus().map_err(|_| {
                                Error::new("UIA_ACTION_FAILED", "No se pudo enfocar la tarjeta.")
                            })?;
                            let focus_deadline = Instant::now() + Duration::from_millis(250);
                            loop {
                                if !crate::windowing::focus_matches(h, false) {
                                    return Ok(json!({"performed":true,"method":"uia_focus"}));
                                }
                                validate_input()?;
                                let focused = a.GetFocusedElement().ok();
                                if focused.as_ref().and_then(|item| runtime_id(item)).as_ref()
                                    == ids.as_ref()
                                {
                                    break;
                                }
                                if Instant::now() >= focus_deadline {
                                    return Err(Error::new(
                                        "FOCUS_CHANGED",
                                        "Windows no confirmó el foco en la tarjeta.",
                                    )
                                    .context(json!({"selection_method":"uia_focus_enter"})));
                                }
                                std::thread::sleep(Duration::from_millis(15));
                            }
                            validate_input()?;
                            crate::input::task_switcher_input(
                                h,
                                crate::input::TaskSwitcherAction::ConfirmFocusedCard,
                            )?;
                            used = "uia_focus_enter";
                        } else {
                            return Err(Error::new(
                                "PATTERN_UNSUPPORTED",
                                "La tarjeta carece de activación por accesibilidad.",
                            ));
                        }
                    }
                    Some("set_value") => {
                        used = "set_value";
                        if element.CurrentIsPassword().map(|v| v.as_bool()) != Ok(false) {
                            return Err(Error::new(
                                "PASSWORD_EXCLUDED",
                                "El estado de contraseña impide operar el elemento.",
                            ));
                        }
                        let value = data["value"]
                            .as_str()
                            .filter(|v| v.chars().count() <= 4096)
                            .ok_or_else(|| {
                                Error::new(
                                    "INVALID_PARAMS",
                                    "value must be at most 4096 characters.",
                                )
                            })?;
                        let pattern = element
                            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                            .map_err(|_| {
                                Error::new(
                                    "PATTERN_UNSUPPORTED",
                                    "El elemento carece de ValuePattern.",
                                )
                            })?;
                        if pattern
                            .CurrentIsReadOnly()
                            .map(|v| v.as_bool())
                            .unwrap_or(true)
                        {
                            return Err(Error::new(
                                "READ_ONLY",
                                "El valor del elemento es de sólo lectura.",
                            ));
                        }
                        if let Some(selector) = data.get("form_selector").filter(|v| v.is_object())
                        {
                            if unique_form_selector(
                                a,
                                &root,
                                &walker,
                                &element,
                                selector,
                                native::pid(h) as i32,
                            ) != Some(true)
                            {
                                return Err(not_started(
                                    "ELEMENT_CHANGED",
                                    "El campo del formulario cambió o dejó de ser único.",
                                    json!({}),
                                ));
                            }
                        }
                        validate()?;
                        if Instant::now() >= deadline {
                            return Err(Error::new(
                                "UIA_TIMEOUT",
                                "La acción caducó antes de aplicarse.",
                            ));
                        }
                        pattern.SetValue(&BSTR::from(value)).map_err(|_| {
                            Error::new(
                                "UIA_ACTION_FAILED",
                                "SetValue failed; inspect state before retry.",
                            )
                        })?;
                    }
                    Some("select_option") => {
                        let label = data["option"]
                            .as_str()
                            .filter(|v| !v.trim().is_empty() && v.chars().count() <= 512)
                            .ok_or_else(|| {
                                Error::new("INVALID_PARAMS", "option requiere una etiqueta exacta.")
                            })?;
                        let guarded = || {
                            // The selection may already have expanded or scrolled a list.
                            // Do not advertise that replay is safe after entering it.
                            if let Some(selector) = data
                                .get("form_selector")
                                .filter(|s| s["within_ref"].is_object())
                                && unique_form_selector(
                                    a,
                                    &root,
                                    &walker,
                                    &element,
                                    selector,
                                    native::pid(h) as i32,
                                ) != Some(true)
                            {
                                return Err(Error::new(
                                    "FORM_SCOPE_CHANGED",
                                    "Cambió la lista o su contenedor.",
                                ));
                            }
                            validate().map_err(|error| {
                                let mut value = error.value();
                                if let Some(context) = value["context"].as_object_mut() {
                                    context.remove("action_started");
                                }
                                Error::from_value(&value)
                            })?;
                            if Instant::now() >= deadline {
                                return Err(Error::new(
                                    "UIA_TIMEOUT",
                                    "La selección caducó antes de aplicarse.",
                                ));
                            }
                            Ok(())
                        };
                        return crate::choices::select(&a, &walker, &element, label, guarded);
                    }
                    Some("invoke")
                        if expected["has_submenu"] == true
                            || expected["control_type_id"] == 50003 =>
                    {
                        let pattern = element
                            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                                UIA_ExpandCollapsePatternId,
                            )
                            .map_err(|_| {
                                Error::new(
                                    "PATTERN_UNSUPPORTED",
                                    "El elemento carece de ExpandCollapsePattern.",
                                )
                            })?;
                        validate()?;
                        pattern.Expand().map_err(|_| {
                            Error::new("UIA_ACTION_FAILED", "No se pudo abrir el control.")
                        })?;
                        used = "expand";
                    }
                    Some("invoke") => {
                        let pattern = element
                            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                            .map_err(|_| {
                                Error::new(
                                    "PATTERN_UNSUPPORTED",
                                    "El elemento carece de InvokePattern.",
                                )
                            })?;
                        validate()?;
                        if Instant::now() >= deadline {
                            return Err(Error::new(
                                "UIA_TIMEOUT",
                                "La acción caducó antes de aplicarse.",
                            ));
                        }
                        pattern.Invoke().map_err(|_| {
                            Error::new(
                                "UIA_ACTION_FAILED",
                                "Falló la invocación. Observa el estado antes de reintentar.",
                            )
                        })?;
                    }
                    _ => {
                        return Err(Error::new(
                            "INVALID_PARAMS",
                            "Acción semántica desconocida.",
                        ));
                    }
                }
                return Ok(json!({"performed":true,"method":used}));
            }
            if depth < 16
                && let Ok(mut child) = walker.GetFirstChildElement(&element)
            {
                let mut siblings = 0;
                loop {
                    stack.push((child.clone(), depth + 1));
                    siblings += 1;
                    if siblings >= 500 {
                        break;
                    }
                    match walker.GetNextSiblingElement(&child) {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
        }
        Err(not_started(
            if data["refresh_expired"] == true {
                "SNAPSHOT_STALE"
            } else {
                "ELEMENT_CHANGED"
            },
            "El elemento dejó de existir. Toma una observación nueva.",
            json!({}),
        ))
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;
    #[test]
    fn live_path_never_reads_an_implicit_cache_and_cache_failure_falls_back() {
        assert_eq!(
            property(false, || panic!("cache disabled"), || Ok(42)).unwrap(),
            42
        );
        assert_eq!(
            property(true, || Ok(7), || panic!("unnecessary live query")).unwrap(),
            7
        );
        assert_eq!(
            property(
                true,
                || Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    -2147467259
                ))),
                || Ok(42)
            )
            .unwrap(),
            42
        );
    }
}
