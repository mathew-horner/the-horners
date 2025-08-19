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
        .route("/invites", post(create_invite))
        .route("/invites", get(list_invites))
        .route("/emails", get(list_emails))
        .route("/missing-emails", get(list_missing_emails))
        .route("/guests", post(create_guest))
        .route("/guests", get(list_guests));

    let user_routes = Router::new().route("/emails", post(register_email));

    match &state.secret {
        Some(secret) => {
            log::info!("SECRET provided: admin API mounted, auth middleware applied");
            admin_routes.layer(ValidateRequestHeaderLayer::bearer(secret)).merge(user_routes)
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
        let status = inner.get_status();
        (status, Json(json!({"status_code": status.as_u16(), "message": message}))).into_response()
    }
}

async fn valid_code(state: &AppState, code: &str) -> Result<bool, Error> {
    #[cfg(not(debug_assertions))]
    let valid = state.db.invite(&code).await?.is_some();

    #[cfg(debug_assertions)]
    let valid = match code {
        debug::CODE => {
            state.db.debug_invite().await;
            true
        }
        code => state.db.invite(&code).await?.is_some(),
    };

    Ok(valid)
}

// ----------
// Route DTOs

#[derive(Deserialize, Serialize)]
pub struct CreateInvite {
    pub party: String,
}

#[derive(Deserialize, Serialize)]
pub struct Invite {
    pub code: String,
    pub party: String,
}

impl From<database::Invite> for Invite {
    fn from(invite: database::Invite) -> Self {
        Self { code: invite.code, party: invite.party }
    }
}

#[derive(Deserialize, Serialize)]
struct CreateGuest {
    code: String,
    full_name: String,
}

#[derive(Serialize)]
struct Guest {
    code: String,
    full_name: String,
    attending: Option<bool>,
}

impl From<database::Guest> for Guest {
    fn from(guest: database::Guest) -> Self {
        Self {
            code: guest.code,
            full_name: guest.full_name,
            attending: guest.attending.map(|attending| attending == 1),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RegisterEmail {
    code: String,
    email: String,
}

// --------------
// Route Handlers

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

async fn create_guest(
    State(state): State<AppState>,
    Json(CreateGuest { code, full_name }): Json<CreateGuest>,
) -> Result<impl IntoResponse, JsonError> {
    if !valid_code(&state, &code).await? {
        log::warn!("call to create guest provided invalid code: {code}");
        return Err(Error::status(StatusCode::NOT_FOUND).into());
    }
    state.db.create_guest(&code, &full_name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_guests(State(state): State<AppState>) -> Result<Json<Vec<Guest>>, JsonError> {
    let guests = state.db.list_guests().await?;
    let guests = guests.into_iter().map(Guest::from).collect();
    Ok(Json(guests))
}

/// Registers emails for the form on the Save the Date page.
async fn register_email(
    State(state): State<AppState>,
    Form(RegisterEmail { code, email }): Form<RegisterEmail>,
) -> Result<impl IntoResponse, JsonError> {
    if !valid_code(&state, &code).await? {
        log::warn!("call to register email provided invalid code: {code}");
        return Err(Error::status(StatusCode::UNAUTHORIZED).into());
    }
    state.db.register_email(&code, &email).await?;
    Ok(Redirect::to(&format!("/save-the-date?code={code}")))
}

async fn list_emails(State(state): State<AppState>) -> Result<impl IntoResponse, JsonError> {
    let emails = state.db.list_emails().await?;
    Ok(Json(emails))
}

async fn list_missing_emails(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, JsonError> {
    let missing_emails = state.db.list_missing_emails().await?;
    Ok(Json(missing_emails))
}

#[cfg(test)]
pub mod test {
    use axum::body::Body;
    use axum::http::Request;
    use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
    use axum::http::request::Builder as RequestBuilder;
    use serde::de::DeserializeOwned;
    use serial_test::serial;
    use tower::Service;

    use super::*;

    /// Test value to use for shared secret authentication.
    pub const SECRET: &'static str = "s3cr3t";

    /// Codes can only be 4 characters, so one with 5 will never be valid.
    const INVALID_CODE: &'static str = "ZZZZZ";

    pub async fn setup() -> (Router, AppState) {
        unsafe { std::env::set_var("SECRET", SECRET) };
        crate::init().await
    }

    pub trait RequestHelper {
        /// Builds a JSON request with the right `Content-Type` header.
        fn json<T: Serialize>(self, value: &T) -> Request<Body>;

        /// Builds a request with no body.
        fn no_body(self) -> Request<Body>;

        /// Adds `Authorization: Bearer <token>` to the request.
        fn bearer_token(self, token: &str) -> RequestBuilder;
    }

    impl RequestHelper for RequestBuilder {
        fn json<T: Serialize>(self, value: &T) -> Request<Body> {
            self.header(CONTENT_TYPE, "application/json")
                .body(Body::new(serde_json::to_string(value).unwrap()))
                .unwrap()
        }

        fn no_body(self) -> Request<Body> {
            self.body(Body::empty()).unwrap()
        }

        fn bearer_token(self, token: &str) -> RequestBuilder {
            self.header(AUTHORIZATION, format!("Bearer {token}"))
        }
    }

    pub trait ResponseHelper {
        /// Consume the response and return its body parsed to JSON.
        async fn into_json<T: DeserializeOwned>(self) -> T;

        /// Consume the response and return its body as text.
        async fn into_string(self) -> String;
    }

    impl ResponseHelper for Response<Body> {
        async fn into_json<T: DeserializeOwned>(self) -> T {
            let data = axum::body::to_bytes(self.into_body(), usize::MAX).await.unwrap();
            serde_json::from_slice(&data).unwrap()
        }

        async fn into_string(self) -> String {
            let data = axum::body::to_bytes(self.into_body(), usize::MAX).await.unwrap();
            std::str::from_utf8(&data).unwrap().to_owned()
        }
    }

    /// Ensures a route requires shared secret authentication.
    async fn test_auth(
        method: &'static str,
        uri: &'static str,
        finish: impl Fn(RequestBuilder) -> Request<Body>,
    ) {
        let (mut app, _) = setup().await;

        // Unauthenticated request
        let request = finish(Request::builder().method(method).uri(uri));
        let response = app.call(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // Request with incorrect secret
        let request = finish(Request::builder().method(method).uri(uri).bearer_token("bad-secret"));
        let response = app.call(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // Authenticated request
        let request = Request::builder().method(method).uri(uri).bearer_token(SECRET);
        let request = finish(request);
        let response = app.call(request).await.unwrap();
        assert!(response.status().is_success(), "expected success, got {}", response.status());
    }

    mod create_invite {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn requires_secret() {
            let invite = CreateInvite { party: "Jack and Jill".to_owned() };
            test_auth("POST", "/api/invites", |builder| builder.json(&invite)).await;
        }
    }

    mod list_invites {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn requires_secret() {
            test_auth("GET", "/api/invites", |builder| builder.no_body()).await;
        }
    }

    mod create_guest {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn requires_secret() {
            let guest =
                CreateGuest { code: debug::CODE.to_owned(), full_name: "Jack Smith".to_owned() };
            test_auth("POST", "/api/guests", |builder| builder.json(&guest)).await;
        }

        #[tokio::test]
        #[serial]
        async fn requires_valid_code() {
            let (mut app, _) = setup().await;

            // Request with invalid code
            let guest =
                CreateGuest { code: INVALID_CODE.to_owned(), full_name: "Jane Doe".to_owned() };
            let request = Request::builder()
                .method("POST")
                .uri("/api/guests")
                .bearer_token(SECRET)
                .json(&guest);
            let response = app.call(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);

            // Request with valid code
            let guest =
                CreateGuest { code: debug::CODE.to_owned(), full_name: "Jane Doe".to_owned() };
            let request = Request::builder()
                .method("POST")
                .uri("/api/guests")
                .bearer_token(SECRET)
                .json(&guest);
            let response = app.call(request).await.unwrap();
            assert!(response.status().is_success(), "expected success, got {}", response.status());
        }
    }

    mod list_guests {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn requires_secret() {
            test_auth("GET", "/api/guests", |builder| builder.no_body()).await;
        }
    }

    mod register_email {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn only_requires_valid_code() {
            let (mut app, _) = setup().await;

            // Request with invalid code
            let request = Request::builder()
                .method("POST")
                .uri("/api/emails")
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(format!("code={INVALID_CODE}&email=address@example.com"))
                .unwrap();
            let response = app.call(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

            // Request with valid code
            let request = Request::builder()
                .method("POST")
                .uri("/api/emails")
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(format!("code={}&email=address@example.com", debug::CODE))
                .unwrap();
            let response = app.call(request).await.unwrap();
            assert!(
                response.status().is_redirection(),
                "expected redirection, got {}",
                response.status()
            );
        }
    }

    mod list_emails {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn requires_secret() {
            test_auth("GET", "/api/emails", |builder| builder.no_body()).await;
        }
    }

    mod list_missing_emails {
        use super::*;

        #[tokio::test]
        #[serial]
        async fn requires_secret() {
            test_auth("GET", "/api/missing-emails", |builder| builder.no_body()).await;
        }
    }
}
