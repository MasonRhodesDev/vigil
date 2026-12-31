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
}
