//! Native Boa bindings backed by one HTML5 tree per browsing context.
use boa_engine::{
    Context, JsData, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
    js_string,
    object::{FunctionObjectBuilder, ObjectInitializer, builtins::JsArray},
    property::Attribute,
};
use boa_gc::{Finalize, Trace};
use dom_query::{Document, Matcher, NodeId, NodeRef, Selection};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

#[derive(Trace, Finalize, JsData)]
struct Element(#[unsafe_ignore_trace] NodeId);

pub(super) struct Dom {
    pub tree: Document,
    prototype: JsObject,
    wrappers: RefCell<HashMap<NodeId, JsObject>>,
    listeners: RefCell<Vec<(JsObject, String, JsObject)>>,
    ready: Cell<&'static str>,
    created_scripts: RefCell<Vec<NodeId>>,
    base: url::Url,
}

fn host(ctx: &Context) -> Rc<Dom> {
    ctx.get_data::<Rc<Dom>>().unwrap().clone()
}
fn id(value: &JsValue) -> JsResult<NodeId> {
    value
        .as_object()
        .and_then(|o| o.downcast_ref::<Element>().map(|n| n.0))
        .ok_or_else(|| {
            JsNativeError::typ()
                .with_message("Expected a DOM node")
                .into()
        })
}
fn argument(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    Ok(args
        .get(i)
        .cloned()
        .unwrap_or_default()
        .to_string(ctx)?
        .to_std_string_lossy())
}
fn string(s: impl AsRef<str>) -> JsValue {
    JsString::from(s.as_ref()).into()
}
fn opt_string(s: Option<impl AsRef<str>>) -> JsValue {
    s.map_or(JsValue::null(), string)
}

impl Dom {
    fn wrap(&self, id: NodeId) -> JsObject {
        self.wrappers
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| JsObject::from_proto_and_data(self.prototype.clone(), Element(id)))
            .clone()
    }
    fn node(&self, id: NodeId) -> NodeRef<'_> {
        self.tree.tree.get(&id).unwrap()
    }
    pub fn install(
        tree: Document,
        url: &str,
        base: url::Url,
        ctx: &mut Context,
    ) -> JsResult<Rc<Self>> {
        let mut proto = ObjectInitializer::new(ctx);
        for (name, len, func) in [
            (
                "querySelector",
                1,
                query as boa_engine::native_function::NativeFunctionPointer,
            ),
            ("querySelectorAll", 1, query_all),
            ("getAttribute", 1, get_attr),
            ("setAttribute", 2, set_attr),
            ("removeAttribute", 1, remove_attr),
            ("appendChild", 1, append),
            ("remove", 0, remove),
            ("addEventListener", 2, listen),
            ("removeEventListener", 2, unlisten),
        ] {
            proto.function(NativeFunction::from_fn_ptr(func), JsString::from(name), len);
        }
        let prototype = proto.build();
        for key in [
            "textContent",
            "innerText",
            "innerHTML",
            "id",
            "className",
            "tagName",
            "src",
            "href",
            "text",
            "type",
            "value",
            "integrity",
            "parentNode",
            "children",
        ] {
            let get = NativeFunction::from_copy_closure(move |this, _, ctx| {
                let dom = host(ctx);
                let n = dom.node(id(this)?);
                Ok(match key {
                    "textContent" | "innerText" | "text" => string(n.text()),
                    "innerHTML" => string(n.inner_html()),
                    "tagName" => opt_string(n.node_name().map(|s| s.to_ascii_uppercase())),
                    "parentNode" => n
                        .parent()
                        .map_or(JsValue::null(), |p| dom.wrap(p.id).into()),
                    "children" => JsArray::from_iter(
                        n.children_it(false)
                            .filter(|n| n.is_element())
                            .map(|n| dom.wrap(n.id).into()),
                        ctx,
                    )
                    .into(),
                    "href" | "src" => string(
                        n.attr(key)
                            .and_then(|v| dom.base.join(&v).ok())
                            .map(String::from)
                            .unwrap_or_default(),
                    ),
                    "className" => string(n.attr_or("class", "")),
                    _ => string(n.attr_or(key, "")),
                })
            });
            let set = NativeFunction::from_copy_closure(move |this, args, ctx| {
                let val = argument(args, 0, ctx)?;
                let dom = host(ctx);
                let n = dom.node(id(this)?);
                match key {
                    "textContent" | "innerText" | "text" => n.set_text(val),
                    "innerHTML" => n.set_html(val),
                    "id" | "src" | "href" | "type" | "value" | "integrity" => n.set_attr(key, &val),
                    "className" => n.set_attr("class", &val),
                    _ => {}
                }
                Ok(JsValue::undefined())
            });
            accessor(
                &prototype,
                key,
                get,
                matches!(
                    key,
                    "textContent"
                        | "innerText"
                        | "innerHTML"
                        | "id"
                        | "className"
                        | "text"
                        | "src"
                        | "href"
                        | "type"
                        | "value"
                        | "integrity"
                )
                .then_some(set),
                ctx,
            )?;
        }
        let dom = Rc::new(Self {
            tree,
            prototype,
            wrappers: Default::default(),
            listeners: Default::default(),
            ready: Cell::new("loading"),
            base,
            created_scripts: Default::default(),
        });
        ctx.insert_data(dom.clone());
        let doc = dom.wrap(dom.tree.root().id);
        for (name, func) in [
            (
                "getElementById",
                by_id as boa_engine::native_function::NativeFunctionPointer,
            ),
            ("createElement", create_element),
            ("createTextNode", create_text),
        ] {
            let f = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(func))
                .name(JsString::from(name))
                .length(1)
                .build();
            doc.set(JsString::from(name), f, true, ctx)?;
        }
        for (key, selector) in [
            ("body", "body"),
            ("head", "head"),
            ("documentElement", "html"),
        ] {
            accessor(
                &doc,
                key,
                NativeFunction::from_copy_closure(move |_, _, ctx| {
                    let dom = host(ctx);
                    Ok(dom
                        .tree
                        .select_single(selector)
                        .get(0)
                        .map_or(JsValue::null(), |n| dom.wrap(n.id).into()))
                }),
                None,
                ctx,
            )?;
        }
        accessor(
            &doc,
            "readyState",
            NativeFunction::from_copy_closure(|_, _, ctx| Ok(string(host(ctx).ready.get()))),
            None,
            ctx,
        )?;
        accessor(
            &doc,
            "title",
            NativeFunction::from_copy_closure(|_, _, ctx| {
                Ok(string(host(ctx).tree.select_single("title").text()))
            }),
            Some(NativeFunction::from_copy_closure(|_, args, ctx| {
                let title = argument(args, 0, ctx)?;
                let dom = host(ctx);
                let titles = dom.tree.select_single("head > title");
                if let Some(n) = titles.get(0) {
                    n.set_text(title);
                } else if let Some(head) = dom.tree.select_single("head").get(0) {
                    let n = dom.tree.tree.new_element("title");
                    n.set_text(title);
                    head.append_child(&n);
                }
                Ok(JsValue::undefined())
            })),
            ctx,
        )?;
        ctx.register_global_property(js_string!("document"), doc, Attribute::CONFIGURABLE)?;
        let global = ctx.global_object();
        for key in ["window", "self"] {
            ctx.register_global_property(
                JsString::from(key),
                global.clone(),
                Attribute::CONFIGURABLE,
            )?;
        }
        let ctor = global.get(js_string!("URL"), ctx)?.as_object().unwrap();
        let loc = ctor.construct(&[string(url)], None, ctx)?;
        ctx.register_global_property(js_string!("location"), loc, Attribute::CONFIGURABLE)?;
        ctx.register_global_builtin_callable(
            js_string!("addEventListener"),
            2,
            NativeFunction::from_fn_ptr(listen),
        )?;
        ctx.register_global_builtin_callable(
            js_string!("removeEventListener"),
            2,
            NativeFunction::from_fn_ptr(unlisten),
        )?;
        Ok(dom)
    }

    pub fn take_connected_scripts(&self) -> Vec<NodeId> {
        let root = self.tree.root().id;
        let mut ready = Vec::new();
        self.created_scripts.borrow_mut().retain(|id| {
            let node = self.node(*id);
            if (node.has_attr("src") || !node.text().is_empty())
                && node.ancestors_it(None).any(|p| p.id == root)
            {
                ready.push(*id);
                false
            } else {
                true
            }
        });
        ready
    }

    pub fn click_targets(&self, ctx: &mut Context) -> JsResult<(bool, HashSet<NodeId>)> {
        let objects: Vec<_> = self
            .wrappers
            .borrow()
            .iter()
            .map(|(id, obj)| (*id, obj.clone()))
            .collect();
        let mut targets = HashSet::new();
        let mut delegated = ctx
            .global_object()
            .get(js_string!("onclick"), ctx)?
            .is_callable();
        for (obj, name, _) in self.listeners.borrow().iter() {
            if name == "click" {
                if let Some(node) = obj.downcast_ref::<Element>() {
                    targets.insert(node.0);
                } else {
                    delegated = true;
                }
            }
        }
        for (id, obj) in objects {
            if obj.get(js_string!("onclick"), ctx)?.is_callable() {
                targets.insert(id);
            }
        }
        Ok((delegated || !targets.is_empty(), targets))
    }

    pub fn install_inline(&self, ctx: &mut Context) -> JsResult<()> {
        let ctor = ctx
            .global_object()
            .get(js_string!("Function"), ctx)?
            .as_object()
            .unwrap();
        for n in self.tree.select("[onclick]").nodes() {
            let code = n.attr_or("onclick", "");
            if let Ok(f) = ctor.construct(&[string("event"), string(code)], None, ctx) {
                self.wrap(n.id).set(js_string!("onclick"), f, true, ctx)?;
            }
        }
        if let Some(code) = self.tree.select_single("body[onload]").attr("onload")
            && let Ok(f) = ctor.construct(&[string("event"), string(code)], None, ctx)
        {
            ctx.global_object()
                .set(js_string!("onload"), f, true, ctx)?;
        }
        Ok(())
    }

    pub fn dispatch(
        &self,
        name: &'static str,
        target: Option<NodeId>,
        bubble: bool,
        ctx: &mut Context,
    ) -> JsResult<bool> {
        let global = ctx.global_object();
        let mut path = vec![];
        if let Some(n) = target {
            path.push(self.wrap(n));
            if bubble {
                path.extend(self.node(n).ancestors_it(None).map(|p| self.wrap(p.id)));
            }
        }
        if target.is_none() || bubble {
            path.push(global);
        }
        let mut prevented = false;
        // Store cancellation state on this event; handlers receive the same object throughout dispatch.
        let mut e = ObjectInitializer::new(ctx);
        e.property(js_string!("type"), string(name), Attribute::READONLY)
            .property(js_string!("target"), path[0].clone(), Attribute::READONLY)
            .property(js_string!("defaultPrevented"), false, Attribute::WRITABLE)
            .function(
                NativeFunction::from_copy_closure(|this, _, ctx| {
                    if let Some(obj) = this.as_object() {
                        obj.set(js_string!("defaultPrevented"), true, true, ctx)?;
                    }
                    Ok(JsValue::undefined())
                }),
                js_string!("preventDefault"),
                0,
            );
        let event = e.build();
        for current in path {
            event.set(js_string!("currentTarget"), current.clone(), true, ctx)?;
            let prop = current.get(JsString::from(format!("on{name}")), ctx)?;
            if let Some(f) = prop.as_callable()
                && f.call(&current.clone().into(), &[event.clone().into()], ctx)?
                    .as_boolean()
                    == Some(false)
            {
                prevented = true;
            }
            let callbacks: Vec<_> = self
                .listeners
                .borrow()
                .iter()
                .filter(|(o, k, _)| o == &current && k == name)
                .map(|(_, _, f)| f.clone())
                .collect();
            for callback in callbacks {
                callback.call(&current.clone().into(), &[event.clone().into()], ctx)?;
            }
        }
        Ok(prevented || event.get(js_string!("defaultPrevented"), ctx)?.to_boolean())
    }
    pub fn ready(&self, s: &'static str) {
        self.ready.set(s);
    }
}

fn accessor(
    obj: &JsObject,
    key: &str,
    get: NativeFunction,
    set: Option<NativeFunction>,
    ctx: &mut Context,
) -> JsResult<()> {
    use boa_engine::property::PropertyDescriptor;
    let getter = FunctionObjectBuilder::new(ctx.realm(), get).build();
    let setter = set.map(|f| FunctionObjectBuilder::new(ctx.realm(), f).length(1).build());
    obj.define_property_or_throw(
        JsString::from(key),
        PropertyDescriptor::builder()
            .get(getter)
            .maybe_set(setter)
            .enumerable(true)
            .configurable(true),
        ctx,
    )?;
    Ok(())
}
fn select(this: &JsValue, args: &[JsValue], ctx: &mut Context, all: bool) -> JsResult<JsValue> {
    let css = argument(args, 0, ctx)?;
    let matcher =
        Matcher::new(&css).map_err(|_| JsNativeError::syntax().with_message("Invalid selector"))?;
    let dom = host(ctx);
    let n = dom.node(id(this)?);
    let scope = Selection::from(n);
    let list = if all {
        scope.select_matcher(&matcher)
    } else {
        scope.select_single_matcher(&matcher)
    };
    if all {
        Ok(JsArray::from_iter(list.nodes().iter().map(|n| dom.wrap(n.id).into()), ctx).into())
    } else {
        Ok(list
            .get(0)
            .map_or(JsValue::null(), |n| dom.wrap(n.id).into()))
    }
}
fn query(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    select(this, args, ctx, false)
}
fn query_all(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    select(this, args, ctx, true)
}
fn by_id(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let name = argument(args, 0, ctx)?;
    let dom = host(ctx);
    Ok(dom
        .tree
        .root()
        .descendants_it()
        .find(|n| n.id_attr().is_some_and(|s| s.as_ref() == name))
        .map_or(JsValue::null(), |n| dom.wrap(n.id).into()))
}
fn create_element(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let name = argument(args, 0, ctx)?.to_ascii_lowercase();
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b':' | b'_'))
    {
        return Err(JsNativeError::typ().with_message("Invalid tag name").into());
    }
    let d = host(ctx);
    let id = d.tree.tree.new_element(&name).id;
    if name == "script" && d.created_scripts.borrow().len() < 128 {
        d.created_scripts.borrow_mut().push(id);
    }
    Ok(d.wrap(id).into())
}
fn create_text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = argument(args, 0, ctx)?;
    let d = host(ctx);
    Ok(d.wrap(d.tree.tree.new_text(s).id).into())
}
fn get_attr(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = argument(args, 0, ctx)?;
    Ok(opt_string(host(ctx).node(id(this)?).attr(&key)))
}
fn set_attr(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = argument(args, 0, ctx)?;
    let val = argument(args, 1, ctx)?;
    if key.is_empty()
        || key
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '/' | '='))
    {
        return Err(JsNativeError::typ()
            .with_message("Invalid attribute name")
            .into());
    }
    host(ctx).node(id(this)?).set_attr(&key, &val);
    Ok(JsValue::undefined())
}
fn remove_attr(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = argument(args, 0, ctx)?;
    host(ctx).node(id(this)?).remove_attr(&key);
    Ok(JsValue::undefined())
}
fn append(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let child = args
        .first()
        .ok_or_else(|| JsNativeError::typ().with_message("Expected child"))?;
    let (parent, child_id) = (id(this)?, id(child)?);
    let dom = host(ctx);
    let n = dom.node(parent);
    if parent == child_id || n.ancestors_it(None).any(|p| p.id == child_id) {
        return Err(JsNativeError::typ()
            .with_message("HierarchyRequestError")
            .into());
    }
    n.append_child(&dom.node(child_id));
    Ok(child.clone())
}
fn remove(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    host(ctx).node(id(this)?).remove_from_parent();
    Ok(JsValue::undefined())
}
fn listen(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let kind = argument(args, 0, ctx)?;
    if let Some(f) = args.get(1).and_then(JsValue::as_callable) {
        let key = (
            this.as_object().unwrap_or_else(|| ctx.global_object()),
            kind,
            f,
        );
        let d = host(ctx);
        let mut list = d.listeners.borrow_mut();
        if !list.contains(&key) {
            list.push(key);
        }
    }
    Ok(JsValue::undefined())
}
fn unlisten(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let kind = argument(args, 0, ctx)?;
    let obj = this.as_object().unwrap_or_else(|| ctx.global_object());
    if let Some(f) = args.get(1).and_then(JsValue::as_callable) {
        host(ctx)
            .listeners
            .borrow_mut()
            .retain(|v| v != &(obj.clone(), kind.clone(), f.clone()));
    }
    Ok(JsValue::undefined())
}
