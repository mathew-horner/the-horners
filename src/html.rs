use askama::Template;
use axum::Router;
use axum::extract::{FromRequestParts, Query, Request, State};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;

use crate::{AppState, Error};

#[cfg(debug_assertions)]
use crate::debug;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/save-the-date", get(save_the_date))
}

/// Returns the error in HTML format; used in HTML page router handlers.
struct HtmlError(Error);

impl From<Error> for HtmlError {
    fn from(inner: Error) -> Self {
        Self(inner)
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage {
    status_code: u16,
    message: &'static str,
}

impl IntoResponse for HtmlError {
    fn into_response(self) -> Response {
        let inner = self.0;
        let status = inner.get_status();
        let template = ErrorPage {
            status_code: status.as_u16(),
            message: status.canonical_reason().unwrap_or("<unknown status code>"),
        };
        let Ok(template) = template.render() else {
            return status.into_response();
        };
        (status, Html(template)).into_response()
    }
}

#[derive(Template)]
#[template(path = "home.html")]
struct Home;

async fn home() -> Result<impl IntoResponse, HtmlError> {
    let html = Home.render().map_err(Error::from)?;
    Ok(Html(html))
}

#[derive(Template)]
#[template(path = "save-the-date.html")]
struct SaveTheDate {
    party: String,
    code: String,
}

#[derive(Deserialize)]
struct InviteCodeQuery {
    code: String,
}

async fn save_the_date(
    State(state): State<AppState>,
    request: Request,
) -> Result<impl IntoResponse, HtmlError> {
    let (mut parts, _) = request.into_parts();
    let query = <Query<InviteCodeQuery> as FromRequestParts<AppState>>::from_request_parts(
        &mut parts, &state,
    )
    .await
    .map_err(Error::from)?;

    #[cfg(not(debug_assertions))]
    let party = state.db.party(&query.code).await?;

    #[cfg(debug_assertions)]
    let party = match query.code.as_str() {
        debug::CODE => debug::NAME.to_owned(),
        code => state.db.party(code).await?,
    };

    let template = SaveTheDate {
        party,
        code: query.code.clone(),
    };
    Ok(Html(template.render().map_err(Error::from)?))
}
