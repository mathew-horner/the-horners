use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, extract::State};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower_http::validate_request::ValidateRequestHeaderLayer;

use crate::{AppState, Error, database};

#[cfg(debug_assertions)]
use crate::debug;

pub fn router(state: &AppState) -> Router<AppState> {
    let admin_routes = Router::new()
        .route("/api/invites", post(create_invite))
        .route("/api/invites", get(list_invites))
        .route("/api/emails", get(list_emails));

    let user_routes = Router::new().route("/api/emails", post(register_email));

    match &state.secret {
        Some(secret) => {
            log::info!("SECRET provided: admin API mounted, auth middleware applied");
            admin_routes
                .merge(user_routes)
                .layer(ValidateRequestHeaderLayer::bearer(secret))
        }

        // In release mode, do not mount admin routes. This is likely a misconfiguration!
        #[cfg(not(debug_assertions))]
        None => {
            log::error!("no SECRET in release mode: admin API not mounted");
            user_routes
        }

        // In debug mode, we mount the admin routes for ease of testing.
        #[cfg(debug_assertions)]
        None => {
            log::info!("no SECRET in debug mode: admin API mounted without auth middleware");
            admin_routes.merge(user_routes)
        }
    }
}

/// Returns the error in JSON format; used in API endpoints.
struct JsonError(Error);

impl From<Error> for JsonError {
    fn from(inner: Error) -> Self {
        Self(inner)
    }
}

impl IntoResponse for JsonError {
    fn into_response(self) -> Response {
        let inner = self.0;
        let message = inner.to_string();
        log::warn!("{message}");
        let status = inner.status();
        (
            status,
            Json(json!({"status_code": status.as_u16(), "message": message})),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct CreateInvite {
    party: String,
}

#[derive(Serialize)]
struct Invite {
    code: String,
    party: String,
}

impl From<database::Invite> for Invite {
    fn from(invite: database::Invite) -> Self {
        Self {
            code: invite.code,
            party: invite.party,
        }
    }
}

async fn create_invite(
    State(state): State<AppState>,
    Json(invite): Json<CreateInvite>,
) -> Result<impl IntoResponse, JsonError> {
    state.db.create_invite(&invite.party).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_invites(State(state): State<AppState>) -> Result<Json<Vec<Invite>>, JsonError> {
    let invites = state.db.list_invites().await?;
    let invites = invites.into_iter().map(Invite::from).collect();
    Ok(Json(invites))
}

#[derive(Debug, Deserialize)]
struct RegisterEmail {
    email: String,
    code: String,
}

/// Endpoint that registers emails for the form on the Save the Date page.
async fn register_email(
    State(state): State<AppState>,
    Form(RegisterEmail { email, code }): Form<RegisterEmail>,
) -> Result<impl IntoResponse, JsonError> {
    #[cfg(not(debug_assertions))]
    let valid_code = state.db.invite(&code).await?.is_some();

    #[cfg(debug_assertions)]
    let valid_code = match code.as_str() {
        debug::CODE => {
            state.db.debug_invite().await;
            true
        }
        code => state.db.invite(&code).await?.is_some(),
    };

    if !valid_code {
        log::warn!("call to register email provided invalid code: {code}");
        return Err(Error::Authorization.into());
    }

    state.db.register_email(&code, &email).await?;
    Ok(Redirect::to(&format!("/save-the-date?code={code}")))
}

async fn list_emails(State(state): State<AppState>) -> Result<impl IntoResponse, JsonError> {
    let emails = state.db.list_emails().await?;
    Ok(Json(emails))
}
