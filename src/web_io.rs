//! The browser picker is asynchronous. Consume its result on the Bevy update
//! thread, where editor history, selection and mesh changes are handled.
use super::*;
use std::io::{Cursor, Write};
use wasm_bindgen::prelude::*;
use zip::{ZipWriter, write::SimpleFileOptions};

#[wasm_bindgen(inline_js = r#"
let pending;

export function pickRecipe() {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ".json,application/json";
    input.addEventListener("change", async () => {
        const file = input.files[0];
        if (!file) return;
        try {
            pending = JSON.stringify({ name: file.name, text: await file.text() });
        } catch {
            pending = JSON.stringify({ error: "Unable to read the selected file" });
        }
    }, { once: true });
    if (input.showPicker) input.showPicker();
    else input.click();
}

export function takeRecipe() {
    const result = pending;
    pending = undefined;
    return result;
}

export function sourceDownload() {
    const link = document.createElement("a");
    link.href = "./TreeGen-Rust.zip";
    link.download = "TreeGen-Rust.zip";
    document.body.append(link);
    link.click();
    link.remove();
}

export function download(name, mime, bytes) {
    const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = name;
    document.body.appendChild(anchor);
    try {
        anchor.click();
    } finally {
        anchor.remove();
        setTimeout(() => URL.revokeObjectURL(url), 60000);
    }
}
"#)]
extern "C" {
    #[wasm_bindgen(catch, js_name = pickRecipe)]
    fn pick_recipe() -> Result<(), JsValue>;

    #[wasm_bindgen(js_name = takeRecipe)]
    fn take_recipe() -> Option<String>;

    #[wasm_bindgen(js_name = sourceDownload)]
    fn source_download();

    #[wasm_bindgen(catch)]
    fn download(name: &str, mime: &str, bytes: &[u8]) -> Result<(), JsValue>;
}

pub(super) fn open() -> String {
    match pick_recipe() {
        Ok(()) => "Choose a local JSON recipe".into(),
        Err(_) => "File picker blocked. Click Open to try again.".into(),
    }
}

pub(super) fn receive() -> Option<Result<(String, Value), String>> {
    take_recipe().map(|message| {
        let file: Value = serde_json::from_str(&message).map_err(|e| e.to_string())?;
        if let Some(error) = file["error"].as_str() {
            return Err(error.into());
        }
        let body = file["text"].as_str().ok_or("Missing recipe data")?;
        let recipe = resolve(serde_json::from_str(body).map_err(|e| e.to_string())?)?;
        let name = file["name"].as_str().unwrap_or("specimen");
        Ok((basename(name), recipe))
    })
}

// Use a filename, never a path, for browser downloads and ZIP entries.
fn basename(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let name = match name.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("json") => stem,
        _ => name,
    };
    let clean: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " _-.".contains(*c))
        .take(120)
        .collect();
    match clean.trim_matches(['.', ' ']) {
        "" => "specimen".into(),
        name => name.into(),
    }
}

// One download avoids browser restrictions on opening several files at once.
// Stored GLBs avoid a long compression pass on the browser's main thread.
fn levels(stem: &str, p: &Value) -> std::io::Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file(format!("{stem}.json"), options)?;
    serde_json::to_writer_pretty(&mut zip, p)?;
    for level in 0..=2 {
        zip.start_file(format!("{stem}-LOD{level}.glb"), options)?;
        zip.write_all(&export::glb(&generate(p, level), p)?)?;
    }
    Ok(zip.finish()?.into_inner())
}

fn save(e: &Editor, ext: &str) -> std::io::Result<String> {
    let stem = basename(&e.base);
    let (ext, mime, bytes) = match ext {
        "json" => ("json", "application/json", serde_json::to_vec_pretty(&e.p)?),
        "obj" => {
            let mut data = Vec::new();
            export::obj_from_recipe(&e.p, e.lod, &mut data)?;
            ("obj", "model/obj", data)
        }
        "glb" => (
            "glb",
            "model/gltf-binary",
            export::glb(&generate(&e.p, e.lod), &e.p)?,
        ),
        "forest" => (
            "glb",
            "model/gltf-binary",
            treegen_forest::glb(&treegen_forest::plan(&e.p))?,
        ),
        "atlas" => ("zip", "application/zip", atlas_zip(&e.p, e.lod)?),
        "levels" => ("zip", "application/zip", levels(&stem, &e.p)?),
        _ => return Err(std::io::Error::other("Unsupported download format")),
    };
    let name = format!("{stem}.{ext}");
    download(&name, mime, &bytes)
        .map_err(|_| std::io::Error::other("The browser could not start the download"))?;
    Ok(name)
}

pub(super) fn save_status(e: &Editor, ext: &str) -> String {
    if ext == "rust" {
        source_download();
        return "Downloading Rust workspace".into();
    }
    match save(e, ext) {
        Ok(name) => format!("Download requested · {name}"),
        Err(error) => error.to_string(),
    }
}

pub(super) fn save_report(stem: &str, bytes: &[u8]) -> Result<(), JsValue> {
    download(
        &format!("{}-profile.json", basename(stem)),
        "application/json",
        bytes,
    )
}
