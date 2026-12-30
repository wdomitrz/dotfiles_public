#!/usr/bin/env rscript.sh
// Copyright (c) 2026 Witalis Domitrz <witekdomitrz@gmail.com>
// AGPL License

//# dependencies:
//# clap = { version = "~4.5", features = ["derive"] }

use clap::{error::ErrorKind, CommandFactory, Parser};
use std::collections::HashSet;
use std::ops::Range;
use std::process::{Command, ExitCode};

const PREFIX: &str = "connected_";

/// Group active screens along full edges, preferring side-by-side neighbors.
///
/// Auto mode replaces stale `connected_<outputs>` monitors, keeps custom ones
/// and ignores overlapping screens. Explicit groups are used as given.
#[derive(Parser)]
#[command(name = "connect_displays.rs", args_override_self = true)]
#[allow(clippy::struct_excessive_bools)] // CLI flags, not state
struct Args {
    /// Group all connected outputs regardless of geometry
    #[arg(short, long, conflicts_with = "displays")]
    all: bool,

    /// Comma-separated outputs or 'all'; repeat for separate groups
    #[arg(short, long, value_name = "GROUP", value_parser = display_group)]
    displays: Vec<String>,

    /// List connected outputs
    #[arg(short, long, conflicts_with_all = ["all", "displays"])]
    list: bool,

    /// Print the planned commands only
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Explain the planned actions on stderr
    #[arg(short, long)]
    verbose: bool,
}

/// One xrandr call together with the reason for making it.
struct Step {
    args: Vec<String>,
    reason: String,
}

/// Planned xrandr calls plus what happened along the way, in order.
#[derive(Default)]
struct Plan {
    notes: Vec<String>,
    steps: Vec<Step>,
}

impl Plan {
    fn note(&mut self, message: impl Into<String>) {
        self.notes.push(message.into());
    }

    fn step(&mut self, args: &[&str], reason: impl Into<String>) {
        self.steps.push(Step {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            reason: reason.into(),
        });
    }
}

fn display_group(raw: &str) -> Result<String, &'static str> {
    let mut names: Vec<&str> = raw.split(',').collect();
    if raw.contains(char::is_whitespace) || names.iter().any(|name| name.is_empty()) {
        return Err("use comma-separated names without spaces");
    }
    names.sort_unstable();
    Ok(names.join(","))
}

struct Group<'a> {
    x: Range<i32>,
    y: Range<i32>,
    names: Vec<&'a str>,
}

impl<'a> Group<'a> {
    fn screen(name: &'a str, geometry: &str) -> Option<Self> {
        let geometry = geometry.replace("+-", "-");
        let (width, rest) = geometry.split_once('x')?;
        let (height, offsets) = rest.split_at(rest.find(['+', '-'])?);
        let (x, y) = offsets.split_at(offsets.rfind(['+', '-'])?);
        let span = |start: &str, size: &str| {
            let start: i32 = start.parse().ok()?;
            let end = start.checked_add(size.parse().ok()?)?;
            (start < end).then_some(start..end)
        };
        Some(Self {
            x: span(x, width)?,
            y: span(y, height)?,
            names: vec![name],
        })
    }

    fn geometry(&self) -> String {
        let (width, height) = (self.x.end - self.x.start, self.y.end - self.y.start);
        format!("{width}x{height}{:+}{:+}", self.x.start, self.y.start)
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.x.start < other.x.end
            && other.x.start < self.x.end
            && self.y.start < other.y.end
            && other.y.start < self.y.end
    }
}

fn connected_outputs(query: &str) -> (Vec<&str>, Vec<Group<'_>>) {
    let mut names = Vec::new();
    let mut screens = Vec::new();
    for line in query.lines() {
        let mut words = line.split_whitespace();
        if let (Some(name), Some("connected")) = (words.next(), words.next()) {
            names.push(name);
            if let Some(geometry) = words.find(|&word| word != "primary") {
                screens.extend(Group::screen(name, geometry));
            }
        }
    }
    (names, screens)
}

fn neighbors(groups: &[Group]) -> Option<(usize, usize)> {
    let mut vertical = None;
    for (i, a) in groups.iter().enumerate() {
        for (j, b) in groups.iter().enumerate().skip(i + 1) {
            if a.x.end == b.x.start && a.y == b.y {
                return Some((i, j));
            }
            if a.y.end == b.y.start && a.x == b.x {
                vertical.get_or_insert((i, j));
            }
        }
    }
    vertical
}

fn auto_groups<'a>(
    mut screens: Vec<Group<'a>>,
    mut reserved: HashSet<&'a str>,
    plan: &mut Plan,
) -> Vec<String> {
    let mut overlapped = HashSet::new();
    for (i, a) in screens.iter().enumerate() {
        for b in &screens[..i] {
            if a.overlaps(b) {
                overlapped.extend([a.names[0], b.names[0]]);
            }
        }
    }
    let mut skips: Vec<_> = screens
        .iter()
        .map(|screen| screen.names[0])
        .filter(|name| overlapped.contains(name))
        .collect();
    skips.sort_unstable();
    if !skips.is_empty() {
        plan.note(format!(
            "skipping overlapping screens: {}",
            skips.join(", ")
        ));
    }
    for screen in &screens {
        if reserved.contains(screen.names[0]) {
            plan.note(format!(
                "skipping {}: already in another monitor",
                screen.names[0]
            ));
        }
    }
    reserved.extend(overlapped);
    screens.retain(|g| !reserved.contains(g.names[0]));
    // Merges extend right or down, so this order holds across merges.
    screens.sort_unstable_by_key(|g| (g.y.start, g.x.start));
    while let Some((i, j)) = neighbors(&screens) {
        let next = screens.remove(j);
        screens[i].x.end = next.x.end;
        screens[i].y.end = next.y.end;
        screens[i].names.extend(next.names);
    }
    screens
        .into_iter()
        .filter(|g| g.names.len() > 1)
        .map(|mut g| {
            g.names.sort_unstable();
            g.names.join(",")
        })
        .collect()
}

#[derive(Default)]
struct Monitors<'a> {
    managed: Vec<(&'a str, bool)>,
    custom: HashSet<&'a str>,
    reserved: HashSet<&'a str>,
}

impl<'a> Monitors<'a> {
    fn parse(list: &'a str) -> Self {
        let mut monitors = Self::default();
        for line in list.lines() {
            let mut words = line.split_whitespace();
            let Some(name) = words.nth(1) else { continue };
            let name = name.trim_start_matches('*');
            if name.starts_with('+') || words.next().is_none() {
                continue;
            }
            let outputs: HashSet<_> = words.collect();
            if let Some(group) = name.strip_prefix(PREFIX) {
                let mut expected = HashSet::new();
                // Reassignment can leave a subset of the outputs under the name.
                if group
                    .split(',')
                    .all(|s| !s.is_empty() && expected.insert(s))
                    && !outputs.is_empty()
                    && outputs.is_subset(&expected)
                {
                    monitors.managed.push((group, outputs == expected));
                    continue;
                }
            }
            monitors.custom.insert(name);
            monitors.reserved.extend(outputs);
        }
        monitors
    }
}

fn plan_into(
    screens: Vec<Group>,
    list: &str,
    mut groups: Vec<String>,
    plan: &mut Plan,
) -> Result<(), String> {
    let monitors = Monitors::parse(list);
    let auto = groups.is_empty();
    if auto {
        groups = auto_groups(screens, monitors.reserved, plan);
        if groups.is_empty() {
            plan.note("auto mode: no adjacent screens to group");
        } else {
            plan.note(format!("auto mode groups: {}", groups.join("; ")));
        }
    } else {
        plan.note(format!("requested groups: {}", groups.join("; ")));
    }
    for (group, complete) in monitors.managed {
        let name = format!("{PREFIX}{group}");
        if let Some(i) = groups.iter().position(|wanted| wanted == group) {
            // xrandr can reject even an identical --setmonitor.
            if complete {
                plan.note(format!("keeping existing monitor {name}"));
                groups.remove(i);
                continue;
            }
            plan.step(
                &["--delmonitor", &name],
                format!("recreating {name}: its outputs changed"),
            );
            continue;
        }
        if !auto {
            plan.note(format!("leaving {name} alone: not requested"));
            continue;
        }
        plan.step(
            &["--delmonitor", &name],
            format!("removing stale monitor {name}"),
        );
    }
    for group in groups {
        let name = format!("{PREFIX}{group}");
        if monitors.custom.contains(name.as_str()) {
            return Err(format!(
                "monitor '{name}' already exists with other outputs"
            ));
        }
        plan.step(
            &["--setmonitor", &name, "auto", &group],
            format!("grouping {group} into {name}"),
        );
    }
    Ok(())
}

fn query(option: &str) -> Result<String, String> {
    let output = Command::new("xrandr")
        .arg(option)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("could not run xrandr: {e}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "xrandr {option} failed ({}): {}",
            output.status,
            error.trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("invalid xrandr output: {e}"))
}

fn shell_quote(arg: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"_+-./,:=".contains(&b);
    if !arg.is_empty() && arg.bytes().all(safe) {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

fn apply(plan: Plan, dry_run: bool, verbose: bool) -> Result<ExitCode, String> {
    if verbose {
        for note in &plan.notes {
            eprintln!("connect_displays.rs: {note}");
        }
    }
    for step in plan.steps {
        if dry_run {
            if verbose {
                eprintln!("connect_displays.rs: {}", step.reason);
            }
            let quoted: Vec<_> = step.args.iter().map(|arg| shell_quote(arg)).collect();
            println!("xrandr {}", quoted.join(" "));
            continue;
        }
        if verbose {
            eprintln!(
                "connect_displays.rs: {}: xrandr {}",
                step.reason,
                step.args.join(" ")
            );
        }
        let status = Command::new("xrandr")
            .args(&step.args)
            .status()
            .map_err(|e| format!("could not run xrandr: {e}"))?;
        if !status.success() {
            eprintln!(
                "connect_displays.rs: xrandr {} failed: {status}",
                step.args.join(" ")
            );
            let code = u8::try_from(status.code().unwrap_or(1)).unwrap_or(1);
            return Ok(ExitCode::from(code));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn invalid(message: &str) -> ! {
    Args::command()
        .error(ErrorKind::ValueValidation, message)
        .exit()
}

fn run(args: Args) -> Result<ExitCode, String> {
    let mut groups = args.displays;
    let all = args.all || groups == ["all"];
    if !all
        && groups
            .iter()
            .any(|g| g.split(',').any(|name| name == "all"))
    {
        invalid("'all' must be the only display group");
    }

    let output = query("--query")?;
    let (names, screens) = connected_outputs(&output);
    if names.is_empty() {
        return Err("no connected outputs found".to_owned());
    }
    if args.list {
        println!("{}", names.join("\n"));
        return Ok(ExitCode::SUCCESS);
    }
    if all {
        groups = vec![names.join(",")];
    }
    let mut selected = HashSet::new();
    for name in groups.iter().flat_map(|group| group.split(',')) {
        if !names.contains(&name) {
            invalid(&format!("output '{name}' is not connected (see --list)"));
        }
        if !selected.insert(name) {
            invalid(&format!("output '{name}' is selected more than once"));
        }
    }
    let mut plan = Plan::default();
    plan.note(format!("connected outputs: {}", names.join(", ")));
    for screen in &screens {
        plan.note(format!("screen {}: {}", screen.names[0], screen.geometry()));
    }
    for name in &names {
        if !screens.iter().any(|screen| screen.names.contains(name)) {
            plan.note(format!("output {name} has no active mode"));
        }
    }
    if all {
        plan.note("--all: grouping all connected outputs");
    }
    plan_into(screens, &query("--listmonitors")?, groups, &mut plan)?;
    apply(plan, args.dry_run, args.verbose)
}

fn main() -> ExitCode {
    run(Args::parse()).unwrap_or_else(|error| {
        eprintln!("connect_displays.rs: {error}");
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::{auto_groups, connected_outputs, plan_into, Args, HashSet, Parser, Plan};

    #[test]
    fn normalizes_group_order() {
        let args = Args::try_parse_from(["group", "-d", "B,A"]).unwrap();
        assert_eq!(args.displays, ["A,B"]);
    }

    #[test]
    fn display_options() {
        let args = Args::try_parse_from(["group", "-n", "-v", "-d", "A,B", "-d", "C"]).unwrap();
        assert!(args.dry_run && args.verbose);
        assert_eq!(args.displays, ["A,B", "C"]);
        assert!(Args::try_parse_from(["group", "--all", "-d", "A"]).is_err());
        assert!(Args::try_parse_from(["group", "--list", "--all"]).is_err());
        assert!(Args::try_parse_from(["group", "-d", "A,,B"]).is_err());
    }

    fn groups(query: &str) -> Vec<String> {
        let (_, screens) = connected_outputs(query);
        auto_groups(screens, HashSet::new(), &mut Plan::default())
    }

    #[test]
    fn merges_rows_before_stacks() {
        let stack = "C connected 1920x1080-1920+0\nA connected primary 1920x1080-1920-1080";
        let tall = format!("{stack}\nB connected 1080x2160+0-1080");
        let corner = format!("{stack}\nB connected 1920x1080+0-1080");
        let grid = format!("D connected 1920x1080+0+0\n{corner}");
        assert_eq!(groups(stack), ["A,C"]);
        assert_eq!(groups(&tall), ["A,B,C"]);
        assert_eq!(groups(&corner), ["A,B"]);
        assert_eq!(groups(&grid), ["A,B,C,D"]);
    }

    #[test]
    fn ignores_disabled_outputs_and_never_bridges_gaps_or_partial_edges() {
        let query = "A connected 1920x1080+0+0\nB connected 1080x1920+1920+0 left\n\
                     C connected 1080x1920+3001+0\nD connected (normal)\nE disconnected";
        assert_eq!(groups(query), Vec::<String>::new());
    }

    #[test]
    fn does_not_merge_one_of_two_mirrors_with_a_neighbor() {
        let query = "A connected 1920x1080+0+0\nB connected 1920x1080+0+0\n\
                     C connected 1920x1080+1920+0";
        assert_eq!(groups(query), Vec::<String>::new());
    }

    #[test]
    fn reports_its_decisions() {
        let query = "A connected 1920x1080+0+0\nB connected 1920x1080+0+0\n\
                     C connected 1920x1080+1920+0";
        let mut planned = Plan::default();
        plan_into(
            connected_outputs(query).1,
            "Monitors: 0\n",
            Vec::new(),
            &mut planned,
        )
        .unwrap();
        assert_eq!(
            planned.notes,
            [
                "skipping overlapping screens: A, B",
                "auto mode: no adjacent screens to group"
            ]
        );
        assert!(planned.steps.is_empty());
    }

    #[test]
    fn keeps_current_and_custom_monitors_and_replaces_stale_groups() {
        let query = "A connected 1920x1080+0+0\nB connected 1920x1080+1920+0\n\
                     C connected 1920x1080+3840+0";
        let changes = |list: &str| {
            let mut planned = Plan::default();
            plan_into(connected_outputs(query).1, list, Vec::new(), &mut planned).unwrap();
            planned
                .steps
                .into_iter()
                .map(|step| step.args)
                .collect::<Vec<_>>()
        };
        let custom = "0: custom 1920/510x1080/290+3840+0 C";
        let current = format!("{custom}\n1: *connected_A,B 3840/1020x1080/290+0+0 B A");
        assert_eq!(changes(&current), Vec::<Vec<String>>::new());
        let stale = format!(
            "{custom}\n1: connected_A,old 1920/510x1080/290+0+0 A\n\
             2: +B 1920/510x1080/290+1920+0 B"
        );
        assert_eq!(
            changes(&stale),
            [
                vec!["--delmonitor", "connected_A,old"],
                vec!["--setmonitor", "connected_A,B", "auto", "A,B"]
            ]
        );
    }
}
