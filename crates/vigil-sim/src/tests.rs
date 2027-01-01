use super::*;
use crate::outputs::{OutputSpec, PRESETS, Preset};

fn open(platform: &VigilPlatform, config: Option<vigil_config::Lock>) -> Simulator {
    Simulator::new(
        Mode::Login,
        platform.clone(),
        true,
        Duration::ZERO,
        None,
        config,
    )
}

fn run(simulator: &mut Simulator, commands: &[&str]) {
    for command in commands {
        control::parse(command)
            .and_then(|command| simulator.execute(command))
            .unwrap_or_else(|error| panic!("{command}: {error}"));
    }
}

fn refuses(simulator: &mut Simulator, command: &str) -> bool {
    control::parse(command)
        .and_then(|command| simulator.execute(command))
        .is_err()
}

fn picture(simulator: &mut Simulator, commands: &[&str]) -> Vec<u32> {
    run(simulator, commands);
    simulator.settle();
    simulator.frame()
}

fn connectors(simulator: &Simulator) -> Vec<&'static str> {
    simulator
        .outputs
        .specs()
        .iter()
        .map(|spec| spec.connector)
        .collect()
}

fn with_panel(simulator: &Simulator) -> Vec<&'static str> {
    simulator
        .outputs
        .states()
        .iter()
        .filter(|output| output.panel_visible)
        .map(|output| output.connector)
        .collect()
}

fn between(progress: f32) -> bool {
    progress > 0.0 && progress < 1.0
}

#[test]
fn every_moment_takes_a_plug_and_an_unplug_as_the_locker_does() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    let before = ["DP-1", "DP-2"];
    let joined = ["DP-1", "DP-2", "HDMI-A-1"];
    for (moment, cancels) in [
        ("frost", true),
        ("hold", true),
        ("wallpaper", true),
        ("committing", false),
        ("locked", false),
    ] {
        for (change, after) in [("hotplug", &joined[..]), ("unplug", &before[..1])] {
            let at = format!("{change} at {moment}");
            run(&mut simulator, &["preset dual-landscape"]);
            run(&mut simulator, &[&format!("goto {moment}")]);
            let (frost, wallpaper) = simulator.progress;
            let (mode, phase, shape) = match moment {
                "frost" => (
                    "Warning",
                    Some("prelock"),
                    between(frost) && wallpaper == 0.0,
                ),
                "hold" => ("Warning", Some("prelock"), frost == 1.0 && wallpaper == 0.0),
                "wallpaper" => (
                    "Warning",
                    Some("prelock"),
                    frost == 1.0 && between(wallpaper),
                ),
                "committing" => ("Warning", Some("committing"), wallpaper == 1.0),
                _ => ("Lock", None, wallpaper == 1.0),
            };
            assert_eq!(format!("{:?}", simulator.mode), mode, "{at}");
            assert_eq!(simulator.warning_phase().as_deref(), phase, "{at}");
            assert!(shape, "{at} starts from {frost} and {wallpaper}");
            assert_eq!(connectors(&simulator), before, "{at}");

            run(&mut simulator, &[change]);
            assert_eq!(connectors(&simulator), after, "{at}");
            assert_eq!(simulator.mode == Mode::Login, cancels, "{at}");
            if moment == "committing" {
                assert_eq!(simulator.warning_phase(), phase.map(str::to_owned), "{at}");
                assert!(
                    with_panel(&simulator).is_empty(),
                    "{at} showed the card early"
                );
                run(&mut simulator, &["commit"]);
            }
            if !cancels {
                assert_eq!(simulator.mode, Mode::Lock, "{at}");
                assert_eq!(simulator.warning_phase(), None, "{at}");
            }
            assert_eq!(with_panel(&simulator), ["DP-1"], "{at}");
        }
    }
}

#[test]
fn a_held_lock_is_granted_by_resume_advance_and_commit_alone() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    for (command, granted) in [
        ("pause", false),
        ("cancel", false),
        ("focus next", false),
        ("resume", true),
        ("advance 1", true),
        ("commit", true),
    ] {
        run(&mut simulator, &["goto committing", command]);
        assert_eq!(simulator.mode == Mode::Lock, granted, "{command}");
    }
}

#[test]
fn a_warning_ends_in_the_same_picture_as_the_state_it_leads_to() {
    let platform = VigilPlatform::install().unwrap();
    for (warned, direct) in [
        (&["goto hold", "cancel"][..], &["state login"][..]),
        (
            &[
                "preset dual-landscape",
                "goto wallpaper",
                "commit",
                "advance 1000",
            ],
            &["preset dual-landscape", "state lock"],
        ),
        (
            &[
                "preset portrait-landscape",
                "goto committing",
                "hotplug",
                "commit",
                "advance 1000",
            ],
            &["preset portrait-landscape", "hotplug", "state lock"],
        ),
    ] {
        let handed_over = picture(&mut open(&platform, None), warned);
        let expected = picture(&mut open(&platform, None), direct);
        assert!(
            handed_over == expected,
            "{warned:?} differs from {direct:?}"
        );
    }
}

#[test]
fn the_card_fades_in_after_the_lock_and_then_nothing_draws() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    let entering = picture(&mut simulator, &["goto locked"]);
    assert!(
        simulator.elements.iter().all(|e| between(e.progress)),
        "{:?}",
        simulator.elements
    );
    assert!(simulator.timeline_runs());
    let locked = picture(&mut simulator, &["advance 1000"]);
    assert!(entering != locked, "the card was already up");
    assert!(!simulator.timeline_runs(), "the lock never settles");
    let drawn = simulator.outputs.revision();
    for _ in 0..3 {
        simulator.update();
        assert!(!simulator.outputs.needs_present(), "a settled lock draws");
    }
    assert_eq!(simulator.outputs.revision(), drawn);
}

#[test]
fn unplugging_the_last_output_is_survivable_in_every_state() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    for (state, after) in [
        ("state login", Mode::Login),
        ("state lock", Mode::Lock),
        ("goto frost", Mode::Login),
        ("goto hold", Mode::Login),
        ("goto wallpaper", Mode::Login),
        ("goto committing", Mode::Lock),
        ("goto locked", Mode::Lock),
    ] {
        run(
            &mut simulator,
            &["preset laptop-only", state, "unplug eDP-1"],
        );
        assert!(connectors(&simulator).is_empty(), "{state}");
        for command in ["unplug", "unplug eDP-1", "focus next", "origin next"] {
            assert!(refuses(&mut simulator, command), "{state}: {command}");
        }
        let empty = picture(&mut simulator, &[]);
        assert!(empty.iter().any(|pixel| *pixel != empty[0]), "{state}");
        if simulator.mode == Mode::Warning {
            run(&mut simulator, &["commit"]);
        }
        run(&mut simulator, &["hotplug"]);
        assert_eq!(simulator.mode, after, "{state}");
        assert_eq!(with_panel(&simulator), ["eDP-1"], "{state}");
        assert!(picture(&mut simulator, &[]) != empty, "{state}");
    }
}

#[test]
fn focus_and_origin_follow_the_locker_rules() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    for (commands, focused, origin) in [
        (&["preset dual-landscape"][..], "DP-1", Some("DP-1")),
        (&["focus DP-2"], "DP-2", Some("DP-1")),
        (&["focus next"], "DP-1", Some("DP-1")),
        (&["origin DP-2"], "DP-2", Some("DP-2")),
        (&["focus DP-1", "hotplug"], "DP-2", Some("DP-2")),
        (&["unplug DP-1"], "HDMI-A-1", Some("DP-2")),
        (&["unplug HDMI-A-1"], "DP-2", Some("DP-2")),
        (&["hotplug", "unplug DP-2"], "HDMI-A-1", None),
        (&["origin next"], "HDMI-A-1", Some("HDMI-A-1")),
    ] {
        run(&mut simulator, commands);
        let states = simulator.outputs.states();
        let named = |wanted: fn(&OutputState) -> bool| -> Vec<&str> {
            states
                .iter()
                .filter(|output| wanted(output))
                .map(|output| output.connector)
                .collect()
        };
        assert_eq!(named(|output| output.focused), [focused], "{commands:?}");
        assert_eq!(
            named(|output| output.panel_visible),
            [focused],
            "{commands:?}"
        );
        let at_origin = named(|output| output.origin);
        assert_eq!(at_origin, Vec::from_iter(origin), "{commands:?}");
        assert!(
            states
                .iter()
                .all(|output| output.origin == (output.position == (0, 0)))
        );
    }
    for command in ["focus DP-9", "origin DP-9", "unplug DP-9"] {
        assert!(refuses(&mut simulator, command), "{command}");
    }
}

#[test]
fn moving_the_origin_keeps_the_monitors_where_they_stand() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    run(
        &mut simulator,
        &["preset portrait-landscape", "origin DP-2"],
    );
    run(&mut simulator, &["hotplug"]);
    let positions: Vec<_> = simulator
        .outputs
        .states()
        .iter()
        .map(|output| (output.connector, output.position))
        .collect();
    assert_eq!(
        positions,
        [
            ("DP-1", (-1080, 0)),
            ("DP-2", (0, 0)),
            ("HDMI-A-1", (1920, 0))
        ]
    );
}

#[test]
fn every_preset_connects_monitors_of_their_own_size_scale_and_rotation() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    let wide = |connector, x| (connector, (x, 0), (1920, 1080), (1920, 1080), 1.0, 0);
    let laptop = ("eDP-1", (0, 0), (1280, 800), (1280, 800), 1.0, 0);
    for (preset, expected) in [
        ("laptop-only", vec![laptop]),
        ("dual-landscape", vec![wide("DP-1", 0), wide("DP-2", 1920)]),
        (
            "portrait-landscape",
            vec![
                ("DP-1", (0, 0), (1920, 1080), (1080, 1920), 1.0, 1),
                wide("DP-2", 1080),
            ],
        ),
        (
            "fractional",
            vec![
                ("eDP-1", (0, 0), (2560, 1600), (2560, 1600), 1.5, 0),
                wide("DP-1", 1707),
            ],
        ),
        ("hotplug", vec![laptop]),
    ] {
        run(&mut simulator, &[&format!("preset {preset}")]);
        let states = simulator.outputs.states();
        let got: Vec<_> = states
            .iter()
            .map(|output| {
                (
                    output.connector,
                    output.position,
                    output.panel_size,
                    output.scene_size,
                    output.scale,
                    output.transform,
                )
            })
            .collect();
        assert_eq!(got, expected, "{preset}");
        run(&mut simulator, &["hotplug"]);
        assert_eq!(connectors(&simulator).len(), expected.len() + 1, "{preset}");
        assert!(refuses(&mut simulator, "hotplug"), "{preset}");
    }
}

#[test]
fn a_preset_change_keeps_the_moment_on_every_new_output() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    run(&mut simulator, &["goto hold", "preset dual-landscape"]);
    assert_eq!(simulator.warning_phase().as_deref(), Some("prelock"));
    let later = picture(&mut simulator, &[]);
    let mut other = open(&platform, None);
    let first = picture(&mut other, &["preset dual-landscape", "goto hold"]);
    assert!(later == first, "the new outputs do not show the warning");
}

fn alone(panel: (u32, u32), transform: u8) -> &'static Preset {
    let spec = OutputSpec {
        connector: "TEST-1",
        position: (0, 0),
        panel,
        scale: 1.0,
        transform,
    };
    Box::leak(Box::new(Preset {
        name: "test",
        label: "TEST",
        connected: Box::leak(Box::new([spec])),
        spare: &[],
    }))
}

#[test]
fn a_rotated_monitor_scans_out_turned_and_shows_upright() {
    let platform = VigilPlatform::install().unwrap();
    let (width, height) = (540, 800);
    let shown = |transform: u8, panel: (u32, u32)| {
        let mut simulator = open(&platform, None);
        simulator.outputs.load(alone(panel, transform));
        let frame = picture(&mut simulator, &["state lock"]);
        let output = &simulator.outputs.connected()[0];
        assert_eq!(output.window.scene_size(), (width, height));
        (output.pixels.clone(), frame)
    };
    let (upright, frame) = shown(0, (width, height));
    let pixel = |panel: &[u8], stride: u32, x: u32, y: u32| {
        let at = (y * stride + x) as usize * 4;
        [panel[at], panel[at + 1], panel[at + 2]]
    };
    let last = (width - 1, height - 1);
    type Turn = fn((u32, u32), (u32, u32)) -> (u32, u32);
    let turns: [(u8, (u32, u32), Turn); 3] = [
        (1, (height, width), |(x, y), (right, _)| (y, right - x)),
        (2, (width, height), |(x, y), (right, bottom)| {
            (right - x, bottom - y)
        }),
        (3, (height, width), |(x, y), (_, bottom)| (bottom - y, x)),
    ];
    for (transform, panel, turn) in turns {
        let (turned, turned_frame) = shown(transform, panel);
        assert!(
            turned != upright,
            "transform {transform} left the panel as is"
        );
        for y in 0..height {
            for x in 0..width {
                let (panel_x, panel_y) = turn((x, y), last);
                assert_eq!(
                    pixel(&turned, panel.0, panel_x, panel_y),
                    pixel(&upright, width, x, y),
                    "transform {transform} at ({x}, {y})"
                );
            }
        }
        assert!(
            turned_frame == frame,
            "transform {transform} is not upright"
        );
    }
}

#[test]
fn a_lone_laptop_fills_the_window_pixel_for_pixel() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    let frame = picture(&mut simulator, &["state lock"]);
    let panel = simulator.outputs.connected()[0].pixels.as_chunks::<4>().0;
    assert_eq!(panel.len(), frame.len());
    for (at, (shown, [blue, green, red, _])) in frame.iter().zip(panel).enumerate() {
        assert_eq!(*shown, u32::from_be_bytes([0, *red, *green, *blue]), "{at}");
    }
}

#[test]
fn every_monitor_stays_whole_beside_the_board_and_apart_from_its_neighbours() {
    for preset in &PRESETS {
        let mut specs = preset.connected.to_vec();
        specs.extend(preset.spare);
        for count in 1..=specs.len() {
            for (stage, left) in [(Stage::Full, 0), (Stage::BesideBoard, board::WIDTH)] {
                let areas = compose::arrange(&specs[..count], stage);
                assert_eq!(areas.len(), count);
                for (at, (area, spec)) in areas.iter().zip(&specs).enumerate() {
                    let name = format!("{} {count} {stage:?} {}", preset.name, spec.connector);
                    assert!(area.x >= left && area.right() <= WIDTH, "{name}: {area:?}");
                    assert!(area.bottom() <= HEIGHT, "{name}: {area:?}");
                    let (width, height) = spec.scene();
                    let wide = f64::from(area.w) / f64::from(area.h);
                    let want = f64::from(width) / f64::from(height);
                    assert!((wide / want - 1.0).abs() < 0.03, "{name}: {area:?}");
                    if at > 0 {
                        assert!(areas[at - 1].right() < area.x, "{name}: {area:?}");
                    }
                }
            }
        }
    }
    let laptop = compose::arrange(PRESETS[0].connected, Stage::Full);
    assert_eq!(laptop, [vigil_core::Rect::new(0, 0, WIDTH, HEIGHT)]);
}

#[test]
fn the_pointer_focuses_the_monitor_under_it_and_moves_in_its_pixels() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    for preset in &PRESETS {
        run(
            &mut simulator,
            &[&format!("preset {}", preset.name), "hotplug"],
        );
        for drawer in ["drawer close", "drawer open"] {
            run(&mut simulator, &[drawer]);
            let specs = simulator.outputs.specs();
            let areas = compose::arrange(&specs, simulator.stage());
            for (index, area) in areas.iter().enumerate().rev() {
                let name = format!("{} {drawer} {}", preset.name, specs[index].connector);
                let x = f64::from(area.x) + f64::from(area.w) * 0.25;
                let y = f64::from(area.y) + f64::from(area.h) * 0.75;
                simulator.pointer_moved(x, y + 1.0);
                assert_eq!(simulator.outputs.focused(), Some(index), "{name}");
                simulator.pointer_moved(x, y);
                let (width, height) = specs[index].scene();
                let (got_x, got_y) = simulator.outputs.connected()[index].window.pointer();
                assert!(
                    (got_x - f64::from(width) * 0.25).abs() < 1.0,
                    "{name}: {got_x}"
                );
                assert!(
                    (got_y - f64::from(height) * 0.75).abs() < 1.0,
                    "{name}: {got_y}"
                );
            }
        }
    }
}

#[test]
fn crossing_to_another_monitor_is_not_activity_but_moving_on_it_is() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    run(
        &mut simulator,
        &["preset dual-landscape", "goto hold", "resume"],
    );
    simulator.warning_input_after = Instant::now();
    let areas = compose::arrange(&simulator.outputs.specs(), Stage::Full);
    let center = |at: usize| {
        let area = areas[at];
        (
            f64::from(area.x + area.w / 2),
            f64::from(area.y + area.h / 2),
        )
    };
    for at in [0, 1, 0, 1] {
        let (x, y) = center(at);
        simulator.pointer_moved(x, y);
        assert_eq!(simulator.outputs.focused(), Some(at));
        assert_eq!(simulator.mode, Mode::Warning, "crossing cancelled it");
    }
    let (x, y) = center(1);
    simulator.pointer_moved(x + 20.0, y);
    assert_eq!(simulator.mode, Mode::Login);
}

#[test]
fn moments_sit_inside_the_phases_of_the_configured_policy() {
    let platform = VigilPlatform::install().unwrap();
    let config = |duration_ms, frost_in_ms, wallpaper_in_ms| {
        let mut lock = vigil_config::Lock::default();
        lock.warning.duration_ms = duration_ms;
        lock.warning.frost_in_ms = frost_in_ms;
        lock.warning.wallpaper_in_ms = wallpaper_in_ms;
        lock
    };
    for (lock, missing) in [
        (config(0, 1_500, 1_500), &[][..]),
        (config(60_000, 9_000, 20_000), &[]),
        (config(3_000, 2_000, 1_500), &["hold"]),
        (config(3_000, 0, 1_000), &["frost"]),
        (config(1_000, 500, 4_000), &["hold"]),
    ] {
        let mut simulator = open(&platform, Some(lock.clone()));
        for moment in Moment::ALL {
            let command = format!("goto {}", moment.name());
            let at = format!("{command} with {:?}", lock.warning);
            if missing.contains(&moment.name()) {
                assert!(refuses(&mut simulator, &command), "{at}");
                continue;
            }
            run(&mut simulator, &[&command]);
            let (frost, wallpaper) = simulator.progress;
            let reached = match moment {
                Moment::Frost => between(frost),
                Moment::Hold => frost == 1.0 && wallpaper == 0.0,
                Moment::Wallpaper => between(wallpaper),
                Moment::Committing => simulator.warning_phase().as_deref() == Some("committing"),
                Moment::Locked => simulator.mode == Mode::Lock && simulator.timeline_runs(),
            };
            assert!(reached, "{at}: frost {frost}, wallpaper {wallpaper}");
            assert!(simulator.paused, "{at}");
        }
    }
    let mut simulator = open(&platform, Some(config(3_000, 1_000, 0)));
    assert!(refuses(&mut simulator, "goto wallpaper"));
}

#[test]
fn a_click_on_the_board_runs_the_button_under_it() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    run(&mut simulator, &["drawer open"]);
    let click = |simulator: &mut Simulator, label: &str| {
        let button = board::buttons()
            .into_iter()
            .find(|button| button.item.label == label)
            .unwrap_or_else(|| panic!("no button {label}"));
        let area = button.area;
        simulator.pointer_moved(f64::from(area.x + 1), f64::from(area.y + 1));
        simulator.board_click();
    };
    for preset in &PRESETS {
        click(&mut simulator, preset.label);
        let connected: Vec<_> = preset.connected.iter().map(|spec| spec.connector).collect();
        assert_eq!(connectors(&simulator), connected, "{}", preset.label);
    }
    click(&mut simulator, "PLUG OUTPUT");
    assert_eq!(connectors(&simulator), ["eDP-1", "DP-1"]);
    click(&mut simulator, "NEXT FOCUS");
    assert_eq!(with_panel(&simulator), ["DP-1"]);
    click(&mut simulator, "COMMITTING");
    assert_eq!(simulator.warning_phase().as_deref(), Some("committing"));
    click(&mut simulator, "PAUSE / RESUME");
    assert_eq!(simulator.mode, Mode::Lock);
}

fn login(simulator: &Simulator) -> LoginState {
    simulator.login_state().expect("the login is shown")
}

#[test]
fn every_monitor_shows_the_login_as_far_as_it_has_come() {
    let platform = VigilPlatform::install().unwrap();
    for steps in [
        &["type wrong", "press enter"][..],
        &["user 1", "press enter"],
        &["user 1", "press enter", "press escape"],
        &["session 1", "type vigil", "press enter"],
    ] {
        let mut before = vec!["preset dual-landscape", "hotplug"];
        before.extend(steps);
        let mut after = steps.to_vec();
        after.extend(["preset dual-landscape", "hotplug"]);
        let shown_live = picture(&mut open(&platform, None), &before);
        let shown_late = picture(&mut open(&platform, None), &after);
        assert!(shown_live == shown_late, "{steps:?}");
    }
}

#[test]
fn a_new_start_forgets_the_login_before_it() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    let fresh = login(&simulator);
    for command in ["state login", "login listed"] {
        run(
            &mut simulator,
            &["session 1", "user 1", "press enter", "type 12", command],
        );
        assert_eq!(login(&simulator), fresh, "{command}");
    }
    run(&mut simulator, &["type vigil", "press enter"]);
    assert_eq!(login(&simulator).phase, "complete");
}

#[test]
fn login_commands_are_refused_where_no_login_is_shown() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    run(&mut simulator, &["state lock"]);
    assert!(simulator.login_state().is_none());
    for command in [
        "type vigil",
        "press enter",
        "user 0",
        "session 0",
        "power reboot",
    ] {
        assert!(refuses(&mut simulator, command), "{command}");
    }
}

#[test]
fn the_letter_that_opens_the_drawer_can_be_typed_into_the_login() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    let letter = Key::Character("d".into());
    assert_eq!(simulator.shortcut(&letter), None);
    run(&mut simulator, &["state lock"]);
    assert_eq!(
        simulator.shortcut(&letter),
        Some(ControlCommand::Drawer(None))
    );
}

#[test]
fn no_answer_reaches_the_trace() {
    let platform = VigilPlatform::install().unwrap();
    let mut simulator = open(&platform, None);
    run(
        &mut simulator,
        &[
            "user 4",
            "type mallory",
            "press enter",
            "type hunter2",
            "press enter",
        ],
    );
    assert!(refuses(&mut simulator, "type two words"));
    let trace = simulator.trace.borrow().join("\n");
    for hidden in ["mallory", "hunter2", "two", "keysym"] {
        assert!(!trace.contains(hidden), "{hidden} is in {trace}");
    }
}

#[test]
fn a_scenario_writes_the_frame_it_reports() {
    let platform = VigilPlatform::install().unwrap();
    let path = std::env::temp_dir().join(format!("vigil-sim-export-{}.png", std::process::id()));
    let source = format!(
        "mode = \"lock\"\ncommands = [\"preset dual-landscape\", \"drawer open\", \"export {}\"]\n",
        path.display()
    );
    let result = play_scenario(platform, &source).unwrap();
    let image = image::open(&path).unwrap().into_rgba8();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(image.dimensions(), (WIDTH, HEIGHT));
    let written: Vec<u32> = image
        .into_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[red, green, blue, _]| u32::from_be_bytes([0, *red, *green, *blue]))
        .collect();
    assert_eq!(frame_hash(&written), result.frame_hash);
    assert_eq!(result.outputs.len(), 2);
}
