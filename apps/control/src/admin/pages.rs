//! The static admin pages from `admin.ui_dir`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

use super::{Admin, Failure};

const INDEX: &str = "index.html";
/// The page builder names files in this folder after their content.
const HASHED_DIR: &str = "assets";
const FOREVER: &str = "public, max-age=31536000, immutable";
const REVALIDATE: &str = "no-cache";

/// The file a request path names below the pages' folder. `None` for anything that could lead
/// elsewhere. Nothing is percent-decoded: the pages' own files need none.
fn relative(path: &str) -> Option<PathBuf> {
    let mut file = PathBuf::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        if part.starts_with('.') || part.contains(['\\', ':', '\0']) {
            return None;
        }
        file.push(part);
    }
    Some(file)
}

fn content_type(file: &Path) -> &'static str {
    match file.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub(super) async fn serve(State(admin): State<Arc<Admin>>, method: Method, uri: Uri) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") || !matches!(method, Method::GET | Method::HEAD)
    {
        return Failure::NotFound.into_response();
    }
    let folder = admin.context.config.admin.ui_path(&admin.executable);
    let wanted = relative(path).filter(|file| !file.as_os_str().is_empty());
    if let Some(file) = wanted
        && let Ok(bytes) = tokio::fs::read(folder.join(&file)).await
    {
        let cache = match file.starts_with(HASHED_DIR) {
            true => FOREVER,
            false => REVALIDATE,
        };
        return page(&file, cache, bytes);
    }
    // Every other path is a place within the pages, which their script finds.
    match tokio::fs::read(folder.join(INDEX)).await {
        Ok(bytes) => page(Path::new(INDEX), REVALIDATE, bytes),
        Err(error) => {
            tracing::warn!(%error, folder = %folder.display(), "the admin pages are missing");
            let text = "The admin pages are not installed: see admin.ui_dir.";
            (StatusCode::NOT_FOUND, text).into_response()
        }
    }
}

fn page(file: &Path, cache: &'static str, bytes: Vec<u8>) -> Response {
    let headers = [
        (header::CONTENT_TYPE, content_type(file)),
        (header::CACHE_CONTROL, cache),
    ];
    (headers, bytes).into_response()
}
