use laravel::prelude::*;
use serde_json::json;

use crate::models::Post;

pub fn routes(route: &mut Router) {
    route.get("/version", async || Json(json!({ "laravel": laravel::VERSION })));
    route.get("/posts", async || -> laravel::Result<Json<Vec<Post>>> {
        Ok(Json(Post::query().get().await?))
    });

    route.fallback(async || laravel::abort(404));
}
