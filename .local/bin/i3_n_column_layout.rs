#!/usr/bin/env rscript.sh
// Copyright (c) 2026 Witalis Domitrz <witekdomitrz@gmail.com>
// AGPL License

//# dependencies:
//# clap = { version = "~4.5", features = ["derive"] }
//# i3ipc = "0.10"

//! Keeps up to N columns on each i3 workspace: focus picks the next split, window
//! events snap widths to the grid, and a workspace moved to a screen with a
//! different count is reflowed. Auto mode follows changes in the active screens.

use clap::Parser;
use std::process::ExitCode;

/// Keep up to N columns on each i3 workspace. Auto follows the active screens.
#[derive(Parser)]
#[command(name = "i3_n_column_layout.rs", args_override_self = true)]
struct Args {
    /// Positive count (fractions allowed). Auto targets a 4:5 column aspect ratio per screen
    #[arg(long, value_name = "N|auto", default_value = "auto")]
    number_of_columns: Columns,

    /// Print the i3 commands instead of running them, then keep listening
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Explain each layout decision on stderr
    #[arg(short, long)]
    verbose: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Columns {
    Auto,
    Fixed(f64),
}

impl std::str::FromStr for Columns {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value == "auto" {
            return Ok(Self::Auto);
        }
        match value.parse::<f64>() {
            Ok(n) if n.is_finite() && n > 0.0 => Ok(Self::Fixed(n)),
            _ => Err("expected 'auto' or a positive finite number"),
        }
    }
}

#[test]
fn column_options() {
    let default = Args::try_parse_from(["layout"]).unwrap();
    assert_eq!(default.number_of_columns, Columns::Auto);
    assert!(!default.dry_run && !default.verbose);
    let parsed =
        Args::try_parse_from(["layout", "-n", "-v", "--number-of-columns", "3.5"]).unwrap();
    assert!(parsed.dry_run && parsed.verbose);
    assert_eq!(parsed.number_of_columns, Columns::Fixed(3.5));
    let columns = |value: &str| Args::try_parse_from(["layout", "--number-of-columns", value]);
    assert_eq!(columns("auto").unwrap().number_of_columns, Columns::Auto);
    assert!(Args::try_parse_from(["layout", "--number-of-columns"]).is_err());
    assert!(Args::try_parse_from(["layout", "--bogus"]).is_err());
    for value in ["x", "-1", "0", "NaN", "inf"] {
        assert!(columns(value).is_err());
    }
}

mod geometry {
    use std::collections::{BTreeMap, BTreeSet};

    /// Snap to a multiple of the column unit, rounding up when within n pixels of it.
    pub(crate) fn snapped_width(width: f64, workspace_width: f64, n: f64) -> f64 {
        let unit = (workspace_width / n).floor();
        if unit <= 0.0 {
            return width;
        }
        let mut size_delta = width % unit;
        if -n <= size_delta - unit {
            size_delta -= unit;
        }
        width - size_delta
    }

    /// Splitting direction for the focused container: horizontal while there
    /// is still room for another full column, vertical afterwards.
    pub(crate) fn split_direction(width: f64, workspace_width: f64, n: f64) -> &'static str {
        if width > (2.0 * workspace_width / n).floor() - n {
            "horizontal"
        } else {
            "vertical"
        }
    }

    pub(crate) type Rect = (i32, i32, i32, i32);
    pub(crate) type Screens = BTreeMap<String, Rect>;

    /// Active physical outputs with their desktop positions.
    pub(crate) fn physical_screens(query: &str) -> Screens {
        query
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let name = words.next()?;
                words.next().filter(|&status| status == "connected")?;
                let geometry = words.find(|word| *word != "primary")?.replace("+-", "-");
                let (w, rest) = geometry.split_once('x')?;
                let (h, offsets) = rest.split_at(rest.find(['+', '-'])?);
                let (x, y) = offsets.split_at(offsets.rfind(['+', '-'])?);
                let (w, h) = (w.parse().ok()?, h.parse().ok()?);
                (w > 0 && h > 0)
                    .then_some((name.to_owned(), (x.parse().ok()?, y.parse().ok()?, w, h)))
            })
            .collect()
    }

    /// Maximum column count along a horizontal line through the workspace; each
    /// screen there contributes `round(1.25 * width / height)`, at least one.
    pub(crate) fn auto_columns<'a>(
        (wx, wy, ww, wh): Rect,
        screens: impl IntoIterator<Item = &'a Rect>,
    ) -> Option<u32> {
        if ww <= 0 || wh <= 0 {
            return None;
        }
        // A set counts mirrored screens once.
        let visible: BTreeSet<_> = screens
            .into_iter()
            .copied()
            .filter(|&(x, y, w, h)| x < wx + ww && wx < x + w && y < wy + wh && wy < y + h)
            .collect();
        let columns_at = |row| {
            visible
                .iter()
                .filter(|&&(_, y, _, h)| y <= row && row < y + h)
                .map(|&(_, _, w, h)| {
                    let h = i64::from(h);
                    ((5 * i64::from(w) + 2 * h) / (4 * h)).max(1)
                })
                .sum::<i64>()
        };
        // The count can increase only where a screen starts.
        visible
            .iter()
            .map(|rect| columns_at(wy.max(rect.1)))
            .max()?
            .try_into()
            .ok()
    }

    #[cfg(test)]
    mod tests {
        use super::{auto_columns, snapped_width, split_direction};

        #[test]
        fn snaps_to_column_boundaries() {
            for (width, expected) in [
                (1930.0, 1920.0),
                (1890.0, 960.0),
                (2878.0, 2880.0),
                (960.0, 960.0),
            ] {
                assert!((snapped_width(width, 1920.0, 2.0) - expected).abs() < 1e-9);
            }
        }

        #[test]
        fn splits_horizontally_if_two_columns_fit() {
            assert_eq!(split_direction(1300.0, 1920.0, 3.0), "horizontal");
            assert_eq!(split_direction(900.0, 1920.0, 3.0), "vertical");
            assert_eq!(split_direction(663.3, 1000.0, 3.0), "horizontal");
        }

        #[test]
        fn parses_connected_outputs() {
            let screens = super::physical_screens(
                "DP-0 connected primary 1920x1080+0+0\nDP-1 connected 1080x1920-1080-420 left\nDP-2 connected",
            );
            assert_eq!(
                screens.into_iter().collect::<Vec<_>>(),
                [
                    ("DP-0".to_owned(), (0, 0, 1920, 1080)),
                    ("DP-1".to_owned(), (-1080, -420, 1080, 1920)),
                ]
            );
        }

        #[test]
        fn auto_columns_add_side_by_side_screens() {
            let separate = [(0, 0, 1920, 1080), (-1080, -420, 1080, 1920)];
            assert_eq!(auto_columns((0, 0, 1920, 1080), &separate), Some(2));
            assert_eq!(auto_columns((-1080, -420, 1080, 1920), &separate), Some(1));
            assert_eq!(auto_columns((-1080, -420, 3000, 1920), &separate), Some(3));
            let three = [
                (0, 0, 1080, 1920),
                (1080, 0, 1080, 1920),
                (2160, 0, 1080, 1920),
            ];
            assert_eq!(auto_columns((0, 0, 3240, 1920), &three), Some(3));
            assert_eq!(auto_columns((3240, 0, 1080, 1920), &three), None);
            assert_eq!(auto_columns((0, 0, 10, 10), &[]), None);
        }

        #[test]
        fn auto_columns_reuse_columns_across_stacked_screens() {
            let grid = [
                (0, 0, 1920, 1080),
                (0, 1080, 1920, 1080),
                (1920, 0, 1920, 1080),
                (1920, 1080, 1920, 1080),
            ];
            assert_eq!(auto_columns((0, 0, 1920, 2160), &grid), Some(2));
            assert_eq!(auto_columns((0, 0, 3840, 2160), &grid), Some(4));
        }

        #[test]
        fn auto_columns_take_the_maximum_within_the_workspace() {
            let screens = [
                (0, 0, 1080, 2160),
                (1080, 0, 1920, 1440),
                (1080, 1440, 1920, 720),
            ];
            assert_eq!(auto_columns((0, 30, 3000, 1410), &screens), Some(3));
            assert_eq!(auto_columns((0, 30, 3000, 2130), &screens), Some(4));
        }

        #[test]
        fn auto_columns_count_mirrored_screens_once() {
            let screen = (0, 0, 1920, 1080);
            assert_eq!(auto_columns(screen, &[screen, screen]), Some(2));
        }
    }
}

mod layout {
    use i3ipc::{
        event::{inner::WindowChange, Event},
        reply::{Node, NodeLayout, NodeType},
        I3Connection, I3EventListener, Subscription,
    };

    use std::collections::{HashMap, HashSet};
    use std::process::Command;

    use super::geometry::{
        auto_columns, physical_screens, snapped_width, split_direction, Rect, Screens,
    };

    type LayoutResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// Runs i3 commands, or prints them when `--dry-run` is set.
    struct Runner {
        commands: I3Connection,
        dry_run: bool,
        verbose: bool,
    }

    impl Runner {
        fn note(&self, message: impl std::fmt::Display) {
            if self.verbose {
                eprintln!("i3_n_column_layout: {message}");
            }
        }

        fn apply(&mut self, id: i64, action: &str, reason: &str) -> LayoutResult {
            self.command(&format!("[con_id={id}] {action}"), reason)
        }

        fn command(&mut self, command: &str, reason: &str) -> LayoutResult {
            if self.dry_run {
                self.note(reason);
                println!("{command}");
                return Ok(());
            }
            self.note(format!("{reason}: {command}"));
            let reply = self.commands.run_command(command)?;
            if let Some(failed) = reply.outcomes.into_iter().find(|r| !r.success) {
                let error = failed
                    .error
                    .unwrap_or_else(|| format!("i3 rejected {command}"));
                return Err(error.into());
            }
            Ok(())
        }

        fn tree(&mut self) -> LayoutResult<Node> {
            Ok(self.commands.get_tree()?)
        }
    }

    fn refresh_screens(screens: &mut Screens, runner: &Runner) -> LayoutResult {
        let output = Command::new("xrandr")
            .arg("--query")
            .env("LC_ALL", "C")
            .output()?;
        let status = output.status;
        if !status.success() {
            let message = String::from_utf8_lossy(&output.stderr);
            return Err(format!("xrandr --query failed ({status}): {}", message.trim()).into());
        }
        let active = physical_screens(&String::from_utf8_lossy(&output.stdout));
        if active.is_empty() {
            return Err("xrandr reported no active screens".into());
        }
        // i3_xrl groups screens at login. Ignore logical monitor edits, including
        // our own output notifications and explicit --all or -d selections.
        if !screens.is_empty() && active != *screens {
            let script = "connect_displays.rs";
            if runner.dry_run {
                runner.note("screens changed");
                println!("{script}");
            } else {
                runner.note(format!("screens changed, running {script}"));
                match Command::new(script).status() {
                    Ok(status) if status.success() => {}
                    Ok(status) => eprintln!("i3_n_column_layout: {script} failed ({status})"),
                    Err(error) => eprintln!("i3_n_column_layout: {script}: {error}"),
                }
            }
        }
        *screens = active;
        Ok(())
    }

    pub(crate) fn listen(fixed: Option<f64>, dry_run: bool, verbose: bool) -> LayoutResult {
        let mut listener = I3EventListener::connect()?;
        let mut runner = Runner {
            commands: I3Connection::connect()?,
            dry_run,
            verbose,
        };
        let mut screens = Screens::new();
        let mut placements = HashMap::new();
        if fixed.is_none() {
            listener.subscribe(&[
                Subscription::Window,
                Subscription::Workspace,
                Subscription::Output,
            ])?;
            refresh_screens(&mut screens, &runner)?;
            check_moves(&mut runner, &screens, &mut placements)?;
        } else {
            listener.subscribe(&[Subscription::Window])?;
        }
        for event in listener.listen() {
            let handled = match event? {
                Event::WindowEvent(event) => {
                    handle_window(&mut runner, &event.change, fixed, &screens)
                }
                Event::WorkspaceEvent(_) => check_moves(&mut runner, &screens, &mut placements),
                Event::OutputEvent(_) => refresh_screens(&mut screens, &runner)
                    .and_then(|()| check_moves(&mut runner, &screens, &mut placements)),
                _ => Ok(()),
            };
            if let Err(error) = handled {
                eprintln!("i3_n_column_layout: {error}");
            }
        }
        Ok(())
    }

    // A move event can still contain the source rectangle. Use the live tree
    // and track workspaces by ID so switching focus alone cannot trigger a reflow.
    fn check_moves(
        runner: &mut Runner,
        screens: &Screens,
        placements: &mut HashMap<i64, (i64, u32)>,
    ) -> LayoutResult {
        let tree = runner.tree()?;
        let mut live = HashSet::new();
        for output in &tree.nodes {
            for content in &output.nodes {
                for ws in &content.nodes {
                    if ws.nodetype != NodeType::Workspace {
                        continue;
                    }
                    live.insert(ws.id);
                    let focused = tree.focus.first() == Some(&output.id)
                        && content.focus.first() == Some(&ws.id);
                    // Seed hidden workspaces from their output. Their own bounds stay stale
                    // until i3 shows them, so defer subsequent updates until focus returns.
                    if !focused && placements.contains_key(&ws.id) {
                        continue;
                    }
                    let rect = if focused { ws.rect } else { output.rect };
                    let Some(count) = auto_columns(rect, screens.values()) else {
                        continue;
                    };
                    let old = placements.insert(ws.id, (output.id, count));
                    if let Some((id, n)) = old {
                        if id == output.id || n == count {
                            continue;
                        }
                        let unit = f64::from(ws.rect.2) / f64::from(count);
                        runner.note(format!(
                            "workspace {} moved to output {}: {} -> {} columns",
                            ws.name.as_deref().unwrap_or("?"),
                            output.name.as_deref().unwrap_or("?"),
                            n,
                            count
                        ));
                        if let Err(error) = reflow(runner, ws, count, unit) {
                            eprintln!("i3_n_column_layout: {error}");
                        }
                    }
                }
            }
        }
        placements.retain(|id, _| live.contains(id));
        Ok(())
    }

    fn is_split(node: &Node) -> bool {
        matches!(node.layout, NodeLayout::SplitH | NodeLayout::SplitV)
    }

    // Treat tabbed and stacked groups as one tile and never traverse floating children.
    fn tiles(node: &Node) -> u32 {
        if is_split(node) && !node.nodes.is_empty() {
            node.nodes.iter().map(tiles).sum()
        } else {
            1
        }
    }

    fn split_above(node: &Node, id: i64) -> Option<&Node> {
        match node.nodes.as_slice() {
            [first, _] if first.id == id && node.layout == NodeLayout::SplitH => Some(node),
            children => children.iter().find_map(|child| split_above(child, id)),
        }
    }

    fn reflow(runner: &mut Runner, group: &Node, columns: u32, unit: f64) -> LayoutResult {
        if !is_split(group) {
            return Ok(());
        }
        let horizontal = columns > 1;
        let axis = if horizontal { "h" } else { "v" };
        let children = group.nodes.as_slice();
        let id = match children {
            [] if group.focused && group.window.is_some() => {
                let reason = format!("focused tile, {columns} columns");
                return runner.apply(group.id, &format!("split {axis}"), &reason);
            }
            [] => return Ok(()),
            [child] => return reflow(runner, child, columns, unit),
            [first, ..] => first.id,
        };

        if horizontal && children.len() > usize::try_from(columns)? {
            // Split an overfull group into the first child and a stack of the rest.
            // The horizontal parent keeps the move within this group.
            let wrap = format!("layout splitv; [con_id={}] split h", group.id);
            runner.apply(id, &wrap, "wrap the overfull group")?;
            runner.apply(
                id,
                "move left; [con_id=__focused__] focus",
                "stack the rest",
            )?;
            if runner.dry_run {
                eprintln!("i3_n_column_layout: dry run stops here: wrapped group is not re-read");
                return Ok(());
            }
            let tree = runner.tree()?;
            let split = split_above(&tree, id).ok_or("i3 did not group the remaining tiles")?;
            return reflow(runner, split, columns, unit);
        }

        if horizontal != (group.layout == NodeLayout::SplitH) {
            // i3 changes the matched child's parent and may wrap a workspace's children.
            let layout = format!("layout split{axis}; [con_id=__focused__] focus");
            runner.apply(id, &layout, &format!("set the group to split{axis}"))?;
        }
        let shares = if horizontal {
            resize_columns(runner, children, columns, unit)?
        } else {
            vec![1; children.len()]
        };
        for (child, share) in children.iter().zip(shares) {
            reflow(runner, child, share, unit)?;
        }
        Ok(())
    }

    /// Whole-column shares per child, proportionally to tile counts and reserving
    /// one column per sibling, plus each child's right-edge shift in pixels (zero
    /// for the last child).
    fn column_shares(
        children: &[(u32, Option<f64>)],
        columns: u32,
        unit: f64,
    ) -> LayoutResult<(Vec<u32>, Vec<f64>)> {
        let mut remaining = columns;
        let mut total: u32 = children.iter().map(|&(weight, _)| weight).sum();
        let mut siblings = u32::try_from(children.len())?;
        let mut edge = 0.0;
        let mut shares = Vec::with_capacity(children.len());
        let mut deltas = Vec::with_capacity(children.len());
        for &(weight, percent) in children {
            siblings -= 1;
            let share = ((remaining * weight + total / 2) / total).clamp(1, remaining - siblings);
            shares.push(share);
            remaining -= share;
            total -= weight;
            edge += percent.ok_or("missing i3 split proportion")?;
            let delta =
                (unit * (f64::from(columns - remaining) - edge * f64::from(columns))).round();
            deltas.push(if siblings > 0 && delta.abs() >= 1.0 {
                delta
            } else {
                0.0
            });
        }
        Ok((shares, deltas))
    }

    fn resize_columns(
        runner: &mut Runner,
        children: &[Node],
        columns: u32,
        unit: f64,
    ) -> LayoutResult<Vec<u32>> {
        let weights: Vec<_> = children
            .iter()
            .map(|child| (tiles(child), child.percent))
            .collect();
        let (shares, deltas) = column_shares(&weights, columns, unit)?;
        let shifts: Vec<_> = children
            .iter()
            .zip(deltas)
            .filter(|(_, delta)| *delta != 0.0)
            .map(|(child, delta)| (child.id, delta))
            .collect();
        // Shift boundaries toward free space first. Absolute resizing would move
        // every sibling, undoing earlier widths in groups with three or more children.
        let left = shifts.iter().filter(|(_, dx)| *dx < 0.0);
        let right = shifts.iter().rev().filter(|(_, dx)| *dx > 0.0);
        for &(id, dx) in left.chain(right) {
            let action = if dx > 0.0 { "grow" } else { "shrink" };
            let resize = format!("resize {action} right {:.0} px", dx.abs());
            let reason = format!(
                "resize column by {:.0} px to share {columns} columns",
                dx.abs()
            );
            runner.apply(id, &resize, &reason)?;
        }
        Ok(shares)
    }

    // Walking only tiling children excludes all floating windows.
    fn focused_tile(parent: &Node, workspace: Option<Rect>) -> Option<(&Node, &Node, Rect)> {
        let workspace = if parent.nodetype == NodeType::Workspace {
            Some(parent.rect)
        } else {
            workspace
        };
        parent.nodes.iter().find_map(|child| {
            if child.focused {
                Some((child, parent, workspace?))
            } else {
                focused_tile(child, workspace)
            }
        })
    }

    fn handle_window(
        runner: &mut Runner,
        change: &WindowChange,
        fixed: Option<f64>,
        screens: &Screens,
    ) -> LayoutResult {
        let split = match change {
            WindowChange::Focus => true,
            WindowChange::New
            | WindowChange::Close
            | WindowChange::Move
            | WindowChange::FullscreenMode => false,
            _ => return Ok(()),
        };
        let tree = runner.tree()?;
        let Some((tile, parent, workspace)) = focused_tile(&tree, None) else {
            return Ok(());
        };
        let Some(n) = fixed.or_else(|| auto_columns(workspace, screens.values()).map(f64::from))
        else {
            return Ok(());
        };
        let width = f64::from(tile.rect.2);
        let total = f64::from(workspace.2);
        if split {
            let direction = split_direction(width, total, n);
            let reason = format!("container is {width:.0} of {total:.0} wide, {n} columns");
            runner.command(&format!("split {direction}"), &reason)?;
        } else if !matches!(parent.layout, NodeLayout::Tabbed | NodeLayout::Stacked)
            && parent.rect.1 == tile.rect.1
        {
            let target = snapped_width(width, total, n);
            let reason = format!("snap {width:.0} to {target:.0} of {total:.0} ({n} columns)");
            runner.command(&format!("resize set width {target:.0}"), &reason)?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::{column_shares, split_above, tiles};
        use i3ipc::reply::{Node, NodeBorder, NodeLayout, NodeType};

        fn node(id: i64, layout: NodeLayout, nodes: Vec<Node>) -> Node {
            Node {
                focus: Vec::new(),
                nodes,
                floating_nodes: Vec::new(),
                id,
                name: None,
                nodetype: NodeType::Con,
                border: NodeBorder::Normal,
                current_border_width: 2,
                layout,
                percent: None,
                rect: (0, 0, 0, 0),
                window_rect: (0, 0, 0, 0),
                deco_rect: (0, 0, 0, 0),
                geometry: (0, 0, 0, 0),
                window: None,
                window_properties: None,
                urgent: false,
                focused: false,
            }
        }

        #[test]
        fn shares_require_every_proportion() {
            let children = [(1, Some(0.5)), (1, None)];
            let error = column_shares(&children, 2, 960.0).unwrap_err();
            assert_eq!(error.to_string(), "missing i3 split proportion");
        }

        #[test]
        fn shares_split_columns_by_tile_count() {
            let children = [(1, Some(0.5)), (1, Some(0.5))];
            assert_eq!(
                column_shares(&children, 2, 960.0).unwrap(),
                (vec![1, 1], vec![0.0, 0.0])
            );
            let children = [(2, Some(2.0 / 3.0)), (1, Some(1.0 / 3.0))];
            assert_eq!(
                column_shares(&children, 3, 640.0).unwrap(),
                (vec![2, 1], vec![0.0, 0.0])
            );
            let three = [(1, Some(1.0 / 3.0)); 3];
            assert_eq!(
                column_shares(&three, 3, 100.0).unwrap(),
                (vec![1, 1, 1], vec![0.0, 0.0, 0.0])
            );
        }

        #[test]
        fn shares_report_edge_shifts() {
            let children = [(1, Some(0.2)), (1, Some(0.8))];
            let (shares, deltas) = column_shares(&children, 3, 100.0).unwrap();
            assert_eq!(shares, [2, 1]);
            assert_eq!(deltas, [140.0, 0.0]);
        }

        #[test]
        fn tiles_count_splits_and_ignore_floating_children() {
            let leaf = |id| node(id, NodeLayout::SplitH, Vec::new());
            let stacked = node(10, NodeLayout::Stacked, vec![leaf(1), leaf(2)]);
            let flat = node(20, NodeLayout::SplitH, vec![leaf(3), leaf(4), leaf(5)]);
            let mut root = node(30, NodeLayout::SplitV, vec![stacked, flat]);
            root.floating_nodes = vec![node(40, NodeLayout::SplitH, vec![leaf(6), leaf(7)])];
            assert_eq!(tiles(&root), 4);
            assert_eq!(tiles(&leaf(9)), 1);
        }

        #[test]
        fn split_above_finds_the_horizontal_parent_of_the_first_child() {
            let parent = node(
                7,
                NodeLayout::SplitH,
                vec![
                    node(5, NodeLayout::SplitH, Vec::new()),
                    node(6, NodeLayout::SplitH, Vec::new()),
                ],
            );
            let root = node(8, NodeLayout::SplitV, vec![parent]);
            assert_eq!(split_above(&root, 5).map(|found| found.id), Some(7));
            assert_eq!(split_above(&root, 6).map(|found| found.id), None);
        }
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    let fixed = match args.number_of_columns {
        Columns::Auto => None,
        Columns::Fixed(n) => Some(n),
    };
    if let Err(error) = layout::listen(fixed, args.dry_run, args.verbose) {
        eprintln!("i3_n_column_layout: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
