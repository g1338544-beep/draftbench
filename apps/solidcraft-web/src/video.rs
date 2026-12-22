//! The simulation's video (`solidcraft_ui_egui::sim_ui::VideoRecorder`). Only the browser can encode
//! one here: index.html keeps `window.solidcraftVideo` (`start`, `stop`), which films a part of the
//! canvas with `MediaRecorder` and downloads the file when it is stopped.

use solidcraft_ui_egui::sim_ui::VideoRecorder;
use wasm_bindgen::{JsCast as _, JsValue};

/// Where index.html keeps the recorder (missing: this browser can't record).
const RECORDER: &str = "solidcraftVideo";

/// Calls the page's recorder; what it says went wrong is the error.
fn call(method: &str, args: &js_sys::Array) -> Result<(), String> {
    let text = |e: JsValue| e.dyn_ref::<js_sys::Error>().map_or_else(|| format!("{e:?}"), |e| String::from(e.message()));
    let recorder = web_sys::window().and_then(|w| js_sys::Reflect::get(&w, &RECORDER.into()).ok()).filter(JsValue::is_object);
    let recorder = recorder.ok_or("this browser can't record video")?;
    let f = js_sys::Reflect::get(&recorder, &method.into()).and_then(|f| f.dyn_into::<js_sys::Function>().map_err(JsValue::from)).map_err(text)?;
    f.apply(&recorder, args).map(|_| ()).map_err(text)
}

/// The host service; None in a browser without `MediaRecorder` or canvas capture.
pub fn service() -> Option<VideoRecorder> {
    let window = web_sys::window()?;
    js_sys::Reflect::get(&window, &RECORDER.into()).ok().filter(JsValue::is_object)?;
    let start = |[x, y, w, h]: [f32; 4], name: &str| {
        let args: js_sys::Array = [x, y, w, h].into_iter().map(|n| JsValue::from_f64(f64::from(n))).collect();
        args.push(&name.into());
        call("start", &args)
    };
    Some(VideoRecorder { start: Box::new(start), stop: Box::new(|| call("stop", &js_sys::Array::new())) })
}
