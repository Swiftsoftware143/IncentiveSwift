use crate::state::AppState;
use axum::{middleware, routing, Router};

pub mod handlers;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/",
            routing::get(handlers::list_workspaces).post(handlers::create_workspace),
        )
        .route("/onboard", routing::post(handlers::onboard_workspace))
        .route("/address", routing::get(handlers::get_active_address))
        .route(
            "/:id/address",
            routing::put(handlers::set_workspace_address),
        )
        .route(
            "/:id",
            routing::patch(handlers::rename_workspace).delete(handlers::delete_workspace),
        )
        .route(
            "/:id/default",
            routing::post(handlers::set_default_workspace),
        )
        .route("/:id/switch", routing::post(handlers::switch_workspace))
        .route(
            "/:id/campaigns",
            routing::get(handlers::list_workspace_campaigns),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::access::claims::claims_middleware,
        ))
}
