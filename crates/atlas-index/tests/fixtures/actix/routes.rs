use actix_web::{App, HttpServer, web, get, route};

async fn list() {}
async fn create() {}
generate_handler!(generated);

#[get("/items/{id}")]
async fn detail() {}

#[actix_web::post("/submit")]
async fn submit() {}

#[route("/ready", method = "GET")]
async fn ready() {}

#[other::get("/wrong")]
async fn wrong() {}

async fn routes() {
    HttpServer::new(|| App::new()
        .service(web::scope("/api")
            .service(web::scope("/v1")
                .service(web::resource("/items")
                    .route(web::get().to(list))
                    .route(web::post().to(create)))
                .service(detail))
            .service(submit).service(submit)
            .service(wrong)
            .route("/generated", web::get().to(generated))
            .route("/other", fake::get().to(list)))
        .service(ready).service(submit)
        .route("/all", web::get().to(list))
        .service(web::scope(prefix()).route("/unknown", web::get().to(list)))
        .service(web::resource(path()).route(web::get().to(list))))
        .bind(address)?.run().await;
}

fn decoy() {
    Other::new().service(web::resource("/fake").route(web::get().to(list)));
}

fn shadow() {
    let list = dynamic();
    App::new().route("/shadow", web::get().to(list));
}
