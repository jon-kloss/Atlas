//! The search commands (#424): thin wrappers over the open repository's
//! search service ([`crate::repo::search`]), run on the blocking pool.

use std::sync::Arc;

use atlas_api::ApiError;
use atlas_api::search::{NameAnswer, SearchBackend, TextAnswer, TopicAnswer};
use tauri::{AppHandle, Manager, Runtime};

use crate::repo::search::{SearchService, shared};

/// The service in Tauri's state (tests), else the process's.
fn service<R: Runtime>(app: &AppHandle<R>) -> Arc<SearchService> {
    app.try_state::<Arc<SearchService>>()
        .map_or_else(shared, |s| s.inner().clone())
}

/// Files and symbols by part of their name, best first: on every
/// keystroke. At most `limit` hits (50 at most); an empty query gives the
/// highest-ranked files. A newer `search_names` answers instead of this
/// one, which comes back with `cancelled` set. `noRepository` when none is
/// open, `notFound` while the index is not ready.
#[tauri::command]
pub async fn search_names<R: Runtime>(
    app: AppHandle<R>,
    query: String,
    limit: u32,
) -> Result<NameAnswer, ApiError> {
    let s = service(&app);
    super::blocking(move || s.search_names(query, limit)).await
}

/// Full-text hits with up to three of their lines, after a 150 ms pause
/// in which a newer `search_text` stops this one (`cancelled`). Double
/// quotes make a phrase; the last word is also a prefix.
#[tauri::command]
pub async fn search_text<R: Runtime>(
    app: AppHandle<R>,
    query: String,
    limit: u32,
) -> Result<TextAnswer, ApiError> {
    let s = service(&app);
    super::blocking(move || s.search_text(query, limit)).await
}

/// Files about a topic or a word, Strong, Likely then Mentioned, each with
/// its reasons, after a 150 ms pause in which a newer `search_topic` stops
/// this one (`cancelled`).
#[tauri::command]
pub async fn search_topic<R: Runtime>(
    app: AppHandle<R>,
    query: String,
    limit: u32,
) -> Result<TopicAnswer, ApiError> {
    let s = service(&app);
    super::blocking(move || s.search_topic(query, limit)).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Value, json};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{
        INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
    };
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewWindow, WebviewWindowBuilder};

    use super::*;

    fn invoke(w: &WebviewWindow<MockRuntime>, cmd: &str, body: Value) -> Result<Value, Value> {
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        get_ipc_response(w, request).map(|b| b.deserialize::<Value>().unwrap())
    }

    #[test]
    fn commands_reach_the_service_in_state() {
        let service = Arc::new(SearchService::new(Duration::ZERO));
        let app = mock_builder()
            .invoke_handler(crate::api::builder::<MockRuntime>().invoke_handler())
            .manage(service.clone())
            .build(mock_context(noop_assets()))
            .unwrap();
        let w = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        for cmd in ["search_names", "search_text", "search_topic"] {
            let e = invoke(&w, cmd, json!({"query": "a", "limit": 5})).unwrap_err();
            assert_eq!(e["code"], json!("noRepository"), "{cmd}");
        }
        service.opening();
        let e = invoke(&w, "search_names", json!({"query": "a", "limit": 5})).unwrap_err();
        assert_eq!(e["code"], json!("notFound"));
        // A missing argument is refused by the transport, not a panic.
        assert!(invoke(&w, "search_names", json!({"query": "a"})).is_err());
    }
}
