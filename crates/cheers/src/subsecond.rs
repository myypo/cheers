//! Hot patching of a running app with `cargo cheers subsecond`.

#[cfg(all(feature = "subsecond", debug_assertions))]
use std::sync::Arc;
use std::{
    convert::Infallible,
    fmt::{self, Display},
    future::{Ready, ready},
    task::{Context, Poll},
};

use axum::{
    Router,
    extract::Request,
    response::Response,
    routing::future::RouteFuture,
    serve::{IncomingStream, Listener},
};
use tower::Service;

/// Returns whether this build can be hot patched, which needs the `subsecond` feature and debug
/// assertions.
#[inline]
#[must_use]
pub const fn enabled() -> bool {
    cfg!(all(feature = "subsecond", debug_assertions))
}

/// Creates the app's router with `build`, and again after each hot patch.
///
/// Without this, `cargo cheers subsecond` can't show changes: a running router keeps calling the
/// handlers it was created with. Outside of `cargo cheers subsecond` this only calls `build` once.
///
/// `build` has to be a function, or a closure that captures nothing. Whatever has to outlive a
/// patch, such as a database pool, goes into `state`. If `build` fails after a patch, the app prints
/// the error and keeps the previous router.
///
/// Restart the app after changing the type of `state`, or a type inside it: the new code would
/// misread the values that the old code created, which can crash the app. Cheers only notices when
/// the size of `state` itself changes, and then keeps the previous router.
///
/// Responses that were already streaming when the patch arrived continue with the old code.
///
/// # Example
///
/// ```
/// use axum::{Router, routing::get};
/// use cheers::{Rendered, prelude::*};
///
/// #[derive(Clone)]
/// struct Ctx;
///
/// async fn hall() -> Rendered<String> {
///     html! { h1 { "The Deep Halls" } }.render()
/// }
///
/// fn app(ctx: Ctx) -> Result<Router, cheers::router::Error> {
///     let router = cheers::router::new(
///         Router::new().route("/", get(hall)),
///         cheers::router::Config::default(),
///     )?;
///     Ok(router.with_state(ctx))
/// }
///
/// # async fn serve() -> Result<(), Box<dyn std::error::Error>> {
/// let app = cheers::subsecond::router(Ctx, app)?;
/// let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
/// axum::serve(listener, app).await?;
/// # Ok(())
/// # }
/// ```
pub fn router<S, E, F>(state: S, build: F) -> Result<HotRouter, E>
where
    S: Clone + Send + Sync + 'static,
    E: Display,
    F: Fn(S) -> Result<Router, E> + Copy + Send + Sync + 'static,
{
    const {
        assert!(
            size_of::<F>() == 0,
            "pass a function or a closure that captures nothing, and what it needs as the state"
        );
    }

    #[cfg(all(feature = "subsecond", debug_assertions))]
    return hot::router(state, build);
    #[cfg(not(all(feature = "subsecond", debug_assertions)))]
    build(state).map(HotRouter)
}

/// The app's latest router, created by [`router`].
///
/// Pass it to [`axum::serve()`], or call [`axum::ServiceExt`] methods on it. Routes, fallbacks and
/// layers belong in the function that builds the router.
#[derive(Clone)]
pub struct HotRouter(
    #[cfg(all(feature = "subsecond", debug_assertions))] Arc<dyn Fn() -> Router + Send + Sync>,
    #[cfg(not(all(feature = "subsecond", debug_assertions)))] Router,
);

impl fmt::Debug for HotRouter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HotRouter").finish_non_exhaustive()
    }
}

impl Service<Request> for HotRouter {
    type Response = Response;
    type Error = Infallible;
    type Future = RouteFuture<Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        // Like `Router`, which is always ready.
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request) -> Self::Future {
        #[cfg(all(feature = "subsecond", debug_assertions))]
        return (self.0)().call(req);
        #[cfg(not(all(feature = "subsecond", debug_assertions)))]
        self.0.call(req)
    }
}

impl<L: Listener> Service<IncomingStream<'_, L>> for HotRouter {
    type Response = Self;
    type Error = Infallible;
    type Future = Ready<Result<Self, Infallible>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _: IncomingStream<'_, L>) -> Self::Future {
        ready(Ok(self.clone()))
    }
}

#[cfg(all(feature = "subsecond", debug_assertions))]
pub(crate) mod hot {
    use std::{
        alloc::Layout,
        fmt::Display,
        panic::{AssertUnwindSafe, catch_unwind},
        sync::{
            Arc, Mutex, PoisonError,
            atomic::{AtomicBool, Ordering},
        },
    };

    use axum::Router;
    use dioxus_devtools::subsecond::{HotFn, HotFnPtr, register_handler};

    static ROUTER_IS_HOT: AtomicBool = AtomicBool::new(false);

    /// Applies the patches of the devserver that runs this process, if there is one, and calls
    /// `on_patch` after each.
    pub(crate) fn connect(on_patch: fn()) {
        // Registered before connecting so that a fast first patch isn't missed.
        register_handler(Arc::new(move || {
            if !ROUTER_IS_HOT.load(Ordering::Relaxed) {
                eprintln!(
                    "Cheers can't show this change: create the app's router with \
                     `cheers::subsecond::router`"
                );
            }
            on_patch();
        }));
        dioxus_devtools::connect_subsecond();
    }

    struct Current {
        router: Router,
        /// The address of the `build` that `router` was last attempted with.
        build: HotFnPtr,
    }

    pub(super) fn router<S, E, F>(state: S, build: F) -> Result<super::HotRouter, E>
    where
        S: Clone + Send + Sync + 'static,
        E: Display,
        F: Fn(S) -> Result<Router, E> + Copy + Send + Sync + 'static,
    {
        ROUTER_IS_HOT.store(true, Ordering::Relaxed);
        // Taken first, so that a patch that arrives while the router is built isn't missed.
        let address = HotFn::current(build).ptr_address();
        let current = Mutex::new(Current {
            router: build(state.clone())?,
            build: address,
        });

        Ok(super::HotRouter(Arc::new(move || {
            let mut current = current.lock().unwrap_or_else(PoisonError::into_inner);
            let latest = HotFn::current(build).ptr_address();
            if current.build != latest {
                current.build = latest;
                match rebuild(&state, build) {
                    Ok(router) => current.router = router,
                    Err(e) => eprintln!("Cheers keeps the previous router: {e}"),
                }
            }
            current.router.clone()
        })))
    }

    fn rebuild<S, E, F>(state: &S, build: F) -> Result<Router, String>
    where
        S: Clone + 'static,
        E: Display,
        F: Fn(S) -> Result<Router, E> + Copy,
    {
        // Catches only some of the changes that make the new code misread the state.
        if HotFn::current(Layout::new::<S>).call(()) != Layout::new::<S>() {
            return Err("the type of the state changed, which needs a restart".to_owned());
        }
        catch_unwind(AssertUnwindSafe(|| {
            HotFn::current(build).call((state.clone(),))
        }))
        .map_err(|_| "creating the new one panicked".to_owned())?
        .map_err(|e| e.to_string())
    }
}
