use axum::{Router, routing::{get, post as submit}};

async fn list() {}
async fn create() {}
async fn detail() {}
generate_handler!(generated);

fn routes() -> Router {
    let items = Router::new()
        .route("/items", get(list).post(create))
        .route("/items/{id}", get(detail))
        .route("/generated", get(generated))
        .route(path(), get(list))
        .route("/other", fake::get(list).post(create));
    Router::new()
        .nest("/api", Router::new().nest("/v1", items))
        .route("/submit", submit(create))
        .nest(prefix(), Router::new().route("/unknown", get(list)))
}

fn decoy() {
    Other::new().route("/fake", get(list));
}

fn shadow(list: Handler) {
    Router::new().route("/shadow", get(list));
}

fn orders() -> Router {
    Router::new().route("/recent", get(list))
}

fn dynamic_mount() -> Router {
    Router::new().route("/private", get(detail))
}

async fn launch() {
    let app = Router::new()
        .nest("/orders", orders())
        .nest(prefix(), dynamic_mount())
        .route("/send", submit(create));
    axum::serve(listener, app).await.unwrap();
}

fn shared() -> Router {
    Router::new().nest("/history", orders()).nest("/loop", shared())
}

fn versions() -> Router {
    Router::new().nest("/v1", shared()).nest("/v2", shared())
}
