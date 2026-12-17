use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() {
    let mode = std::env::var("SPIKE_MODE").unwrap_or_else(|_| "stack".into());
    let editor = std::env::var("SPIKE_EDITOR").unwrap_or_else(|_| "monaco".into());
    let view = std::env::var("SPIKE_VIEW").unwrap_or_else(|_| "edit".into());
    let api = std::env::var("SPIKE_API").unwrap_or_else(|_| "http://127.0.0.1:18766".into());
    let name = std::env::var("SPIKE_NAME").unwrap_or_else(|_| format!("{mode}-{editor}-tauri"));
    let url = format!(
        "index.html?mode={mode}&editor={editor}&view={view}&host=tauri-webkitgtk&autorun=1&api={api}&name={name}"
    );
    tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App(url.clone().into()))
                .title("SynapBench WP12 validation")
                .inner_size(1280.0, 900.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running validation shell");
}
