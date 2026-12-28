//! `scan`: looks for every cache and prints what it finds. Only reads. When a
//! folder is named it leaves that to [`projects`].

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use desilt_core::ports::{DisplaySize, PortError, ReadPorts};
use desilt_core::rule::{Rule, Tier};
use desilt_core::survey::{self, Item, Survey};

use crate::args::ScanArgs;
use crate::commands::projects;
use crate::render::{self, Layout};
use crate::{App, AppError, Console};

/// The user's own folders that `--personal` sizes, below home.
const PERSONAL: [&str; 2] = ["Downloads", ".Trash"];

/// A folder of the user's own files, shown only when asked for.
#[derive(Debug)]
pub struct PersonalFolder {
    pub path: PathBuf,
    pub size: Result<DisplaySize, PortError>,
}

/// Prints each item as soon as it is found, or all of it as JSON at the end.
pub fn run(args: &ScanArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    if !args.folders.is_empty() {
        projects::scan(args, app, console)?;
        return Ok(ExitCode::SUCCESS);
    }
    let read = app.platform.read_ports();
    let rules = in_printed_order(&app.rules);
    let layout = layout(app, &rules);
    if args.json {
        let found = look(app, &layout, &mut |_| {});
        let personal = personal(args, &layout, &read);
        let asked = args.personal.then_some(personal.as_slice());
        render::json(console.out, &found, asked, &layout)?;
    } else {
        let found = print_items(console, app, &layout)?;
        render::survey(
            console.out,
            &found,
            &personal(args, &layout, &read),
            &layout,
        )?;
    }
    Ok(ExitCode::SUCCESS)
}

/// What the lines about one scan of `rules` share. Ask before the scan, as
/// [`survey::has_snapshots`] says.
pub(super) fn layout<'a>(app: &'a App, rules: &'a [Rule]) -> Layout<'a> {
    Layout {
        home: &app.platform.policy().home,
        rules,
        snapshots: survey::has_snapshots(&app.platform.read_ports()),
    }
}

/// By group and then by name, so that each group can be printed as it is found.
pub(super) fn in_printed_order(rules: &[Rule]) -> Vec<Rule> {
    let mut rules = rules.to_vec();
    rules.sort_by_cached_key(|rule| {
        let group = match rule.tier {
            Tier::Safe => 0,
            Tier::Rebuild => 1,
        };
        (group, rule.text.name.to_lowercase())
    });
    rules
}

/// Surveys every rule of the layout.
pub(super) fn look(app: &App, layout: &Layout<'_>, on_item: &mut dyn FnMut(&Item)) -> Survey {
    let read = app.platform.read_ports();
    survey::survey(layout.rules, app.platform.policy(), &read, on_item)
}

/// Surveys, and prints each item as soon as it is found.
pub(super) fn print_items(
    console: &mut Console<'_>,
    app: &App,
    layout: &Layout<'_>,
) -> io::Result<Survey> {
    let mut printed = Ok(());
    let mut previous = None;
    let found = look(app, layout, &mut |item| {
        // After a failed write the scan runs on, and nothing more is written.
        if printed.is_ok() {
            printed = render::item(console.out, item, layout, &mut previous);
        }
    });
    printed.map(|()| found)
}

/// Empty without `--personal`. A folder that is not there is left out.
fn personal(args: &ScanArgs, layout: &Layout<'_>, read: &ReadPorts<'_>) -> Vec<PersonalFolder> {
    if !args.personal {
        return Vec::new();
    }
    let size = |path: PathBuf| {
        // Listed first: a size leaves out what it may not read, and would say zero.
        let listed = read.paths.children(&path);
        let size = listed.and_then(|_| read.meter.size_for_display(&path));
        PersonalFolder { path, size }
    };
    let folders = PERSONAL.iter().map(|name| size(layout.home.join(name)));
    folders
        .filter(|folder| folder.size != Err(PortError::NotFound))
        .collect()
}
