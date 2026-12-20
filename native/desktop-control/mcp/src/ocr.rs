//! Local OCR for a captured window. Coordinates are in the original image.
use crate::errors::fail;
use anyhow::Result;
use base64::Engine;
use image::{GrayImage, Luma, imageops};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_PIXELS: u64 = 20_000_000;

fn engine() -> Result<(PathBuf, PathBuf)> {
    let root = std::env::current_exe()?.with_file_name("ocr");
    let binary = root.join("tesseract.exe");
    let data = root.join("tessdata");
    if !binary.is_file()
        || ["spa", "eng"]
            .iter()
            .any(|l| !data.join(format!("{l}.traineddata")).is_file())
    {
        return Err(fail(
            "OCR_UNAVAILABLE",
            "Extrae o instala el paquete completo de OmniDesktop Control.",
            json!({}),
        ));
    }
    Ok((binary, data))
}

fn run(args: &[&str], png: Vec<u8>) -> Result<String> {
    desktop_engine::operation::check()?;
    let _span = desktop_engine::operation::span("ocr.process");
    let (binary, data) = engine()?;
    let mut child = Command::new(&binary)
        .current_dir(binary.parent().unwrap())
        .args(args)
        .arg("--tessdata-dir")
        .arg(data)
        .env("OMP_THREAD_LIMIT", "1")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            fail(
                "OCR_UNAVAILABLE",
                "No se pudo iniciar Tesseract.",
                json!({}),
            )
        })?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let writer = thread::spawn(move || input.write_all(&png));
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        output.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Err(error) = desktop_engine::operation::check() {
            let _ = child.kill();
            let _ = child.wait();
            break Err(error.into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(if let Err(error) = other {
                    error.into()
                } else {
                    fail(
                        "OCR_TIMEOUT",
                        "El OCR superó cinco segundos. Prueba con una región más pequeña.",
                        json!({}),
                    )
                });
            }
        }
    };
    let written = writer
        .join()
        .map_err(|_| anyhow::anyhow!("Falló la entrada del OCR."))?;
    let bytes = reader
        .join()
        .map_err(|_| anyhow::anyhow!("Falló la salida del OCR."))??;
    if !status?.success() || written.is_err() || bytes.len() > 1024 * 1024 {
        return Err(fail(
            "OCR_FAILED",
            "Tesseract no pudo leer la captura dentro del límite de salida.",
            json!({}),
        ));
    }
    Ok(String::from_utf8(bytes)?)
}

pub fn status() -> Value {
    match run(&["--list-langs"], Vec::new()) {
        Ok(out)
            if out.lines().any(|s| s.trim() == "spa") && out.lines().any(|s| s.trim() == "eng") =>
        {
            json!({"ready":true,"engine":"tesseract","languages":["es","en"]})
        }
        _ => json!({"ready":false,"engine":"tesseract","languages":[]}),
    }
}

pub fn normalize(text: &str) -> String {
    text.trim_matches(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '|'))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn from_accessibility(state: &Value, options: &Value) -> Option<Value> {
    if options.get("region").is_some() {
        return None;
    }
    let query = normalize(options["query"].as_str()?);
    if query.is_empty() {
        return None;
    }
    let mut candidates: Vec<_> = state["accessibility"]["elements"].as_array()?.iter().filter_map(|item| {
        let name = item["name"].as_str()?;
        (item["is_password"] == false && item["offscreen"] != true && item["enabled"] != false
            && normalize(name) == query).then(|| json!({"text":name,"element_index":item["index"],"control_type":crate::observation::control_type(item["control_type_id"].as_i64().unwrap_or(0))}))
    }).take(101).collect();
    let truncated = candidates.len() > 100 || state["accessibility"]["truncated"] == true;
    candidates.truncate(100);
    (!candidates.is_empty()).then(|| {
        json!({"source":"accessibility","snapshot_id":state["snapshot_id"],
        "ambiguous":candidates.len()>1,"truncated":truncated,"candidates":candidates})
    })
}

fn mask_passwords(image: &mut GrayImage, state: &Value, shot: &Value) {
    let n = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0);
    let width = i64::from(image.width());
    let height = i64::from(image.height());
    let sx = n(shot, "physicalWidth").max(1);
    let sy = n(shot, "physicalHeight").max(1);
    for element in state["accessibility"]["elements"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if element["is_password"] != true {
            continue;
        }
        let b = &element["bounds"];
        let x = n(b, "x") - n(shot, "originX");
        let y = n(b, "y") - n(shot, "originY");
        let left = (x * width / sx - 2).clamp(0, width);
        let top = (y * height / sy - 2).clamp(0, height);
        let right = ((x + n(b, "width")) * width / sx + 2).clamp(0, width);
        let bottom = ((y + n(b, "height")) * height / sy + 2).clamp(0, height);
        for row in top..bottom {
            for col in left..right {
                image.put_pixel(col as u32, row as u32, Luma([255]));
            }
        }
    }
}

struct Word {
    text: String,
    bounds: [u32; 4],
    confidence: f64,
}

fn fold(text: &str) -> String {
    normalize(text)
        .chars()
        .filter_map(|c| {
            Some(match c {
                'á' => 'a',
                'é' => 'e',
                'í' => 'i',
                'ó' => 'o',
                'ú' | 'ü' => 'u',
                '\u{0300}'..='\u{036f}' => return None,
                _ => c,
            })
        })
        .collect()
}

fn edit_distance(expected: &[char], actual: &str) -> usize {
    let mut row: Vec<_> = (0..=expected.len()).collect();
    for (index, c) in actual.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = index + 1;
        for (column, target) in expected.iter().enumerate() {
            let above = row[column + 1];
            row[column + 1] = (diagonal + usize::from(c != *target))
                .min(row[column] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[expected.len()]
}

fn match_score(query: &str, text: &str) -> Option<f64> {
    let text = fold(text);
    let plain = query.replace('ñ', "n");
    if text.replace('ñ', "n") == plain {
        return Some(1.0);
    }
    let expected: Vec<_> = plain.chars().collect();
    let mut distance = edit_distance(&expected, &text.replace('ñ', "n"));
    if query.contains('ñ') {
        for confusion in ["fi", "ni"] {
            if query.replace('ñ', confusion) == text {
                distance = distance.min(1);
            }
        }
    }
    let budget = match expected.len() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    };
    (distance <= budget).then(|| 1.0 - distance as f64 / expected.len() as f64)
}

fn bounds_json([left, top, right, bottom]: [u32; 4], offset: [u32; 2], scale: u32) -> Value {
    json!({"x":offset[0]+left/scale,"y":offset[1]+top/scale,
        "width":right.div_ceil(scale)-left/scale,"height":bottom.div_ceil(scale)-top/scale})
}

struct Reading {
    candidates: Vec<Value>,
    omitted_words: usize,
    truncated: bool,
}
const VERIFICATION_CONFIDENCE: f64 = 85.0;

fn parse(
    tsv: &str,
    query: Option<&str>,
    offset: [u32; 2],
    scale: u32,
    min_confidence: f64,
) -> Reading {
    let mut lines = BTreeMap::<[u32; 3], Vec<Word>>::new();
    for row in tsv.lines() {
        let fields: Vec<_> = row.splitn(12, '\t').collect();
        if fields.len() != 12 || fields[0] != "5" || fields[11].trim().is_empty() {
            continue;
        }
        let [
            Ok(block),
            Ok(paragraph),
            Ok(line),
            Ok(x),
            Ok(y),
            Ok(w),
            Ok(h),
        ] = [2, 3, 4, 6, 7, 8, 9].map(|index| fields[index].parse::<u32>())
        else {
            continue;
        };
        let Ok(confidence) = fields[10].parse::<f64>() else {
            continue;
        };
        if !confidence.is_finite() || !(0.0..=100.0).contains(&confidence) || w == 0 || h == 0 {
            continue;
        }
        lines
            .entry([block, paragraph, line])
            .or_default()
            .push(Word {
                text: fields[11].trim().to_owned(),
                bounds: [x, y, x.saturating_add(w), y.saturating_add(h)],
                confidence,
            });
    }
    let query = query.map(fold).filter(|q| !q.is_empty());
    let mut candidates = Vec::new();
    let mut omitted_words = 0;
    for line in lines.values() {
        let omitted = if query.is_none() {
            line.iter()
                .filter(|word| word.confidence < min_confidence)
                .count()
        } else {
            0
        };
        omitted_words += omitted;
        let spans = match &query {
            Some(query) => line
                .windows(query.split_whitespace().count())
                .collect::<Vec<_>>(),
            None => line
                .split(|word| word.confidence < min_confidence)
                .collect(),
        };
        for words in spans.into_iter().filter(|words| !words.is_empty()) {
            let min_word_confidence = words
                .iter()
                .map(|word| word.confidence)
                .fold(100.0, f64::min);
            if min_word_confidence < min_confidence {
                continue;
            }
            let text = words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let score = match &query {
                Some(query) => match match_score(query, &text) {
                    Some(score) => Some(score),
                    None => continue,
                },
                None => None,
            };
            let bounds = words.iter().fold(words[0].bounds, |[l, t, r, b], word| {
                let [x, y, right, bottom] = word.bounds;
                [l.min(x), t.min(y), r.max(right), b.max(bottom)]
            });
            let confidence = if query.is_some() {
                min_word_confidence
            } else {
                let mean =
                    words.iter().map(|word| word.confidence).sum::<f64>() / words.len() as f64;
                (mean * 100.0).round() / 100.0
            };
            let suspect_words = words
                .iter()
                .filter(|word| word.confidence < VERIFICATION_CONFIDENCE)
                .count();
            let words: Vec<_> = words.iter().map(|word| {
                let mut value = json!({
                    "text":word.text,"confidence":word.confidence,"bounds":bounds_json(word.bounds,offset,scale)
                });
                if word.confidence < VERIFICATION_CONFIDENCE {
                    value["low_confidence"] = json!(true);
                }
                value
            }).collect();
            let mut candidate = json!({"text":text,"confidence":confidence,"bounds":bounds_json(bounds,offset,scale),"words":words});
            if suspect_words > 0 {
                candidate["suspect_words"] = json!(suspect_words);
            }
            if let Some(score) = score {
                candidate["match_score"] = json!(score);
            }
            if query.is_none() && words.len() > 1 {
                candidate["min_word_confidence"] = json!(min_word_confidence);
            }
            if omitted > 0 {
                candidate["partial"] = json!(true);
            }
            candidates.push(candidate);
        }
    }
    if query.is_some() {
        candidates.sort_by(|a, b| {
            b["match_score"]
                .as_f64()
                .unwrap()
                .total_cmp(&a["match_score"].as_f64().unwrap())
                .then_with(|| {
                    b["confidence"]
                        .as_f64()
                        .unwrap()
                        .total_cmp(&a["confidence"].as_f64().unwrap())
                })
        });
    }
    let truncated = candidates.len() > 100;
    candidates.truncate(100);
    Reading {
        candidates,
        omitted_words,
        truncated,
    }
}

fn crop_rect(
    state: &Value,
    shot: &Value,
    options: &Value,
    width: u32,
    height: u32,
) -> Option<[u32; 4]> {
    let region = &options["region"];
    let gutter = options["ignore_left_px"].as_i64().unwrap_or(0);
    if region.is_null() {
        return (gutter == 0).then_some([0, 0, width, height]);
    }
    let [x, y, w, h] = ["x", "y", "width", "height"].map(|key| region[key].as_i64().unwrap_or(0));
    if gutter < 0 || w <= gutter || h <= 0 {
        return None;
    }
    let mut rect = [x, y, x + w, y + h];
    if options["region_space"] == "window" {
        for (index, (bound, origin, physical, pixels)) in [
            ("x", "originX", "physicalWidth", width),
            ("y", "originY", "physicalHeight", height),
        ]
        .into_iter()
        .enumerate()
        {
            let delta = state["window"]["bounds"][bound].as_i64()? - shot[origin].as_i64()?;
            let extent = shot[physical].as_i64()?.max(1);
            let start = (rect[index] + delta) * i64::from(pixels);
            let end = (rect[index + 2] + delta) * i64::from(pixels);
            rect[index] = start.div_euclid(extent);
            rect[index + 2] = -(-end).div_euclid(extent);
        }
    }
    let [original_left, top, right, bottom] = rect;
    let left = if gutter == 0 {
        original_left
    } else if options["region_space"] == "window" {
        let delta = state["window"]["bounds"]["x"].as_i64()? - shot["originX"].as_i64()?;
        let extent = shot["physicalWidth"].as_i64()?.max(1);
        let start = (x + delta + gutter) * i64::from(width);
        -(-start).div_euclid(extent)
    } else {
        x + gutter
    };
    (original_left >= 0
        && top >= 0
        && left < right
        && top < bottom
        && right <= i64::from(width)
        && bottom <= i64::from(height))
    .then(|| {
        [
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        ]
    })
}

pub fn recognize(state: &Value, options: &Value) -> Result<Value> {
    let shot = &state["screenshots"][0];
    let encoded = shot["url"]
        .as_str()
        .and_then(|s| s.strip_prefix("data:image/png;base64,"))
        .ok_or_else(|| {
            fail(
                "OCR_CAPTURE_REQUIRED",
                "El OCR requiere una captura reciente de la ventana.",
                json!({}),
            )
        })?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 4);
    reader.limits(limits);
    let mut image = reader.decode()?.into_luma8();
    mask_passwords(&mut image, state, shot);
    let [x, y, w, h] =
        crop_rect(state, shot, options, image.width(), image.height()).ok_or_else(|| {
            fail(
                "INVALID_PARAMS",
                "La región OCR debe quedar dentro de la captura. Si excluyes un margen izquierdo, indica una región más ancha que el margen.",
                json!({"width":image.width(),"height":image.height(),
                "region_space":options["region_space"].as_str().unwrap_or("image")}),
            )
        })?;
    let mut crop = imageops::crop_imm(&image, x, y, w, h).to_image();
    let dark = crop
        .as_raw()
        .iter()
        .step_by(23)
        .filter(|pixel| **pixel < 100)
        .count();
    if dark > crop.as_raw().len().div_ceil(23) / 2 {
        imageops::invert(&mut crop);
    }
    let language = options["language"].as_str().unwrap_or("es+en");
    let models = match language {
        "es" => "spa",
        "en" => "eng",
        _ => "spa+eng",
    };
    let query = options["query"]
        .as_str()
        .filter(|query| !query.trim().is_empty());
    let min_confidence = options["min_confidence"].as_f64().unwrap_or(60.0);
    let recognize = |pixels: GrayImage, scale| -> Result<Reading> {
        let mut png = std::io::Cursor::new(Vec::new());
        pixels.write_to(&mut png, image::ImageFormat::Png)?;
        let out = run(
            &[
                "stdin",
                "stdout",
                "-l",
                models,
                "--psm",
                "11",
                "-c",
                "tessedit_create_tsv=1",
            ],
            png.into_inner(),
        )?;
        Ok(parse(&out, query, [x, y], scale, min_confidence))
    };
    let scale = match w.max(h) {
        0..=512 => 3,
        513..=1024 => 2,
        _ => 1,
    };
    for factor in (2..=scale).rev() {
        let reading = recognize(
            imageops::resize(
                &crop,
                w * factor,
                h * factor,
                imageops::FilterType::CatmullRom,
            ),
            factor,
        )?;
        if !reading.candidates.is_empty() || query.is_none() {
            return Ok(ocr_result(
                shot,
                language,
                [x, y, w, h],
                reading,
                query.is_some(),
            ));
        }
    }
    Ok(ocr_result(
        shot,
        language,
        [x, y, w, h],
        recognize(crop, 1)?,
        query.is_some(),
    ))
}

fn ocr_result(
    shot: &Value,
    language: &str,
    [x, y, w, h]: [u32; 4],
    reading: Reading,
    searched: bool,
) -> Value {
    let mut result = json!({"source":"ocr","language":language,"screenshotId":shot["id"],"coordinate_space":"screenshot_pixels","region":{"x":x,"y":y,"width":w,"height":h},"requires_verification":true,
        "verification_confidence":VERIFICATION_CONFIDENCE,
        "truncated":reading.truncated,"candidates":reading.candidates});
    if searched {
        result["ambiguous"] = json!(
            result["candidates"]
                .as_array()
                .is_some_and(|rows| rows.len() > 1)
        );
    }
    if reading.omitted_words > 0 {
        result["omitted_words"] = json!(reading.omitted_words);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_handles_accents_confusions_and_word_bounds() {
        let tsv = "5\t1\t1\t1\t1\t1\t30\t60\t90\t30\t91\tdisefio\n\
                   5\t1\t1\t1\t1\t2\t150\t60\t90\t30\t94\tUtilerías\n\
                   5\t1\t1\t1\t2\t1\t40\t60\t90\t30\t41\tdiseño";
        let hits = parse(tsv, Some("diseño"), [5, 7], 3, 60.0).candidates;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["text"], "disefio");
        assert!(hits[0]["match_score"].as_f64().unwrap() > 0.8);
        assert_eq!(
            hits[0]["bounds"],
            json!({"x":15,"y":27,"width":30,"height":10})
        );
        let hits = parse(tsv, Some("Utilerias"), [5, 7], 3, 60.0).candidates;
        assert_eq!(hits[0]["match_score"], 1.0);
        assert_eq!(hits[0]["words"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn line_reading_reports_omitted_suffix_and_uses_mean_confidence() {
        let tsv = "5\t1\t1\t1\t1\t1\t10\t20\t36\t12\t95\tArchivo\n\
                   5\t1\t1\t1\t1\t2\t49\t20\t35\t12\t65\tdiseño\n\
                   5\t1\t1\t1\t1\t3\t84\t20\t20\t12\t35\t.bdt\n\
                   5\t1\t1\t1\t2\t1\t10\t40\t75\t12\t28\tTexto.bd";
        let reading = parse(tsv, None, [24, 0], 1, 60.0);
        assert_eq!(reading.omitted_words, 2);
        let [candidate] = reading.candidates.as_slice() else {
            panic!("Se esperaba una línea reconocida");
        };
        assert_eq!(candidate["text"], "Archivo diseño");
        assert_eq!(candidate["confidence"], 80.0);
        assert_eq!(candidate["min_word_confidence"], 65.0);
        assert_eq!(candidate["partial"], true);
        assert_eq!(candidate["bounds"]["x"], 34);
    }

    #[test]
    fn retained_uncertain_extension_is_flagged_without_guessing_its_text() {
        let tsv = "5\t1\t1\t1\t1\t1\t10\t20\t25\t12\t96\tAño\n\
                   5\t1\t1\t1\t1\t2\t40\t20\t45\t12\t94\tfiscal\n\
                   5\t1\t1\t1\t1\t3\t90\t20\t75\t12\t70.03\t2026.bd";
        let result = ocr_result(
            &json!({"id":"fixture"}),
            "es",
            [0, 0, 200, 50],
            parse(tsv, None, [0, 0], 1, 60.0),
            false,
        );
        let candidate = &result["candidates"][0];
        assert_eq!(candidate["text"], "Año fiscal 2026.bd");
        assert_eq!(candidate["suspect_words"], 1);
        assert_eq!(candidate["words"][2]["low_confidence"], true);
        assert_eq!(candidate["words"][2]["confidence"], 70.03);
        assert!(candidate.get("partial").is_none());
        assert!(result.get("ambiguous").is_none());
        assert_eq!(result["verification_confidence"], 85.0);
    }

    #[test]
    fn visual_ambiguity_is_only_reported_for_queries() {
        let tsv = "5\t1\t1\t1\t1\t1\t10\t20\t25\t12\t96\tAceptar\n\
                   5\t1\t1\t1\t2\t1\t40\t40\t45\t12\t94\tAceptar";
        let read = |query| parse(tsv, query, [0, 0], 1, 60.0);
        let shot = json!({"id":"fixture"});
        assert!(
            ocr_result(&shot, "es", [0, 0, 100, 100], read(None), false)
                .get("ambiguous")
                .is_none()
        );
        assert_eq!(
            ocr_result(&shot, "es", [0, 0, 100, 100], read(Some("Aceptar")), true)["ambiguous"],
            true
        );
    }

    #[test]
    fn icon_gutter_uses_requested_region_space() {
        let state = json!({"window":{"bounds":{"x":140,"y":220}}});
        let shot = json!({"originX":136,"originY":214,"physicalWidth":400,"physicalHeight":200});
        let mut options =
            json!({"region":{"x":12,"y":10,"width":100,"height":40},"ignore_left_px":25});
        assert_eq!(
            crop_rect(&state, &shot, &options, 200, 100),
            Some([37, 10, 75, 40])
        );
        options["region_space"] = json!("window");
        assert_eq!(
            crop_rect(&state, &shot, &options, 200, 100),
            Some([21, 8, 37, 20])
        );
        options["ignore_left_px"] = json!(100);
        assert_eq!(crop_rect(&state, &shot, &options, 200, 100), None);
    }

    #[test]
    fn accessibility_lookup_reports_duplicate_labels_and_incomplete_tree() {
        let header = json!({"index":0,"name":"Date modified","is_password":false});
        let mut cell = header.clone();
        cell["index"] = json!(1);
        let state = json!({"snapshot_id":"fixture","accessibility":{"truncated":true,"elements":[header,cell]}});
        let result = from_accessibility(&state, &json!({"query":"Date modified"})).unwrap();
        assert_eq!(result["ambiguous"], true);
        assert_eq!(result["truncated"], true);
        assert_eq!(result["candidates"].as_array().unwrap().len(), 2);
    }
}
