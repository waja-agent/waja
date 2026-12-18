//! Port of `tests/test_core.py::ExtensionsTest`, plus the Rust-only contracts of the registry.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use waja_core::testing::{World, run};
use waja_core::{App, AsyncPoint, Plugin, Point, Setup};
use waja_util::{Cancel, Error, Result};

const GREET: Point<String, String> = Point::new("tests.greet");
const AGREET: AsyncPoint<String, String> = AsyncPoint::new("tests.agreet");
const ASLEEP: AsyncPoint<(), ()> = AsyncPoint::new("tests.asleep");
const FAIL: Point<(), String> = Point::new("tests.fail");
const EXIT: Point<(), ()> = Point::new("tests.exit");

fn greet(app: &App, name: &str) -> Result<String> {
    GREET.call(app, name.to_string(), |_, name| Ok(format!("hello {name}")))
}

async fn agreet(app: &App, name: &str) -> Result<String> {
    AGREET
        .call(app, name.to_string(), |_, name| {
            Box::pin(async move { Ok(format!("hello {name}")) })
        })
        .await
}

fn fail(app: &App) -> Result<String> {
    FAIL.call(app, (), |_, ()| Err(Error::Runtime("original".into())))
}

/// What the hooks of a test saw, in order.
#[derive(Default)]
struct Seen(RefCell<Vec<String>>);

fn note(app: &App, tag: impl Into<String>) {
    app.state::<Seen>().0.borrow_mut().push(tag.into());
}

fn noted(app: &App, tag: &str) -> Result<()> {
    note(app, tag);
    Ok(())
}

fn seen(app: &App) -> Vec<String> {
    app.state::<Seen>().0.borrow().clone()
}

fn start(world: &World) -> Rc<App> {
    App::new(world.boot())
}

fn load(app: &App, setup: fn(&mut Setup) -> Result<()>) {
    assert!(app.register(&Plugin {
        id: "tests/plugin",
        setup
    }));
}

#[test]
fn test_plain_call() {
    let world = World::new();
    let app = start(&world);
    assert_eq!(greet(&app, "a").unwrap(), "hello a");
}

#[test]
fn test_extras_carry_data_between_the_extensions_of_one_call() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.before(&GREET, 0, |_, call| {
            call.extras.insert("test.note".into(), call.args.clone().into());
            Ok(())
        });
        s.after(&GREET, 0, |app, call| {
            note(app, serde_json::Value::Object(call.extras.clone()).to_string());
            Ok(())
        });
        Ok(())
    });
    greet(&app, "a").unwrap();
    greet(&app, "b").unwrap();
    assert_eq!(seen(&app), [r#"{"test.note":"a"}"#, r#"{"test.note":"b"}"#]); // a fresh map per call
}

#[test]
fn test_before_changes_input_after_changes_output() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.before(&GREET, 0, |_, call| {
            call.args = "b".into();
            Ok(())
        });
        s.after(&GREET, 0, |_, call| {
            if let Some(result) = &mut call.result {
                result.push('!');
            }
            Ok(())
        });
        Ok(())
    });
    assert_eq!(greet(&app, "a").unwrap(), "hello b!");
}

#[test]
fn test_side_then_order_then_load_order() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.after(&GREET, 5, |app, _| noted(app, "a5"));
        s.after(&GREET, -9, |app, _| noted(app, "a-9"));
        s.before(&GREET, 5, |app, _| noted(app, "b5"));
        s.before(&GREET, 0, |app, _| noted(app, "b0"));
        s.after(&GREET, 0, |app, _| noted(app, "a0 first"));
        s.after(&GREET, 0, |app, _| noted(app, "a0 second"));
        Ok(())
    });
    greet(&app, "a").unwrap();
    assert_eq!(seen(&app), ["b0", "b5", "a-9", "a0 first", "a0 second", "a5"]);
}

#[test]
fn test_result_set_before_skips_original() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.before(&FAIL, 0, |_, call| {
            call.result = Some("skipped".into());
            Ok(())
        });
        Ok(())
    });
    assert_eq!(fail(&app).unwrap(), "skipped");
}

#[test]
fn test_exception_can_be_swallowed_or_raised() {
    let world = World::new();
    let app = start(&world);
    assert!(matches!(fail(&app), Err(Error::Runtime(m)) if m == "original"));
    load(&app, |s| {
        s.after(&FAIL, 0, |_, call| {
            call.error = None;
            Ok(())
        });
        Ok(())
    });
    assert_eq!(fail(&app).unwrap(), ""); // the default of the return type, as Python's None
    load(&app, |s| {
        s.before(&GREET, 0, |_, call| {
            call.error = Some(Error::Lookup("stop".into()));
            Ok(())
        });
        Ok(())
    });
    assert!(matches!(greet(&app, "a"), Err(Error::Lookup(m)) if m == "stop"));
}

#[test]
fn test_async_function_takes_sync_and_async_extensions() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.after_async(&AGREET, 0, |_, call| {
            Box::pin(async move {
                call.result = call.result.take().map(|r| r.to_uppercase());
                Ok(())
            })
        });
        s.after(&AGREET, 0, |_, call| {
            if let Some(result) = &mut call.result {
                result.push('!');
            }
            Ok(())
        });
        Ok(())
    });
    assert_eq!(run(agreet(&app, "a")).unwrap(), "HELLO A!");
}

#[test]
fn test_wrap_runs_around_the_function_and_its_extensions() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.wrap(&GREET, 1, |app, call, next| Ok(next.run(app, call)? + "!"));
        s.wrap(&GREET, 0, |app, call, next| {
            note(app, "outer in");
            let result = next.run(app, call);
            note(app, "outer out"); // also when an extension failed
            result
        });
        s.before(&GREET, 0, |app, _| noted(app, "before"));
        s.after(&GREET, 0, |_, call| {
            call.result = call.result.take().map(|r| r.to_uppercase());
            Ok(())
        });
        Ok(())
    });
    assert_eq!(greet(&app, "a").unwrap(), "HELLO A!");
    assert_eq!(seen(&app), ["outer in", "before", "outer out"]);
    load(&app, |s| {
        s.before(&GREET, 0, |_, _| Err(Error::Runtime("division by zero".into())));
        Ok(())
    });
    assert!(matches!(greet(&app, "a"), Err(Error::Runtime(m)) if m == "division by zero"));
    assert_eq!(seen(&app).last().unwrap(), "outer out");
}

#[test]
fn test_wrap_of_an_async_function_may_proceed_again() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.wrap_async(&AGREET, 0, |app, call, next| {
            Box::pin(async move {
                let first = next.run(app, call).await?;
                let second = next.run(app, call).await?;
                Ok(first + &second)
            })
        });
        Ok(())
    });
    assert_eq!(run(agreet(&app, "a")).unwrap(), "hello ahello a");
}

#[test]
fn test_async_extensions_see_an_interruption() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.after(&ASLEEP, 0, |app, call| {
            note(app, format!("{:?}", call.error));
            Ok(())
        });
        Ok(())
    });
    let cancel = Cancel::new();
    let asleep = ASLEEP.call(&app, (), |_, ()| {
        let cancel = cancel.clone();
        Box::pin(async move {
            tokio::select! {
                () = cancel.cancelled() => Err(Error::Interrupted { partial: None }),
                () = tokio::time::sleep(std::time::Duration::from_secs(10)) => Ok(()),
            }
        })
    });
    let interrupt = async {
        tokio::task::yield_now().await;
        cancel.cancel();
    };
    let (result, ()) = run(async { tokio::join!(asleep, interrupt) });
    assert!(matches!(result, Err(Error::Interrupted { partial: None }))); // it is returned again behind the extensions
    assert_eq!(seen(&app), ["Some(Interrupted { partial: None })"]);
}

#[test]
fn rerun_calls_the_function_without_its_hooks() {
    #[derive(Default)]
    struct Befores(Cell<u32>);
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.before(&GREET, 0, |app, _| {
            let count = app.state::<Befores>();
            count.0.set(count.0.get() + 1);
            Ok(())
        });
        s.after(&GREET, 0, |app, call| {
            note(app, call.rerun(app, "b".into())?);
            Ok(())
        });
        Ok(())
    });
    assert_eq!(greet(&app, "a").unwrap(), "hello a");
    assert_eq!(seen(&app), ["hello b"]);
    assert_eq!(app.state::<Befores>().0.get(), 1);
}

#[test]
fn exit_skips_the_after_hooks() {
    let world = World::new();
    let app = start(&world);
    load(&app, |s| {
        s.after(&EXIT, 0, |app, _| noted(app, "after"));
        Ok(())
    });
    let result = EXIT.call(&app, (), |_, ()| Err(Error::Exit(3)));
    assert!(matches!(result, Err(Error::Exit(3))));
    assert!(seen(&app).is_empty());
}

#[test]
fn a_plugin_that_fails_brings_no_hooks() {
    let world = World::new();
    let app = start(&world);
    let loaded = app.register(&Plugin {
        id: "tests/broken",
        setup: |s| {
            s.before(&GREET, 0, |app, _| noted(app, "before"));
            Err(Error::Runtime("no config".into()))
        },
    });
    assert!(!loaded);
    assert_eq!(greet(&app, "a").unwrap(), "hello a");
    assert!(seen(&app).is_empty());
    let err = world.err.text();
    assert!(err.contains("tests/broken") && err.contains("no config"), "{err}");
}

#[test]
fn a_plugin_that_panics_is_reported_and_the_next_one_loads() {
    let world = World::new();
    let app = start(&world);
    let loaded = app.register(&Plugin {
        id: "tests/panics",
        setup: |s| {
            s.before(&GREET, 0, |app, _| noted(app, "panicked plugin"));
            panic!("setup exploded");
        },
    });
    assert!(!loaded);
    let err = world.err.text();
    assert!(err.contains("tests/panics") && err.contains("setup exploded"), "{err}");
    let loaded = app.register(&Plugin {
        id: "tests/next",
        setup: |s| {
            s.before(&GREET, 0, |app, _| noted(app, "next plugin"));
            Ok(())
        },
    });
    assert!(loaded);
    greet(&app, "a").unwrap();
    assert_eq!(seen(&app), ["next plugin"]);
}

#[test]
#[should_panic(expected = "sealed")]
fn registering_after_seal_panics() {
    let world = World::new();
    let app = start(&world);
    app.seal();
    app.register(&Plugin {
        id: "tests/late",
        setup: |_| Ok(()),
    });
}
