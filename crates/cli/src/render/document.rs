//! The whole scan as JSON, for a program to read.

use std::io::{self, Write};

use desilt_core::ports::PortError;
use desilt_core::rule::Tier;
use desilt_core::survey::{Hold, Item, Survey, Unrecognized};
use serde_json::{Value, json};

use super::{Layout, hold_message, size_of};
use crate::commands::scan::PersonalFolder;

/// The whole scan as one JSON document. Sizes are in bytes and paths are whole.
pub fn json(
    out: &mut dyn Write,
    survey: &Survey,
    personal: &[PersonalFolder],
    layout: &Layout<'_>,
) -> io::Result<()> {
    let items = survey.items.iter().map(|item| json_item(item, layout));
    let unknown = survey.unrecognized.iter().map(json_unrecognized);
    let mut document = json!({
        "has_snapshots": layout.snapshots,
        "items": items.collect::<Vec<_>>(),
        "unrecognized": unknown.collect::<Vec<_>>(),
    });
    if !personal.is_empty() {
        document["personal"] = personal.iter().map(json_personal).collect();
    }
    serde_json::to_writer_pretty(&mut *out, &document)?;
    writeln!(out)
}

fn json_item(item: &Item, layout: &Layout<'_>) -> Value {
    let size = size_of(item);
    let likely = size.filter(|_| !layout.snapshots);
    let hold = item.hold.as_ref().map(|hold| {
        let message = hold_message(hold, item, layout.rules);
        json!({ "reason": reason(hold), "message": message })
    });
    let paths = item.targets.iter();
    let paths = paths.map(|target| target.path.as_path().to_string_lossy());
    json!({
        "id": item.rule.id.0,
        "tier": tier_word(item.rule.tier),
        "at_least": size.map(|size| size.at_least.0),
        "likely": likely.map(|size| size.likely.0),
        "hold": hold,
        "paths": paths.collect::<Vec<_>>(),
    })
}

fn json_unrecognized(folder: &Unrecognized) -> Value {
    json!({
        "path": folder.path.to_string_lossy(),
        "size": folder.size.0,
        "unreadable": folder.unreadable,
    })
}

fn json_personal(folder: &PersonalFolder) -> Value {
    let error = folder.size.as_ref().err().map(|error| match error {
        PortError::Denied => "no_access",
        _ => "unreadable",
    });
    json!({
        "path": folder.path.to_string_lossy(),
        "size": folder.size.as_ref().ok().map(|found| found.size.0),
        "unreadable": folder.size.as_ref().ok().map(|found| found.unreadable),
        "error": error,
    })
}

fn reason(hold: &Hold) -> &'static str {
    match hold {
        Hold::AppRunning => "app_running",
        Hold::InUse => "in_use",
        Hold::Refused(_) => "refused",
        Hold::Unreadable(_) => "unreadable",
        Hold::Overlaps(_) => "overlaps",
        Hold::PrecheckFailed => "precheck_failed",
        Hold::NotVerified => "not_verified",
        Hold::ToolMissing(_) => "tool_missing",
    }
}

fn tier_word(tier: Tier) -> &'static str {
    match tier {
        Tier::Safe => "safe",
        Tier::Rebuild => "rebuild",
    }
}
