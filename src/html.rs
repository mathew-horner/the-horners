use askama::Template;
use axum::Router;
use axum::extract::{FromRequestParts, Query, Request, State};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;

use crate::{AppState, Error};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/save-the-date", get(save_the_date))
        .route("/rsvp", get(rsvp))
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
    email_provided: bool,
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

    #[cfg(debug_assertions)]
    state.db.debug_invite().await;

    let party = state.db.party(&query.code).await?;
    let email_provided = state.db.email_provided(&query.code).await?;

    let template = SaveTheDate { party, code: query.code.clone(), email_provided };
    Ok(Html(template.render().map_err(Error::from)?))
}

#[derive(Template)]
#[template(path = "rsvp.html")]
struct Rsvp;

async fn rsvp(
    State(state): State<AppState>,
    request: Request,
) -> Result<impl IntoResponse, HtmlError> {
    let template = Rsvp;
    Ok(Html(template.render().map_err(Error::from)?))
}

#[cfg(test)]
mod test {
    use axum::http::header::CONTENT_TYPE;
    use scraper::{Html, Selector};
    use serial_test::serial;
    use tower::Service;

    use super::*;
    use crate::api::test::{RequestHelper, ResponseHelper, SECRET, setup};
    use crate::api::{CreateInvite, Invite};

    #[tokio::test]
    #[serial]
    async fn save_the_date() {
        const EMAIL: &'static str = "jack@example.com";
        const PARTY: &'static str = "Jack and Jill";

        let (mut app, state) = setup().await;

        // Delete existing invites so we can assume there is only one
        sqlx::query("DELETE FROM invites WHERE party = $1")
            .bind(PARTY)
            .execute(&state.db.pool)
            .await
            .unwrap();

        // Create new invite
        let request = Request::builder()
            .method("POST")
            .uri("/api/invites")
            .bearer_token(SECRET)
            .json(&CreateInvite { party: PARTY.to_owned() });
        app.call(request).await.unwrap();

        // List invites and find our code
        let request =
            Request::builder().method("GET").uri("/api/invites").bearer_token(SECRET).no_body();
        let invites: Vec<Invite> = app.call(request).await.unwrap().into_json().await;
        let code = invites.into_iter().find(|invite| invite.party == PARTY).unwrap().code;

        // Request save the date page
        let request =
            Request::builder().method("GET").uri(format!("/save-the-date?code={code}")).no_body();
        let html = app.call(request).await.unwrap().into_string().await;
        let html = Html::parse_document(&html);

        // Check sentiment
        let selector = Selector::parse("#sentiment").unwrap();
        let sentiment = html.select(&selector).next().unwrap();
        assert_eq!(
            sentiment.inner_html().trim(),
            format!("{PARTY}, we would love for you to join us at our wedding!")
        );

        // Check email message
        let selector = Selector::parse("#please-join > label").unwrap();
        let label = html.select(&selector).next().unwrap();
        assert_eq!(label.inner_html().trim(), "Please join our mailing list!");

        // Simulate email submission
        let request = Request::builder()
            .method("POST")
            .uri("/api/emails")
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(format!("code={code}&email={EMAIL}"))
            .unwrap();
        app.call(request).await.unwrap();

        // Check email message again
        let request =
            Request::builder().method("GET").uri(format!("/save-the-date?code={code}")).no_body();
        let html = app.call(request).await.unwrap().into_string().await;
        let html = Html::parse_document(&html);
        let selector = Selector::parse("#please-join > label").unwrap();
        let label = html.select(&selector).next().unwrap();
        assert_eq!(
            label.inner_html().trim(),
            "✅ Thanks for providing your email! You may add multiple."
        );
    }
}
