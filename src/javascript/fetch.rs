use crate::network;
use boa_engine::{Context, JsData, JsError, JsNativeError, JsObject, JsResult, JsString};
use boa_gc::{Finalize, Trace};
use boa_runtime::fetch::{request::JsRequest, response::JsResponse};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use url::Url;

#[derive(Debug, Trace, Finalize, JsData)]
pub(super) struct Fetcher {
    #[unsafe_ignore_trace]
    page: Url,
    #[unsafe_ignore_trace]
    base: Url,
    #[unsafe_ignore_trace]
    client: ureq::Agent,
    #[unsafe_ignore_trace]
    requests: Cell<usize>,
    #[unsafe_ignore_trace]
    bytes: Cell<usize>,
}
impl Fetcher {
    pub fn new(page: Url, base: Url) -> Self {
        Self {
            page,
            base,
            client: network::agent(),
            requests: Cell::new(0),
            bytes: Cell::new(0),
        }
    }
}
impl boa_runtime::fetch::Fetcher for Fetcher {
    fn resolve_uri(&self, uri: String, _: &mut Context) -> JsResult<String> {
        self.base
            .join(&uri)
            .map(Into::into)
            .map_err(JsError::from_rust)
    }
    async fn fetch(
        self: Rc<Self>,
        request: JsRequest,
        _signal: Option<JsObject>,
        _: &RefCell<&mut Context>,
    ) -> JsResult<JsResponse> {
        let req = request.into_inner();
        if req.method() != "GET" {
            return Err(JsNativeError::typ()
                .with_message("Only GET is supported")
                .into());
        }
        if self.requests.get() >= 32 || self.bytes.get() >= 4 * 1024 * 1024 {
            return Err(JsNativeError::range()
                .with_message("Fetch budget exceeded")
                .into());
        }
        self.requests.set(self.requests.get() + 1);
        let url = Url::parse(&req.uri().to_string()).map_err(JsError::from_rust)?;
        let accept = req
            .headers()
            .get("accept")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("*/*");
        let (url, mut response) = network::get(&self.client, url, accept, |dest, _| {
            if dest.origin() != self.page.origin() {
                return Err("Cross-origin fetch is unavailable".into());
            }
            Ok(())
        })
        .map_err(|s| JsNativeError::typ().with_message(s))?;
        let limit = (4 * 1024 * 1024 - self.bytes.get()).min(network::MAX_BODY as usize);
        let body = response
            .body_mut()
            .with_config()
            .limit(limit as u64)
            .read_to_vec()
            .map_err(JsError::from_rust)?;
        self.bytes.set(self.bytes.get() + body.len());
        let mut builder = ureq::http::Response::builder().status(response.status());
        for (k, v) in response.headers() {
            if k != "set-cookie" && k != "set-cookie2" {
                builder = builder.header(k, v);
            }
        }
        Ok(JsResponse::basic(
            JsString::from(url.as_str()),
            builder.body(body).map_err(JsError::from_rust)?,
        ))
    }
}
