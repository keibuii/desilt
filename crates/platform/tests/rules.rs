//! Every rule against its `fixture.toml`, on a home in a temporary folder. Those of
//! `rules/projects` are in a module of their own, and what follows is about `rules/macos`.
//!
//! A fixture lists paths below home: `must_go` is what the rule may remove and `must_stay` what
//! it may not. A rule that asks a tool also says which folder the fake tool `reports`.

#![cfg(target_os = "macos")]

#[cfg(test)]
#[path = "rules/projects.rs"]
mod projects;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Location, Rule};
    use desilt_core::survey::{Hold, Item, Survey, survey};
    use desilt_platform::MacPlatform;
    use tempfile::TempDir;

    /// Nothing runs, whatever the Mac is doing.
    pub(super) struct Idle;

    impl RunningApps for Idle {
        fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    /// What one rule's fixture says.
    pub(super) struct Fixture {
        pub(super) must_go: Vec<String>,
        pub(super) must_stay: Vec<String>,
        pub(super) reports: Option<String>,
        /// Only for a rule about projects: what makes the build folders of each project again.
        pub(super) commands: BTreeMap<String, String>,
    }

    impl Fixture {
        pub(super) fn paths(&self) -> impl Iterator<Item = &String> {
            self.must_go.iter().chain(&self.must_stay)
        }
    }

    fn rules_folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/macos")
    }

    /// Every folder of `rules/macos`, so that a new rule is tested without changing this file.
    fn every_rule() -> Vec<(Rule, Fixture)> {
        let entries = fs::read_dir(rules_folder()).unwrap();
        let folders = entries.map(|entry| entry.unwrap());
        let mut folders: Vec<_> = folders
            .filter(|entry| entry.file_type().unwrap().is_dir())
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        folders.sort();
        assert!(!folders.is_empty());
        folders.iter().map(|name| read_rule(name)).collect()
    }

    fn read_rule(name: &str) -> (Rule, Fixture) {
        let read = |file: &str| {
            let path = rules_folder().join(name).join(file);
            fs::read_to_string(path).unwrap_or_else(|error| panic!("{name}/{file}: {error}"))
        };
        let rule = rule::parse(name, &read("rule.toml")).unwrap();
        let fixture = parse_fixture(name, &read("fixture.toml"));
        let asks = matches!(rule.location, Location::Ask { .. });
        assert_eq!(fixture.reports.is_some(), asks, "{name}: `reports`");
        assert!(fixture.commands.is_empty(), "{name}: `commands`");
        (rule, fixture)
    }

    pub(super) fn parse_fixture(name: &str, text: &str) -> Fixture {
        let mut table: toml::Table = toml::from_str(text).unwrap();
        let mut paths = |key: &str| {
            let value = table.remove(key);
            let list = value.as_ref().and_then(toml::Value::as_array);
            let list = list.unwrap_or_else(|| panic!("{name}: no `{key}` list"));
            assert!(!list.is_empty(), "{name}: `{key}` is empty");
            let text = |one: &toml::Value| one.as_str().unwrap().to_owned();
            list.iter().map(text).collect::<Vec<_>>()
        };
        let (must_go, must_stay) = (paths("must_go"), paths("must_stay"));
        let reports = table.remove("reports");
        let commands = table.remove("commands").map(|commands| commands.try_into());
        assert!(table.is_empty(), "{name}: unknown keys {table:?}");
        Fixture {
            must_go,
            must_stay,
            reports: reports.map(|folder| folder.as_str().unwrap().to_owned()),
            commands: commands.transpose().unwrap().unwrap_or_default(),
        }
    }

    /// A home and a folder of fake tools, inside a temporary folder of their own.
    struct Fake {
        _temp: TempDir,
        home: PathBuf,
        bin: PathBuf,
    }

    impl Fake {
        /// A home with every path of these fixtures, and the tools these rules ask.
        fn with(rules: &[(Rule, Fixture)]) -> Fake {
            let temp = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp.path()).unwrap();
            let fake = Fake {
                home: root.join("home"),
                bin: root.join("bin"),
                _temp: temp,
            };
            fs::create_dir(&fake.home).unwrap();
            fs::create_dir(&fake.bin).unwrap();
            for (_, fixture) in rules {
                fake.add(fixture);
            }
            fake.add_tools(rules);
            fake
        }

        /// The files are empty, so that one with a name a precheck reads is valid for it.
        fn add(&self, fixture: &Fixture) {
            for below in fixture.paths() {
                let path = self.home.join(below);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
        }

        /// The line of a fake tool that answers what this rule asks.
        fn answer<'a>(&self, rule: &'a Rule, fixture: &Fixture) -> Option<(&'a str, String)> {
            let Location::Ask { command, .. } = &rule.location else {
                return None;
            };
            let folder = self.home.join(fixture.reports.as_ref()?);
            let arguments = command.args.join(" ");
            let answer = format!("'{arguments}') echo '{}' ;;\n", folder.display());
            Some((&command.program, answer))
        }

        /// One script for each program, which answers by its arguments, because one program
        /// may be asked about several caches. The version is one of pnpm, which is asked for it.
        fn add_tools(&self, rules: &[(Rule, Fixture)]) {
            let mut answers: BTreeMap<&str, String> = BTreeMap::new();
            let each = rules.iter();
            for (program, answer) in each.filter_map(|(rule, fixture)| self.answer(rule, fixture)) {
                *answers.entry(program).or_default() += &answer;
            }
            for (program, answers) in answers {
                let tool = self.bin.join(program);
                let answers = answers + "--version) echo 12.23.0 ;;\n";
                let script = format!("#!/bin/sh\ncase \"$*\" in\n{answers}*) exit 1 ;;\nesac\n");
                fs::write(&tool, script).unwrap();
                fs::set_permissions(&tool, Permissions::from_mode(0o755)).unwrap();
            }
        }

        fn surveyed(&self, rules: &[Rule]) -> Survey {
            let path = self.bin.clone().into_os_string();
            let platform = MacPlatform::new(&self.home, path)
                .unwrap()
                .with_apps(Box::new(Idle));
            survey(
                rules,
                platform.policy(),
                &platform.read_ports(),
                &mut |_| {},
            )
        }
    }

    fn targets(item: &Item) -> Vec<&Path> {
        let targets = item.targets.iter();
        targets.map(|target| target.path.as_path()).collect()
    }

    /// The only item of a survey with this one rule, on a home with its fixture.
    fn found_alone(rule: &Rule, fake: &Fake) -> Item {
        let mut found = fake.surveyed(std::slice::from_ref(rule));
        let id = &rule.id.0;
        assert_eq!(found.items.len(), 1, "{id} found nothing");
        let item = found.items.remove(0);
        // These holds only say that the rule may not be used yet.
        let usable = matches!(item.hold, None | Some(Hold::NotVerified));
        assert!(usable, "{id}: {:?}", item.hold);
        item
    }

    /// What a tool reports, and the folder of it that the rule names.
    fn reported(rule: &Rule, fake: &Fake, reports: &str) -> PathBuf {
        let folder = fake.home.join(reports);
        match &rule.location {
            Location::Ask {
                subdir: Some(name), ..
            } => folder.join(name),
            Location::Ask { subdir: None, .. } | Location::Paths(_) => folder,
        }
    }

    #[test]
    fn every_rule_keeps_what_must_stay() {
        for one in every_rule() {
            let fake = Fake::with(std::slice::from_ref(&one));
            let (rule, fixture) = one;
            let id = &rule.id.0;
            let item = found_alone(&rule, &fake);
            let targets = targets(&item);
            if let Some(reports) = &fixture.reports {
                assert_eq!(targets, [reported(&rule, &fake, reports)], "{id}");
            }
            let taken = |below: &String| {
                let path = fake.home.join(below);
                targets.iter().any(|target| path.starts_with(target))
            };
            for below in &fixture.must_go {
                assert!(taken(below), "{id} leaves {below}");
            }
            for below in &fixture.must_stay {
                assert!(!taken(below), "{id} takes {below}");
            }
            // A target that no `must_go` speaks for is one nobody meant.
            for target in &targets {
                let mut meant = fixture.must_go.iter().map(|below| fake.home.join(below));
                assert!(
                    meant.any(|path| path.starts_with(target)),
                    "{id}: {target:?}"
                );
            }
        }
    }

    /// A path that is in no fixture would never be looked at by the test above, however wide it
    /// is. So each one has to find something on its own.
    #[test]
    fn every_path_of_a_rule_finds_something() {
        for one in every_rule() {
            let fake = Fake::with(std::slice::from_ref(&one));
            let (rule, _) = one;
            let Location::Paths(patterns) = &rule.location else {
                continue;
            };
            for pattern in patterns {
                let alone = Rule {
                    location: Location::Paths(vec![pattern.clone()]),
                    ..rule.clone()
                };
                let found = fake.surveyed(std::slice::from_ref(&alone));
                let found_some = found.items.iter().any(|item| !item.targets.is_empty());
                assert!(
                    found_some,
                    "{}: nothing in its fixture is in {pattern}",
                    rule.id.0
                );
            }
        }
    }

    #[test]
    fn no_two_rules_overlap() {
        let all = every_rule();
        let fake = Fake::with(&all);
        let rules: Vec<Rule> = all.into_iter().map(|(rule, _)| rule).collect();

        let found = fake.surveyed(&rules);

        // A rule that found nothing could not have overlapped.
        assert_eq!(found.items.len(), rules.len());
        for item in &found.items {
            let id = &item.rule.id.0;
            assert!(
                !matches!(item.hold, Some(Hold::Overlaps(_))),
                "{id}: {:?}",
                item.hold
            );
            assert!(!item.targets.is_empty(), "{id}: {:?}", item.hold);
        }
    }
}
