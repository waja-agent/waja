//! Typed hook points: the port of `a0lite/core/extensions.py`.
//!
//! A module declares a point as a const and calls its own main function through it. Plugins add
//! `before`, `after` and `wrap` hooks once, at boot, through [`Setup`]. A call snapshots its hooks
//! out of the registry before anything runs, so a hook may call any point again, the same one too.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;
use waja_util::{Error, Result};

use crate::app::App;

/// A unit that adds hooks: a module of `ext`, or a plugin.
pub struct Plugin {
    pub id: &'static str,
    pub setup: fn(&mut Setup) -> Result<()>,
}

/// Free space for the hooks of one call; it lives as long as the call.
pub type Extras = serde_json::Map<String, serde_json::Value>;

/// A hook point of a sync main function. It takes sync hooks only.
pub struct Point<A, R> {
    name: &'static str,
    kind: PhantomData<fn(A) -> R>,
}

/// A hook point of an async main function. It takes sync and async hooks, in one order.
pub struct AsyncPoint<A, R> {
    name: &'static str,
    kind: PhantomData<fn(A) -> R>,
}

impl<A, R> Point<A, R> {
    pub const fn new(name: &'static str) -> Self {
        Point {
            name,
            kind: PhantomData,
        }
    }
}

impl<A, R> AsyncPoint<A, R> {
    pub const fn new(name: &'static str) -> Self {
        AsyncPoint {
            name,
            kind: PhantomData,
        }
    }
}

/// A point that takes `before` and `after` hooks: [`Point`] or [`AsyncPoint`].
pub trait Target {
    type Args: 'static;
    type Ret: 'static;
    fn name(&self) -> &'static str;
}

impl<A: 'static, R: 'static> Target for Point<A, R> {
    type Args = A;
    type Ret = R;
    fn name(&self) -> &'static str {
        self.name
    }
}

impl<A: 'static, R: 'static> Target for AsyncPoint<A, R> {
    type Args = A;
    type Ret = R;
    fn name(&self) -> &'static str {
        self.name
    }
}

/// One call of a point, handed to each of its hooks to inspect and change.
pub struct Call<'f, A, R> {
    /// Change in a before-hook to alter the input.
    pub args: A,
    /// Set in a before-hook to skip the main function; change in an after-hook to alter the output.
    pub result: Option<R>,
    /// What the main function returned as `Err`, an interruption too. Set it to fail the call,
    /// clear it in an after-hook to swallow the error.
    pub error: Option<Error>,
    pub extras: Extras,
    func: Func<'f, A, R>,
}

/// The main function of a call.
enum Func<'f, A, R> {
    Sync(&'f dyn Fn(&App, A) -> Result<R>),
    /// Holds the `App` it was called on.
    Async(Box<dyn Fn(A) -> LocalBoxFuture<'f, Result<R>> + 'f>),
}

impl<A: Clone, R> Call<'_, A, R> {
    /// Runs the main function of a [`Point`] alone, without any hook.
    ///
    /// # Panics
    /// On a call of an [`AsyncPoint`]; use [`Call::rerun_async`] there.
    pub fn rerun(&self, app: &App, args: A) -> Result<R> {
        match &self.func {
            Func::Sync(func) => func(app, args),
            Func::Async(_) => panic!("Call::rerun on an async point: use rerun_async"),
        }
    }

    /// Runs the main function alone, without any hook. The main function of an [`AsyncPoint`]
    /// runs on the `App` it was called on.
    pub fn rerun_async<'a>(&'a self, app: &'a App, args: A) -> LocalBoxFuture<'a, Result<R>> {
        match &self.func {
            Func::Sync(func) => {
                let result = func(app, args);
                Box::pin(async move { result })
            }
            Func::Async(func) => func(args),
        }
    }
}

type SyncSide<A, R> = dyn Fn(&App, &mut Call<'_, A, R>) -> Result<()>;
type SyncWrap<A, R> = dyn Fn(&App, &mut Call<'_, A, R>, Next<A, R>) -> Result<R>;

/// An async before- or after-hook.
pub type AsyncHook<A, R> = for<'a> fn(&'a App, &'a mut Call<'_, A, R>) -> LocalBoxFuture<'a, Result<()>>;
/// An async wrap: it runs the inner layers with `next.run(app, call).await`.
pub type AsyncWrap<A, R> =
    for<'a> fn(&'a App, &'a mut Call<'_, A, R>, AsyncNext<'a, A, R>) -> LocalBoxFuture<'a, Result<R>>;

enum Side<A, R> {
    Sync(Rc<SyncSide<A, R>>),
    Async(AsyncHook<A, R>),
}

enum Wrap<A, R> {
    Sync(Rc<SyncWrap<A, R>>),
    Async(AsyncWrap<A, R>),
}

impl<A, R> Clone for Side<A, R> {
    fn clone(&self) -> Self {
        match self {
            Side::Sync(f) => Side::Sync(f.clone()),
            Side::Async(f) => Side::Async(*f),
        }
    }
}

impl<A, R> Clone for Wrap<A, R> {
    fn clone(&self) -> Self {
        match self {
            Wrap::Sync(f) => Wrap::Sync(f.clone()),
            Wrap::Async(f) => Wrap::Async(*f),
        }
    }
}

/// The hooks of one point, each list sorted by order, equal orders in registration order.
struct Hooks<A, R> {
    before: Vec<(i32, Side<A, R>)>,
    after: Vec<(i32, Side<A, R>)>,
    wrap: Vec<(i32, Wrap<A, R>)>,
}

impl<A, R> Default for Hooks<A, R> {
    fn default() -> Self {
        Hooks {
            before: Vec::new(),
            after: Vec::new(),
            wrap: Vec::new(),
        }
    }
}

impl<A, R> Clone for Hooks<A, R> {
    fn clone(&self) -> Self {
        Hooks {
            before: self.before.clone(),
            after: self.after.clone(),
            wrap: self.wrap.clone(),
        }
    }
}

fn insert<T>(list: &mut Vec<(i32, T)>, order: i32, item: T) {
    let at = list.partition_point(|(o, _)| *o <= order); // after equal orders: registration order
    list.insert(at, (order, item));
}

type Table = HashMap<&'static str, Rc<dyn Any>>;
/// One hook a `setup` adds, applied to the table once the setup succeeds.
type Pending = Box<dyn FnOnce(&mut Table)>;

/// Point name to its `Rc<Hooks<A, R>>`. Filled at boot, then sealed.
#[derive(Default)]
pub(crate) struct Registry {
    table: RefCell<Table>,
    sealed: Cell<bool>,
}

impl Registry {
    fn hooks<A: 'static, R: 'static>(&self, name: &'static str) -> Rc<Hooks<A, R>> {
        let found = self.table.borrow().get(name).cloned();
        found.map_or_else(|| Rc::new(Hooks::default()), |hooks| downcast(name, hooks))
    }

    pub(crate) fn seal(&self) {
        self.sealed.set(true);
    }

    pub(crate) fn register(&self, app: &App, plugin: &Plugin) -> bool {
        assert!(
            !self.sealed.get(),
            "hook registry is sealed: plugin {} registers too late",
            plugin.id
        );
        let mut setup = Setup {
            app,
            pending: Vec::new(),
        };
        let failure = match catch_unwind(AssertUnwindSafe(|| (plugin.setup)(&mut setup))) {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(panic) => Some(panic_message(panic.as_ref())),
        };
        match failure {
            None => {
                let mut table = self.table.borrow_mut();
                for add in setup.pending {
                    add(&mut table);
                }
                true
            }
            Some(why) => {
                app.stderr()
                    .write(&format!("waja: plugin {} failed to load: {why}\n", plugin.id));
                false
            }
        }
    }
}

fn downcast<A: 'static, R: 'static>(name: &str, hooks: Rc<dyn Any>) -> Rc<Hooks<A, R>> {
    hooks
        .downcast()
        .unwrap_or_else(|_| panic!("hook point {name} is declared with two different types"))
}

fn panic_message(panic: &(dyn Any + Send)) -> String {
    if let Some(text) = panic.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        "panic".to_string()
    }
}

/// What a plugin's `setup` gets: the `App`, and the means to add hooks. Hooks are added to the
/// registry only when `setup` succeeds.
pub struct Setup<'a> {
    app: &'a App,
    pending: Vec<Pending>,
}

impl Setup<'_> {
    pub fn app(&self) -> &App {
        self.app
    }

    fn add<A: 'static, R: 'static>(&mut self, name: &'static str, edit: impl FnOnce(&mut Hooks<A, R>) + 'static) {
        self.pending.push(Box::new(move |table: &mut Table| {
            let mut hooks = match table.get(name) {
                Some(found) => (*downcast::<A, R>(name, found.clone())).clone(),
                None => Hooks::default(),
            };
            edit(&mut hooks);
            table.insert(name, Rc::new(hooks));
        }));
    }

    pub fn before<T: Target>(
        &mut self,
        p: &T,
        order: i32,
        f: impl Fn(&App, &mut Call<'_, T::Args, T::Ret>) -> Result<()> + 'static,
    ) {
        let side = Side::Sync(Rc::new(f));
        self.add(p.name(), move |hooks| insert(&mut hooks.before, order, side));
    }

    pub fn after<T: Target>(
        &mut self,
        p: &T,
        order: i32,
        f: impl Fn(&App, &mut Call<'_, T::Args, T::Ret>) -> Result<()> + 'static,
    ) {
        let side = Side::Sync(Rc::new(f));
        self.add(p.name(), move |hooks| insert(&mut hooks.after, order, side));
    }

    pub fn wrap<A: 'static, R: 'static>(
        &mut self,
        p: &Point<A, R>,
        order: i32,
        f: impl Fn(&App, &mut Call<'_, A, R>, Next<A, R>) -> Result<R> + 'static,
    ) {
        let wrap = Wrap::Sync(Rc::new(f));
        self.add(p.name, move |hooks| insert(&mut hooks.wrap, order, wrap));
    }

    pub fn before_async<A: 'static, R: 'static>(&mut self, p: &AsyncPoint<A, R>, order: i32, f: AsyncHook<A, R>) {
        self.add(p.name, move |hooks| insert(&mut hooks.before, order, Side::Async(f)));
    }

    pub fn after_async<A: 'static, R: 'static>(&mut self, p: &AsyncPoint<A, R>, order: i32, f: AsyncHook<A, R>) {
        self.add(p.name, move |hooks| insert(&mut hooks.after, order, Side::Async(f)));
    }

    pub fn wrap_async<A: 'static, R: 'static>(&mut self, p: &AsyncPoint<A, R>, order: i32, f: AsyncWrap<A, R>) {
        self.add(p.name, move |hooks| insert(&mut hooks.wrap, order, Wrap::Async(f)));
    }
}

/// The layers inside a sync wrap. `run` runs them once; it may be called again.
pub struct Next<A, R> {
    hooks: Rc<Hooks<A, R>>,
    index: usize,
}

impl<A: Clone + 'static, R: Default + 'static> Next<A, R> {
    pub fn run(&self, app: &App, call: &mut Call<'_, A, R>) -> Result<R> {
        run_layer(&self.hooks, self.index, app, call)
    }
}

/// The layers inside an async wrap. `run` runs them once; it may be called again.
pub struct AsyncNext<'a, A, R> {
    hooks: &'a Hooks<A, R>,
    index: usize,
}

impl<A: Clone + 'static, R: Default + 'static> AsyncNext<'_, A, R> {
    pub fn run<'b>(&'b self, app: &'b App, call: &'b mut Call<'_, A, R>) -> LocalBoxFuture<'b, Result<R>> {
        run_async_layer(self.hooks, self.index, app, call)
    }
}

impl<A: Clone + 'static, R: Default + 'static> Point<A, R> {
    /// Runs `body` with this point's hooks around it.
    pub fn call(&self, app: &App, args: A, body: impl Fn(&App, A) -> Result<R>) -> Result<R> {
        let hooks = app.registry().hooks::<A, R>(self.name);
        let mut call = Call {
            args,
            result: None,
            error: None,
            extras: Extras::new(),
            func: Func::Sync(&body),
        };
        run_layer(&hooks, 0, app, &mut call)
    }
}

impl<A: Clone + 'static, R: Default + 'static> AsyncPoint<A, R> {
    /// Runs `body` with this point's hooks around it.
    pub async fn call<'a>(
        &self,
        app: &'a App,
        args: A,
        body: impl Fn(&'a App, A) -> LocalBoxFuture<'a, Result<R>> + 'a,
    ) -> Result<R> {
        let hooks = app.registry().hooks::<A, R>(self.name);
        let func = Func::Async(Box::new(move |args| body(app, args)));
        let mut call = Call {
            args,
            result: None,
            error: None,
            extras: Extras::new(),
            func,
        };
        run_async_layer(&hooks, 0, app, &mut call).await
    }
}

/// Wrap `index` around the layers inside it; past the last wrap, the call itself.
fn run_layer<A: Clone + 'static, R: Default + 'static>(
    hooks: &Rc<Hooks<A, R>>,
    index: usize,
    app: &App,
    call: &mut Call<'_, A, R>,
) -> Result<R> {
    match hooks.wrap.get(index) {
        Some((_, Wrap::Sync(wrap))) => wrap(
            app,
            call,
            Next {
                hooks: hooks.clone(),
                index: index + 1,
            },
        ),
        Some((_, Wrap::Async(_))) => unreachable!("an async wrap on a sync point"),
        None => {
            call.result = None; // anew, for a wrap that runs its inner layers again
            call.error = None;
            for (_, side) in &hooks.before {
                sync_side(side)(app, call)?;
            }
            if let Some(error) = call.error.take() {
                return Err(error);
            }
            if call.result.is_none() {
                match call.rerun(app, call.args.clone()) {
                    Ok(result) => call.result = Some(result),
                    Err(Error::Exit(code)) => return Err(Error::Exit(code)),
                    Err(error) => call.error = Some(error),
                }
            }
            for (_, side) in &hooks.after {
                sync_side(side)(app, call)?;
            }
            finish(call)
        }
    }
}

fn sync_side<A, R>(side: &Side<A, R>) -> &SyncSide<A, R> {
    match side {
        Side::Sync(f) => f.as_ref(),
        Side::Async(_) => unreachable!("an async hook on a sync point"),
    }
}

fn run_async_layer<'b, A: Clone + 'static, R: Default + 'static>(
    hooks: &'b Hooks<A, R>,
    index: usize,
    app: &'b App,
    call: &'b mut Call<'_, A, R>,
) -> LocalBoxFuture<'b, Result<R>> {
    Box::pin(async move {
        match hooks.wrap.get(index) {
            Some((_, Wrap::Async(wrap))) => {
                wrap(
                    app,
                    call,
                    AsyncNext {
                        hooks,
                        index: index + 1,
                    },
                )
                .await
            }
            Some((_, Wrap::Sync(_))) => unreachable!("a sync wrap on an async point"),
            None => {
                call.result = None; // anew, for a wrap that runs its inner layers again
                call.error = None;
                for (_, side) in &hooks.before {
                    run_side(side, app, call).await?;
                }
                if let Some(error) = call.error.take() {
                    return Err(error);
                }
                if call.result.is_none() {
                    let pending = call.rerun_async(app, call.args.clone());
                    match pending.await {
                        Ok(result) => call.result = Some(result),
                        Err(Error::Exit(code)) => return Err(Error::Exit(code)),
                        Err(error) => call.error = Some(error),
                    }
                }
                for (_, side) in &hooks.after {
                    run_side(side, app, call).await?;
                }
                finish(call)
            }
        }
    })
}

async fn run_side<A, R>(side: &Side<A, R>, app: &App, call: &mut Call<'_, A, R>) -> Result<()> {
    match side {
        Side::Sync(f) => f(app, call),
        Side::Async(f) => f(app, call).await,
    }
}

/// How the call ends: its error if one is left, else its result or the default.
fn finish<A, R: Default>(call: &mut Call<'_, A, R>) -> Result<R> {
    match call.error.take() {
        Some(error) => Err(error),
        None => Ok(call.result.take().unwrap_or_default()),
    }
}
