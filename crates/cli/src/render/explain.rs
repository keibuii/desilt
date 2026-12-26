//! What `explain` prints.

use std::io::{self, Write};

use desilt_core::rule::{Action, Location, OwnerCommand, Precheck, Rule, Verified};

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
