//! `POST /admin/v1/projects/{project}/templates/preview`: renders a template draft to PNG pages
//! for the console without storing it. The draft is checked as `PUT` checks a template, expanded
//! with the data and handed to a worker as an ordinary `/v1/preview` job, so the same page, pixel
//! and node limits apply. Nothing is written: no revision, no template-cache flush, no usage.

use super::*;
use crate::keys::digest;
use crate::pool::Tenant;
use crate::template_registry::MAX_FILE_BYTES;
use crate::tenancy::admin::{checked, preview_route};

const ADMIN_PREVIEW_KEY: &str = "admin-preview";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    template: Value,
    data: Value,
    options: Option<Value>,
}

fn request_error(detail: impl Into<String>) -> Failure {
    Failure { detail: Some(detail.into().into()), ..Failure::new(400, "invalid_request") }
}

fn template_error(reason: String) -> Failure {
    Failure {
        detail: Some(reason.chars().take(500).collect::<String>().into()),
        ..Failure::new(422, "invalid_template")
    }
}

impl App {
    /// The project a request previews a draft for, when it is one.
    pub(super) fn admin_preview_project(request: &Request) -> Option<&str> {
        preview_route(request.method(), request.uri().path())
    }

    /// Previews a draft. The admin is one tenant with its own share of the render slots and of
    /// the queue, so previews can never take workers from the projects' renders beyond that share,
    /// and they are not metered against the project.
    pub(super) async fn admin_preview(
        &self,
        tenancy: &crate::tenancy::Tenancy,
        request: Request,
        project: &str,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        exchange.operation = Some(Operation::Preview);

        let (head, body) = request.into_parts();
        let media = head
            .headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap_or("")
            .trim();

        if !media.eq_ignore_ascii_case(JSON) {
            return Err(Failure::new(415, "unsupported_media_type"));
        }

        let config = &self.config;
        let limit = config.maximum_request_bytes.min(tenancy.preview_limit(project).await?);
        let bytes = tokio::time::timeout(config.body_timeout, to_bytes(body, limit))
            .await
            .map_err(|_| Failure::new(408, "request_timeout"))?
            .map_err(|_| Failure::new(413, "payload_too_large"))?;

        exchange.bytes_in = bytes.len();

        let draft: Draft = serde_json::from_slice(&bytes)
            .map_err(|error| request_error(format!("The body is not valid: {error}")))?;

        drop(bytes);

        if !draft.data.is_object() {
            return Err(request_error("data must be a JSON object"));
        }

        let source = serde_json::to_vec(&draft.template).map_err(|_| request_error("template"))?;

        if source.len() > MAX_FILE_BYTES {
            return Err(Failure::new(413, "payload_too_large"));
        }

        let data = draft.data;
        let layout = tokio::task::spawn_blocking(move || {
            checked(source)?;

            pressjet_engine::expand_template(&draft.template, &data).map_err(template_error)
        })
        .await
        .map_err(|_| Failure::new(500, "internal_error"))??;
        let job = serde_json::json!({
            "version": 1,
            "layout": layout,
            "options": draft.options.unwrap_or_else(|| serde_json::json!({})),
        });
        let job = serde_json::to_vec(&job).map_err(|_| Failure::new(500, "internal_error"))?;

        if job.len() > config.maximum_request_bytes {
            return Err(Failure::new(413, "payload_too_large"));
        }

        let key = Key {
            id: ADMIN_PREVIEW_KEY.into(),
            cache_scope: digest(ADMIN_PREVIEW_KEY),
            kind: Kind::Secret,
            operations: vec![Operation::Preview],
            allowed_origins: Vec::new(),
            rate_limit: None,
            maximum_concurrent: None,
            sign_verification_codes: false,
            rate_scope: None,
            tenant: None,
        };
        let admission = Arc::new(self.admit(&key)?);
        let payload = Payload {
            body: job.into(),
            images: Default::default(),
            format: crate::pool::Format::Json,
            certify: false,
            engine: None,
            spool: None,
            strip_storage: false,
        };
        let deadline = tokio::time::Instant::now() + config.timeout;
        let (bytes, _) = self
            .pool
            .submit_served(
                Operation::Preview,
                &key.cache_scope,
                None,
                Tenant::new(&key.id, self.running_share()),
                payload,
                (admission.clone(), None::<()>),
            )
            .await?;

        let body = self.admitted_answer(&key, admission, bytes, deadline).await?;

        Ok(with_body(StatusCode::OK, Operation::Preview.content_type(), body))
    }
}
