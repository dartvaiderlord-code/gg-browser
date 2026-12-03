use crate::{network, web_url};
use boa_engine::{
    Context, JsNativeError, JsObject, JsResult, JsString, Module, Source, js_string,
    module::{ModuleLoader, ModuleRequest, Referrer},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::Path,
    rc::Rc,
};
use url::Url;

/// Resolve modules as web URLs. The filesystem loader is never installed.
pub(super) struct Loader {
    page: Url,
    base: Url,
    client: ureq::Agent,
    requests: Cell<usize>,
    bytes: Cell<usize>,
    modules: RefCell<HashMap<Url, Module>>,
}
impl Loader {
    pub fn new(page: Url, base: Url) -> Self {
        Self {
            page,
            base,
            client: network::agent(),
            requests: Cell::new(0),
            bytes: Cell::new(0),
            modules: Default::default(),
        }
    }
    pub fn external(&self, url: Url) -> JsResult<network::Source> {
        if self.requests.get() >= 32 || self.bytes.get() >= 4 * 1024 * 1024 {
            return Err(JsNativeError::range()
                .with_message("Script resource budget exceeded")
                .into());
        }
        self.requests.set(self.requests.get() + 1);
        let source = network::load_resource(&self.client, url, true, |dest, _| {
            if dest.origin() != self.page.origin() {
                return Err("Cross-origin script loading is unavailable".into());
            }
            Ok(())
        })
        .map_err(|e| JsNativeError::typ().with_message(e))?;
        let size = self.bytes.get() + source.bytes;
        if size > 4 * 1024 * 1024 {
            return Err(JsNativeError::range()
                .with_message("Script byte budget exceeded")
                .into());
        }
        self.bytes.set(size);
        Ok(source)
    }
    pub fn module(&self, url: Url, ctx: &mut Context) -> JsResult<Module> {
        if let Some(m) = self.modules.borrow().get(&url) {
            return Ok(m.clone());
        }
        let source = self.external(url.clone())?;
        let m = Module::parse(
            Source::from_bytes(&source.text).with_path(Path::new(source.location.as_str())),
            None,
            ctx,
        )?;
        self.modules.borrow_mut().insert(url, m.clone());
        Ok(m)
    }
}
impl ModuleLoader for Loader {
    async fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let spec = request.specifier().to_std_string_lossy();
        let base = referrer
            .path()
            .and_then(Path::to_str)
            .and_then(|s| Url::parse(s).ok())
            .unwrap_or_else(|| self.base.clone());
        let url = if spec.starts_with(['.', '/']) {
            base.join(&spec)
        } else {
            Url::parse(&spec)
        };
        let url = web_url(
            url.map_err(|_| JsNativeError::typ().with_message("Unsupported module specifier"))?,
        )
        .map_err(|s| JsNativeError::typ().with_message(s))?;
        self.module(url, &mut context.borrow_mut())
    }
    fn init_import_meta(self: Rc<Self>, meta: &JsObject, module: &Module, ctx: &mut Context) {
        if let Some(s) = module.path().and_then(Path::to_str) {
            let _ = meta.set(js_string!("url"), JsString::from(s), true, ctx);
        }
    }
}
