//! Boot: one `App` with every module and plugin registered, in a fixed order.

use std::rc::Rc;

use waja_util::Result;

use crate::app::{App, Boot};
use crate::hooks::{Plugin, Point, Setup};
use crate::{assets, config, kernel, paths, plugins};

/// Applies launch settings before plugins are selected; returns the arguments it leaves.
pub const CONFIGURE: Point<Vec<String>, Vec<String>> = Point::new("core.extensions.configure");

/// What the program is made of: the modules, then the built-in plugins, each in registration order.
pub struct Table {
    pub modules: &'static [Plugin],
    pub plugins: &'static [Plugin],
}

/// The hooks of core itself: the `.env` files join the environment before anything runs.
const CORE: Plugin = Plugin {
    id: "core",
    setup: |setup| {
        setup.before(&kernel::RUN, 0, |app, _| config::load_env(app));
        Ok(())
    },
};

/// The program: the config of the user at its place, the installation, then core, the modules, the launch settings, the plugins that
/// are on, and `extra` last (id `test`). A failing setup is skipped and reported; broken plugin
/// toggles fail the boot.
pub fn boot(boot: Boot, table: &Table, extra: Option<fn(&mut Setup) -> Result<()>>) -> Result<Rc<App>> {
    let app = App::new(boot);
    paths::settle(&app);
    assets::materialize(&app)?;
    app.register(&CORE);
    for module in table.modules {
        app.register(module);
    }
    let rest = CONFIGURE.call(&app, app.argv(), |_, argv| Ok(argv))?;
    app.set_argv(rest);
    plugins::set_loaded(&app, plugins::enabled(&app)?);
    for plugin in table.plugins {
        if plugins::on(&app, plugin.id)? {
            app.register(plugin);
        }
    }
    if let Some(setup) = extra {
        app.register(&Plugin { id: "test", setup });
    }
    app.seal();
    Ok(app)
}
