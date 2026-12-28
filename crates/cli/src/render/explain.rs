//! What `explain` prints.

use std::io::{self, Write};

use desilt_core::evidence::LEFT_BY_FINDER;
use desilt_core::rule::{
    Action, FolderSigns, Known, Location, OwnerCommand, PartSigns, Precheck, ProjectRule, Recipe,
    Rule, Sign, SignKind, Verified,
};

use super::{app_names, group};

/// Everything about one rule.
pub fn rule(out: &mut dyn Write, rule: &Rule) -> io::Result<()> {
    writeln!(out, "{} ({})", rule.text.name, rule.id.0)?;
    writeln!(out, "{}\n", group(rule.tier))?;
    for (label, value) in facts(rule) {
        writeln!(out, "{label:<22}{value}")?;
    }
    Ok(())
}

/// Everything about one rule for build folders, with each way to make such a folder again.
pub fn project_rule(out: &mut dyn Write, rule: &ProjectRule) -> io::Result<()> {
    writeln!(out, "{} ({})", rule.text.name, rule.id.0)?;
    writeln!(out, "IN YOUR PROJECTS: never selected for you")?;
    let ways = rule.again.iter().map(again);
    let parts = rule.parts.iter().map(in_part);
    for facts in [project_facts(rule)].into_iter().chain(parts).chain(ways) {
        writeln!(out)?;
        for (label, value) in facts {
            writeln!(out, "{label:<22}{value}")?;
        }
    }
    Ok(())
}

fn project_facts(rule: &ProjectRule) -> Vec<(&'static str, String)> {
    let FolderSigns {
        names,
        beside,
        marks,
        known,
    } = &rule.folder;
    let mut facts = vec![("Looks for", listed(names, " or "))];
    let beside = beside.iter().map(|group| signs(group, " or "));
    facts.extend(beside.map(|group| ("Only beside", group)));
    if !marks.is_empty() {
        facts.push(("Only with", format!("{} in it", signs(marks, " or "))));
    }
    facts.extend(
        known
            .as_ref()
            .map(|known| ("Nothing in it but", expected(known))),
    );
    facts.push(("Comes back", rule.text.recreated_by.clone()));
    facts.push(("Cost", rule.text.cost.clone()));
    if !rule.running.is_empty() {
        let programs = app_names(&rule.running).join(" or ");
        let working = format!("{programs} is working in the project");
        facts.push(("Skipped while", working));
    }
    facts
}

fn in_part(parts: &PartSigns) -> Vec<(&'static str, String)> {
    let holders = signs(&parts.with, " or ");
    let when = "when something else is in it";
    vec![
        (
            "Goes in part",
            format!("{when}: only each folder with {holders} in it"),
        ),
        ("Tested", tested(&parts.evidence.verified)),
        ("Source", parts.evidence.source.clone()),
    ]
}

fn expected(known: &Known) -> String {
    let mut entries: Vec<String> = known.entries.iter().chain(&known.parts).map(sign).collect();
    entries.push(format!("`{LEFT_BY_FINDER}`"));
    let entries = entries.join(", ");
    if known.folders_with.is_empty() {
        return entries;
    }
    let holders = signs(&known.folders_with, " or ");
    format!("{entries}, or a folder with {holders} in it")
}

fn again(recipe: &Recipe) -> Vec<(&'static str, String)> {
    let file = recipe.file.iter().map(|file| format!("`{file}` beside it"));
    let mark = recipe
        .mark
        .iter()
        .map(|mark| format!("{} in it", sign(mark)));
    let needs: Vec<String> = file.chain(mark).collect();
    let needs = match needs.as_slice() {
        [] => String::new(),
        needs => format!(", with {}", needs.join(" and ")),
    };
    let only = recipe.folder.as_ref();
    let only = only.map_or(String::new(), |folder| format!(", only for `{folder}`"));
    vec![
        (
            "Made again by",
            format!("`{}`{only}{needs}", recipe.command),
        ),
        ("Tested", tested(&recipe.evidence.verified)),
        ("Source", recipe.evidence.source.clone()),
    ]
}

fn signs(signs: &[Sign], between: &str) -> String {
    let spelled: Vec<String> = signs.iter().map(sign).collect();
    spelled.join(between)
}

/// The name, with a `/` after a folder, and what the folder that holds it has to be called. That
/// folder is named in words: after `project/`, one would look for it inside the project.
fn sign(sign: &Sign) -> String {
    let end = match sign.kind {
        SignKind::File => "",
        SignKind::Folder => "/",
    };
    let within = sign.within.as_ref();
    let within = within.map(|within| format!(" in a folder called `{within}`"));
    format!("`{}{end}`{}", sign.pattern, within.unwrap_or_default())
}

fn listed(names: &[String], between: &str) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    quoted.join(between)
}

fn facts(rule: &Rule) -> Vec<(&'static str, String)> {
    let text = &rule.text;
    let mut facts: Vec<_> = places(&rule.location);
    facts.push(("Cleaned by", cleaned_by(&rule.action)));
    facts.push(("Comes back", text.recreated_by.clone()));
    facts.push(("Cost", text.cost.clone()));
    let after = text.after.as_ref();
    facts.extend(after.map(|after| ("Afterwards", format!("run `{after}`"))));
    let running = &rule.safety.running;
    if !running.is_empty() {
        facts.push(("Skipped while running", app_names(running).join(", ")));
    }
    facts.extend(checks(rule));
    facts.push(("Tested", tested(&rule.evidence.verified)));
    facts.push(("Source", rule.evidence.source.clone()));
    facts
}

fn places(location: &Location) -> Vec<(&'static str, String)> {
    match location {
        Location::Paths(patterns) => {
            let spelled = patterns.iter().map(|pattern| {
                pattern
                    .replace("{home}", "~")
                    .replace("{user_caches}", "~/Library/Caches")
            });
            spelled.map(|place| ("Looks in", place)).collect()
        }
        Location::Ask { command, subdir } => {
            let asked = format!("the folder that `{}` names", spelled(command));
            let below = subdir.as_ref().map(|name| format!(", then `{name}` in it"));
            vec![("Looks in", asked + &below.unwrap_or_default())]
        }
    }
}

fn spelled(command: &OwnerCommand) -> String {
    format!("{} {}", command.program, command.args.join(" "))
}

fn cleaned_by(action: &Action) -> String {
    match action {
        Action::Trash => "moving what is in it to the Trash".to_owned(),
        Action::Command { command, partial } => {
            let keeps = if *partial {
                ", which keeps part of it"
            } else {
                ""
            };
            format!("running `{}`{keeps}", spelled(command))
        }
    }
}

fn checks(rule: &Rule) -> Vec<(&'static str, String)> {
    let precheck = rule.safety.precheck.map(|check| match check {
        Precheck::UvLinkModeNotSymlink => "uv is not set to link packages into its cache",
        Precheck::NoGoFuzzInputs => "Go's fuzzing inputs are not in the cache",
        Precheck::Pnpm12_23OrLater => "pnpm is version 12.23 or later",
    });
    let git = rule.safety.allow_git.as_ref();
    let precheck = precheck.map(|check| ("Only when", check.to_owned()));
    let git = git.map(|why| ("Git repositories", why.clone()));
    precheck.into_iter().chain(git).collect()
}

fn tested(verified: &Verified) -> String {
    match verified {
        Verified::Pending => "not tested yet, so it is only shown".to_owned(),
        Verified::On(versions) => versions.clone(),
    }
}
