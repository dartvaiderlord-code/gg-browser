use super::{Snapshot, dom::Dom, jobs::Jobs, modules::Loader};
use boa_engine::{
    Context, JsNativeError, JsResult, JsValue, Module, NativeFunction, Source,
    builtins::promise::PromiseState, js_string, object::ObjectInitializer, property::Attribute,
};
use dom_query::{Document, NodeId, NodeRef};
use std::{path::Path, rc::Rc};
use url::Url;

pub(super) struct Realm {
    ctx: Context,
    jobs: Rc<Jobs>,
    last_markup: Option<u64>,
    dom: Rc<Dom>,
    loader: Rc<Loader>,
    base: Url,
    attempts: usize,
    executed: usize,
    errors: usize,
    actions: Vec<NodeId>,
    notice: Option<String>,
}
fn module_run(m: Module, ctx: &mut Context) -> JsResult<()> {
    let p = m.load_link_evaluate(ctx);
    ctx.run_jobs()?;
    match p.state() {
        PromiseState::Fulfilled(_) => Ok(()),
        _ => Err(JsNativeError::typ()
            .with_message("Module evaluation failed to complete")
            .into()),
    }
}

impl Realm {
    pub fn open(url: String, html: String) -> Result<Self, String> {
        let page = Url::parse(&url).map_err(|e| e.to_string())?;
        let tree = Document::from(html);
        let restricted = tree.select("meta[http-equiv]").nodes().iter().any(|n| {
            n.attr_or("http-equiv", "")
                .eq_ignore_ascii_case("content-security-policy")
        });
        let base = tree
            .select_single("base[href]")
            .attr("href")
            .and_then(|v| page.join(&v).ok())
            .unwrap_or_else(|| page.clone());
        let loader = Rc::new(Loader::new(page.clone(), base.clone()));
        let jobs = Rc::new(Jobs::default());
        let mut ctx = Context::builder()
            .job_executor(jobs.clone())
            .module_loader(loader.clone())
            .build()
            .map_err(|e| e.to_string())?;
        ctx.runtime_limits_mut().set_loop_iteration_limit(2_000_000);
        boa_runtime::register(
            boa_runtime::extensions::FetchExtension(super::fetch::Fetcher::new(
                page.clone(),
                base.clone(),
            )),
            None,
            &mut ctx,
        )
        .map_err(|e| e.to_string())?;
        // Never send page-controlled console text to the worker's protocol pipe.
        let mut console = ObjectInitializer::new(&mut ctx);
        for key in ["log", "warn", "error", "info", "debug", "trace", "assert"] {
            console.function(
                NativeFunction::from_copy_closure(|_, _, _| Ok(JsValue::undefined())),
                boa_engine::JsString::from(key),
                0,
            );
        }
        let console = console.build();
        ctx.register_global_property(js_string!("console"), console, Attribute::all())
            .map_err(|e| e.to_string())?;
        let dom = Dom::install(tree, &url, base.clone(), &mut ctx).map_err(|e| e.to_string())?;
        let mut realm = Self {
            ctx,
            jobs,
            last_markup: None,
            dom: dom.clone(),
            loader,
            base,
            attempts: 0,
            executed: 0,
            errors: 0,
            actions: vec![],
            notice: None,
        };
        if restricted {
            realm.notice = Some("JS заблокирован политикой страницы".into());
            return Ok(realm);
        }
        dom.tree.select("noscript").remove();
        dom.install_inline(&mut realm.ctx)
            .map_err(|e| e.to_string())?;
        let scripts = dom.tree.select("script");
        let (late, early): (Vec<_>, Vec<_>) = scripts.nodes().iter().partition(|n| {
            n.attr_or("type", "").eq_ignore_ascii_case("module")
                || (n.attr("defer").is_some() && n.attr("src").is_some())
        });
        for node in early.into_iter().chain(late).take(128) {
            realm.run_script(node);
            realm.run_inserted_scripts();
        }
        if scripts.length() > 128 {
            realm.errors += 1;
        }
        dom.ready("interactive");
        if dom
            .dispatch(
                "DOMContentLoaded",
                Some(dom.tree.root().id),
                true,
                &mut realm.ctx,
            )
            .is_err()
        {
            realm.errors += 1;
        }
        dom.ready("complete");
        if dom.tree.select_single("body[onload]").exists() {
            realm.executed += 1;
        }
        if dom.dispatch("load", None, false, &mut realm.ctx).is_err() {
            realm.errors += 1;
        }
        if realm.ctx.run_jobs().is_err() {
            realm.errors += 1;
        }
        Ok(realm)
    }

    fn run_script(&mut self, node: &NodeRef<'_>) -> Option<&'static str> {
        if self.attempts >= 128 {
            self.errors += 1;
            return Some("error");
        }
        self.attempts += 1;
        match self.execute(node) {
            Ok(true) => {
                self.executed += 1;
                Some("load")
            }
            Ok(false) => None,
            Err(_) => {
                self.errors += 1;
                Some("error")
            }
        }
    }

    fn run_inserted_scripts(&mut self) {
        let dom = self.dom.clone();
        loop {
            let ids = dom.take_connected_scripts();
            if ids.is_empty() {
                break;
            }
            for id in ids {
                let node = dom.tree.tree.get(&id).unwrap();
                if let Some(event) = self.run_script(&node) {
                    if dom.dispatch(event, Some(id), false, &mut self.ctx).is_err() {
                        self.errors += 1;
                    }
                    if self.ctx.run_jobs().is_err() {
                        self.errors += 1;
                    }
                }
            }
            if self.attempts >= 128 {
                break;
            }
        }
    }

    fn execute(&mut self, n: &NodeRef<'_>) -> JsResult<bool> {
        let base = &self.base;
        let loader = &self.loader;
        let kind = n.attr_or("type", "").trim().to_ascii_lowercase();
        let module = kind == "module";
        if !module
            && ((!kind.is_empty() && !super::javascript_mime(&kind))
                || n.attr("nomodule").is_some())
        {
            return Ok(false);
        }
        if n.attr("integrity").is_some_and(|s| !s.trim().is_empty()) {
            return Err(JsNativeError::typ()
                .with_message("Integrity-annotated resource skipped")
                .into());
        }
        if let Some(src) = n.attr("src") {
            let url = base
                .join(src.trim())
                .map_err(|_| JsNativeError::typ().with_message("Invalid script URL"))?;
            if module {
                module_run(loader.module(url, &mut self.ctx)?, &mut self.ctx)?;
            } else {
                let script = loader.external(url)?;
                self.ctx.eval(
                    Source::from_bytes(&script.text).with_path(Path::new(script.location.as_str())),
                )?;
                self.ctx.run_jobs()?;
            }
        } else {
            let code = n.text();
            let src = Source::from_bytes(code.as_bytes()).with_path(Path::new(base.as_str()));
            if module {
                module_run(Module::parse(src, None, &mut self.ctx)?, &mut self.ctx)?;
            } else {
                self.ctx.eval(src)?;
                self.ctx.run_jobs()?;
            }
        }
        Ok(true)
    }
    pub fn snapshot(&mut self, follow: bool) -> Result<Snapshot, String> {
        if self.notice.is_none() {
            self.run_inserted_scripts();
        }
        let (live, targets) = if self.notice.is_none() {
            self.dom
                .click_targets(&mut self.ctx)
                .map_err(|e| e.to_string())?
        } else {
            Default::default()
        };
        self.actions.clear();
        // These attributes are only transport metadata. Never trust values supplied by the page.
        let marked = self.dom.tree.select("[data-gg-click]");
        for n in marked.nodes() {
            n.remove_attr("data-gg-click");
        }
        if live {
            self.actions.extend(
                self.dom
                    .tree
                    .root()
                    .descendants_it()
                    .filter(|n| {
                        n.is_element()
                            && (targets.contains(&n.id)
                                || n.has_name("button")
                                || (n.has_name("a") && n.has_attr("href"))
                                || n.attr_or("role", "").eq_ignore_ascii_case("button"))
                    })
                    .take(1024)
                    .map(|n| n.id),
            );
            for (index, id) in self.actions.iter().enumerate() {
                self.dom
                    .tree
                    .tree
                    .get(id)
                    .unwrap()
                    .set_attr("data-gg-click", &index.to_string());
            }
        }
        let html = self.dom.tree.html().to_string();
        for id in &self.actions {
            self.dom
                .tree
                .tree
                .get(id)
                .unwrap()
                .remove_attr("data-gg-click");
        }
        if html.len() > 4 * 1024 * 1024 {
            return Err("Превышен размер DOM".into());
        }
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        html.hash(&mut hash);
        let hash = hash.finish();
        let changed = self.last_markup.replace(hash) != Some(hash);
        let next_ms = self.jobs.next_ms();
        Ok(Snapshot {
            html: if changed { html } else { String::new() },
            changed,
            next_ms,
            live: live || next_ms.is_some(),
            executed: self.executed,
            errors: self.errors,
            follow,
            notice: self.notice.clone(),
        })
    }
    pub fn tick(&mut self) -> Result<Snapshot, String> {
        if self.jobs.tick(&mut self.ctx).is_err() {
            self.errors += 1;
        }
        self.snapshot(false)
    }

    pub fn click(&mut self, index: usize) -> Result<Snapshot, String> {
        let id = *self.actions.get(index).ok_or("Недоступный элемент")?;
        let cancelled = self
            .dom
            .dispatch("click", Some(id), true, &mut self.ctx)
            .unwrap_or_else(|_| {
                self.errors += 1;
                false
            });
        if self.ctx.run_jobs().is_err() {
            self.errors += 1;
        }
        self.snapshot(!cancelled)
    }
}
