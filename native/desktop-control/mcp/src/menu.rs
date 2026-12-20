//! Read native menu metadata without opening a menu or dispatching a command.
use crate::errors::fail;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GetMenu, GetMenuBarInfo, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUBARINFO,
            MENUITEMINFOW, MFS_DISABLED, MFT_SEPARATOR, MIIM_FTYPE, MIIM_STATE, MIIM_STRING,
            MIIM_SUBMENU, OBJID_CLIENT,
        },
    },
    core::PWSTR,
};

struct Row {
    name: String,
    position: u32,
    occurrence: usize,
    enabled: bool,
    submenu: HMENU,
}

fn normalized(name: &str) -> String {
    name.replace('&', "").trim().to_lowercase()
}

fn rows(menu: HMENU) -> (Vec<Row>, bool) {
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    let mut complete = (0..=5000).contains(&count);
    let mut rows = Vec::new();
    let mut occurrences = HashMap::new();
    for position in 0..count.clamp(0, 5000) as u32 {
        let mut text = [0u16; 1024];
        let mut item = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_STRING | MIIM_SUBMENU,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            cch: 1023,
            ..Default::default()
        };
        if unsafe { GetMenuItemInfoW(menu, position, true, &mut item) }.is_err() {
            complete = false;
            continue;
        }
        if item.fType.contains(MFT_SEPARATOR) {
            continue;
        }
        let label = String::from_utf16_lossy(
            &text[..text.iter().position(|c| *c == 0).unwrap_or(text.len())],
        );
        let name = label.split('\t').next().unwrap_or("").replace('&', "");
        complete &= !name.trim().is_empty() && item.cch < 1023;
        let occurrence = occurrences.entry(normalized(&name)).or_insert(0usize);
        *occurrence += 1;
        rows.push(Row {
            name,
            position,
            occurrence: *occurrence,
            enabled: item.fState.0 & MFS_DISABLED.0 == 0,
            submenu: item.hSubMenu,
        });
    }
    complete &= unsafe { GetMenuItemCount(Some(menu)) } == count;
    (rows, complete)
}

fn choose(items: &[Row], segment: &Value) -> Result<usize> {
    let name = segment
        .as_str()
        .or_else(|| segment["name"].as_str())
        .unwrap_or("");
    let occurrence = segment["occurrence"].as_u64();
    let matches: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            normalized(&row.name) == normalized(name)
                && occurrence.is_none_or(|number| row.occurrence as u64 == number)
        })
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        _ => Err(fail(
            if matches.is_empty() {
                "MENU_ITEM_NOT_FOUND"
            } else {
                "MENU_ITEM_AMBIGUOUS"
            },
            "La ruta necesita una etiqueta exacta y su occurrence cuando está duplicada.",
            json!({"requested":segment,"candidates":items.iter().map(|row|
                json!({"name":row.name,"occurrence":row.occurrence,"position":row.position})
            ).collect::<Vec<_>>()}),
        )),
    }
}

struct Reader {
    remaining: usize,
    count: usize,
    complete: bool,
    truncated: bool,
    visited: HashSet<usize>,
}

impl Reader {
    fn level(&mut self, menu: HMENU, depth: u64) -> Vec<Value> {
        if !self.visited.insert(menu.0 as usize) {
            self.complete = false;
            return Vec::new();
        }
        let (items, complete) = rows(menu);
        self.complete &= complete && !items.is_empty();
        let mut output = Vec::new();
        for row in items {
            if self.remaining == 0 {
                self.truncated = true;
                self.complete = false;
                break;
            }
            self.remaining -= 1;
            self.count += 1;
            let mut node = json!({"name":row.name,"position":row.position,
                "occurrence":row.occurrence,"has_submenu":!row.submenu.0.is_null()});
            if !row.enabled {
                node["enabled"] = json!(false);
            }
            if !row.submenu.0.is_null() {
                if depth > 1 && self.remaining > 0 {
                    let children = self.level(row.submenu, depth - 1);
                    if children.is_empty() {
                        node["children_pending"] = json!(true);
                    } else {
                        node["children"] = json!(children);
                    }
                } else {
                    self.truncated = true;
                    self.complete = false;
                    node["children_pending"] = json!(true);
                }
            }
            output.push(node);
        }
        self.visited.remove(&(menu.0 as usize));
        output
    }
}

pub fn inspect(id: u64, options: &Value) -> Result<Option<Value>> {
    let hwnd = HWND(id as usize as *mut _);
    let mut menu = unsafe { GetMenu(hwnd) };
    if menu.0.is_null() {
        let mut bar = MENUBARINFO {
            cbSize: std::mem::size_of::<MENUBARINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMenuBarInfo(hwnd, OBJID_CLIENT, 0, &mut bar) }.is_ok() {
            menu = bar.hMenu;
        }
    }
    if menu.0.is_null() || unsafe { GetMenuItemCount(Some(menu)) } <= 0 {
        return Ok(None);
    }
    for segment in options["path"].as_array().into_iter().flatten() {
        let (items, complete) = rows(menu);
        if !complete {
            return Err(fail(
                "MENU_SEARCH_INCOMPLETE",
                "El menú nativo no expone todas sus etiquetas.",
                json!({"path":options["path"]}),
            ));
        }
        let row = &items[choose(&items, segment)?];
        if row.submenu.0.is_null() {
            return Err(fail(
                "MENU_STATE_UNVERIFIED",
                "La ruta termina en una opción sin submenú.",
                json!({"requested":segment}),
            ));
        }
        menu = row.submenu;
    }
    let mut reader = Reader {
        remaining: options["max_items"].as_u64().unwrap_or(500) as usize,
        count: 0,
        complete: true,
        truncated: false,
        visited: HashSet::new(),
    };
    let items = reader.level(menu, options["max_depth"].as_u64().unwrap_or(4));
    Ok(Some(
        json!({"source":"win32","read_only":true,"path":options.get("path").cloned().unwrap_or(json!([])),
        "complete":reader.complete,"truncated":reader.truncated,"node_count":reader.count,"items":items}),
    ))
}

/// A compact wire representation of the same menu nodes. Quoted labels retain
/// whitespace, tabs and punctuation; unknown metadata stays unknown.
pub fn outline(menu: &mut Value) {
    fn write_level(items: &[Value], depth: usize, output: &mut String) {
        use std::fmt::Write;
        for item in items {
            let position = item["position"]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "-".into());
            let occurrence = item["occurrence"]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "-".into());
            let submenu = match item["has_submenu"].as_bool() {
                Some(true) => "+",
                Some(false) => "",
                None => "~",
            };
            let disabled = if item["enabled"] == false { "!" } else { "" };
            let pending = if item["children_pending"] == true {
                "?"
            } else {
                ""
            };
            let highlighted = if item["highlighted"] == true { "*" } else { "" };
            let _ = writeln!(
                output,
                "{}{position}/{occurrence} {} {submenu}{disabled}{pending}{highlighted}",
                "  ".repeat(depth),
                item["name"]
            );
            if let Some(children) = item["children"].as_array() {
                write_level(children, depth + 1, output);
            }
        }
    }
    let Some(items) = menu.as_object_mut().and_then(|m| m.remove("items")) else {
        return;
    };
    let mut output = String::new();
    write_level(
        items.as_array().map_or(&[][..], Vec::as_slice),
        0,
        &mut output,
    );
    menu["format"] = json!("outline");
    menu["outline"] = json!(output.trim_end());
    menu["legend"] = json!(
        "posición desde 0/ocurrencia desde 1; sangría=nivel; +=submenú; !=deshabilitado; ?=hijos pendientes; *=resaltado; ~=submenú desconocido; -=dato desconocido"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_names_require_an_occurrence() {
        let items: Vec<_> = (1..=2)
            .map(|occurrence| Row {
                name: "Reto90".into(),
                position: occurrence as u32 + 2,
                occurrence,
                enabled: true,
                submenu: HMENU::default(),
            })
            .collect();
        assert!(choose(&items, &json!("Reto90")).is_err());
        assert_eq!(
            choose(&items, &json!({"name":"Reto90","occurrence":2})).unwrap(),
            1
        );
    }

    #[test]
    fn outline_preserves_native_menu_metadata() {
        let mut menu = json!({"complete":false,"truncated":true,"node_count":3,"items":[
            {"name":"Reto90","position":1,"occurrence":1,"has_submenu":true,"children":[
                {"name":"Opción \"A\"","position":4,"occurrence":1,"has_submenu":false,"enabled":false}]},
            {"name":"Reto90","position":2,"occurrence":2,"has_submenu":true,"children_pending":true}
        ]});
        outline(&mut menu);
        assert_eq!(menu["node_count"], 3);
        assert_eq!(menu["complete"], false);
        assert!(menu.get("items").is_none());
        let lines = menu["outline"].as_str().unwrap();
        assert!(lines.contains("1/1 \"Reto90\" +"));
        assert!(lines.contains("  4/1 \"Opción \\\"A\\\"\" !"));
        assert!(lines.contains("2/2 \"Reto90\" +?"));
    }
}
