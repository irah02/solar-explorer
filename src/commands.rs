//! Everything the app can do, as commands: the keys, the palette
//! (Ctrl+Shift+P) and AI agents (`solar-explorer --mcp`) all use these.

use ripplet::command::{Value, json};
use ripplet::prelude::*;

use crate::Explorer;
use crate::data::{BODIES, SUN};
use crate::ephemeris;
use crate::scene::LIVE;

/// The fastest time may run, in days per second either way.
const MAX_SPEED: f32 = 3650.0;

pub fn find_body(name: &str) -> Option<usize> {
    BODIES.iter().position(|b| b.name.eq_ignore_ascii_case(name.trim()))
}

pub fn register(state: Explorer) {
    let last_speed = signal(match state.speed.get_untracked() {
        0.0 => 10.0,
        speed => speed,
    });
    let step = move |by: isize| {
        let n = BODIES.len() as isize;
        state.selected.update(|s| {
            let from = s.map_or(if by > 0 { -1 } else { n }, |i| i as isize);
            *s = Some((from + by).rem_euclid(n) as usize);
        })
    };
    command::register(
        Command::new("view.overview", "Show the whole Solar System")
            .category("Go")
            .keys("escape")
            .description("Flies back out to see every planet.")
            .enabled_when(move || state.selected.get().is_some())
            .run(move || state.selected.set(None)),
    );
    for (i, body) in BODIES.iter().enumerate() {
        command::register(
            Command::new(format!("go.{}", body.name.to_lowercase()), format!("Go to {}", with_article(i)))
                .category("Go")
                .no_automation()
                .run(move || state.selected.set(Some(i))),
        );
    }
    command::register(
        Command::new("view.next", "Next body")
            .category("Go")
            .keys("right")
            .no_automation()
            .run(move || step(1)),
    );
    command::register(
        Command::new("view.previous", "Previous body")
            .category("Go")
            .keys("left")
            .no_automation()
            .run(move || step(-1)),
    );
    command::register(
        Command::new("view.go", "Fly to a body")
            .description("Flies the camera to the Sun, a planet or the Moon.")
            .param(Param::string("body", "Its name, such as Saturn"))
            .hide_from_palette()
            .run_with(move |args| {
                let name: String = args.get("body")?;
                let i = find_body(&name).ok_or_else(|| {
                    format!(
                        "no `{name}` here: choose from {}",
                        BODIES.iter().map(|b| b.name).collect::<Vec<_>>().join(", ")
                    )
                })?;
                state.selected.set(Some(i));
                Ok(Value::Null)
            }),
    );

    command::register(
        Command::new("time.pause", "Pause or resume time")
            .category("Time")
            .keys("space")
            .no_automation()
            .run(move || {
                let speed = state.speed.get_untracked();
                if speed != 0.0 {
                    last_speed.set(speed);
                    state.speed.set(0.0);
                } else {
                    state.speed.set(last_speed.get_untracked());
                }
            }),
    );
    command::register(
        Command::new("time.live", "Live: the sky right now")
            .category("Time")
            .keys("n")
            .description("Shows this moment and follows the clock, second by second.")
            .run(move || state.speed.set(LIVE)),
    );
    command::register(
        Command::new("time.set", "Go to a date")
            .description("Shows the planets on a date (UTC). Time stops there unless it is already running.")
            .param(Param::string("date", "Like 2025-03-14 or 2025-03-14 06:58"))
            .hide_from_palette()
            .run_with(move |args| {
                let days = ephemeris::parse(&args.get::<String>("date")?)?;
                // Live time would jump straight back to now.
                if state.speed.get_untracked() == LIVE {
                    state.speed.set(0.0);
                }
                state.go_to(days);
                Ok(json!({ "date": ephemeris::iso(days) }))
            }),
    );
    command::register(
        Command::new("time.speed", "Set the speed of time")
            .description("Simulated days per real second. 0 pauses, negative runs backwards.")
            .param(Param::number("days_per_second", "Between -3650 and 3650"))
            .hide_from_palette()
            .run_with(move |args| {
                let speed: f32 = args.get("days_per_second")?;
                if !(-MAX_SPEED..=MAX_SPEED).contains(&speed) {
                    return Err(format!("days_per_second must be between -{MAX_SPEED} and {MAX_SPEED}"));
                }
                state.speed.set(speed);
                Ok(Value::Null)
            }),
    );
    command::register(
        Command::new("sky.info", "What is shown")
            .description(
                "The date shown (UTC), the speed of time, the body in view, and each planet's direction from \
                 the Sun as ecliptic longitude in degrees (the Moon's is from Earth).",
            )
            .hide_from_palette()
            .run_with(move |_| {
                let days = state.days.get_untracked();
                let longitudes: Vec<Value> = BODIES
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != SUN)
                    .map(|(_, b)| {
                        let degrees = b.orbit.angle(days).to_degrees();
                        json!({ "body": b.name, "longitude": (degrees * 10.0).round() / 10.0 })
                    })
                    .collect();
                Ok(json!({
                    "date": ephemeris::iso(days),
                    "live": state.speed.get_untracked() == LIVE,
                    "days_per_second": state.speed.get_untracked(),
                    "body": state.selected.get_untracked().map(|i| BODIES[i].name),
                    "longitudes": longitudes,
                }))
            }),
    );
}

fn with_article(i: usize) -> String {
    let name = BODIES[i].name;
    if matches!(name, "Sun" | "Moon") { format!("the {name}") } else { name.to_string() }
}
