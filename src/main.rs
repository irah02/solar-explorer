//! Solar System Explorer, built with Ripplet on GPUI.
//!
//! `cargo run --release`
//!
//! Drag to orbit the camera, scroll to zoom, click a planet to fly to it.

// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod data;
mod ephemeris;
mod globe;
mod math;
mod scene;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent, canvas};
use ripplet::prelude::*;

use data::{BODIES, SUN};
use globe::Textures;
use gpui::Div;
use scene::{LIVE, Scene};

/// App-wide state, shared through context.
#[derive(Clone, Copy)]
struct Explorer {
    selected: Signal<Option<usize>>,
    /// Simulated Earth days per real second. Remembered between launches.
    speed: Signal<f32>,
    /// The note last shown for each body (`OVERVIEW` for the overview),
    /// remembered between launches.
    notes: SignalMap<usize, usize>,
    /// The date shown, in days since J2000 to the minute: the scene's own
    /// time, sampled a few times a second.
    days: Signal<f64>,
    /// A date to jump to, and how many jumps there were (so that asking for
    /// the same date twice jumps twice).
    jump: Signal<(u64, f64)>,
    /// Body, latitude and longitude under the cursor.
    readout: Signal<Option<(usize, f32, f32)>>,
    textures_ready: Signal<bool>,
    /// Why the surface maps couldn't be loaded, if they couldn't.
    textures_error: Signal<Option<SharedString>>,
}

/// `notes` key for the overview (no body selected).
const OVERVIEW: usize = usize::MAX;

impl Explorer {
    fn new(selected: Option<usize>) -> Explorer {
        let now = ephemeris::now();
        Explorer {
            selected: signal(selected),
            speed: persisted("speed", 10.0),
            notes: persisted_map("notes"),
            days: signal(now),
            jump: signal((0, now)),
            readout: signal(None),
            textures_ready: signal(false),
            textures_error: signal(None),
        }
    }

    /// Shows the sky on a date (days since J2000).
    fn go_to(&self, days: f64) {
        batch(|| {
            self.jump.update(|(n, to)| (*n, *to) = (*n + 1, days));
            self.days.set(days);
        });
    }

    fn note_key(&self) -> usize {
        self.selected.get().unwrap_or(OVERVIEW)
    }

    /// Index of the current note for the selected body (tracked).
    fn note(&self) -> usize {
        let key = self.note_key();
        self.notes.with(&key, |n| n.copied().unwrap_or(0))
    }

    fn next_note(&self) {
        let key = self.selected.get_untracked().unwrap_or(OVERVIEW);
        self.notes.upsert(key, || 0, |n| *n += 1);
    }
}

// ---------------------------------------------------------------------------
// Visual language: an observatory atlas. Ink, warm paper-white type, one
// amber accent, hairlines instead of boxes, serif names, mono figures.
// ---------------------------------------------------------------------------

const SERIF: &str = "Instrument Serif";
const MONO: &str = "IBM Plex Mono";

fn ink() -> Hsla {
    hsla(228. / 360., 0.35, 0.025, 1.)
}
fn paper() -> Hsla {
    hsla(38. / 360., 0.30, 0.91, 1.)
}
fn dim() -> Hsla {
    hsla(36. / 360., 0.07, 0.60, 1.)
}
fn faint() -> Hsla {
    hsla(36. / 360., 0.07, 0.60, 0.35)
}
fn hairline() -> Hsla {
    hsla(38. / 360., 0.30, 0.91, 0.14)
}
fn amber() -> Hsla {
    hsla(38. / 360., 0.78, 0.63, 1.)
}

/// Small uppercase monospace label.
fn caps(text: impl Into<SharedString>) -> Div {
    div().font_family(MONO).text_size(px(10.5)).text_color(dim()).child(text.into())
}

const SPEEDS: [(f32, &str); 6] =
    [(0.0, "Pause"), (LIVE, "Live"), (1.0, "1 d/s"), (10.0, "10 d/s"), (60.0, "2 mo/s"), (365.0, "1 yr/s")];

fn main() {
    App::new("Solar System")
        .app_id("dev.ripplet.SolarExplorer")
        .size(1360., 840.)
        .automation(true)
        .font(include_bytes!("../assets/fonts/InstrumentSerif-Regular.ttf"))
        .font(include_bytes!("../assets/fonts/InstrumentSerif-Italic.ttf"))
        .font(include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"))
        .font(include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf"))
        .run(|| {
            // `--focus saturn` starts at a body (handy for demos).
            let initial = std::env::args()
                .skip_while(|a| a != "--focus")
                .nth(1)
                .and_then(|name| commands::find_body(&name));
            app(Explorer::new(initial))
        });
}

fn app(state: Explorer) -> Component {
    component(move || {
        provide_context(state);
        commands::register(state);
        move |_, _| {
            div()
                .size_full()
                .relative()
                .bg(ink())
                .text_color(paper())
                .child(viewport())
                // Overlays are cached: the scene repaints every frame, they don't.
                .child(
                    sidebar().cached(
                        StyleRefinement::default()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(scene::SIDEBAR_WIDTH)),
                    ),
                )
                .child(
                    clock().cached(
                        StyleRefinement::default().absolute().top_0().right_0().w(px(560.)).h(px(96.)),
                    ),
                )
                .child(
                    rail().cached(
                        StyleRefinement::default().absolute().left_0().right_0().bottom_0().h(px(112.)),
                    ),
                )
                .child(command_palette())
        }
    })
}

// ---------------------------------------------------------------------------
// 3D viewport
// ---------------------------------------------------------------------------

fn viewport() -> Component {
    component_with(|_, cx| {
        let state = expect_context::<Explorer>();
        let scene = Rc::new(RefCell::new(Scene::new()));
        scene.borrow_mut().reduce_motion = cx.reduce_motion();
        {
            let scene = scene.clone();
            watch(move || state.selected.get(), move |selected, _| scene.borrow_mut().focus(*selected), true);
        }
        {
            let scene = scene.clone();
            watch(move || state.jump.get(), move |(_, days), _| scene.borrow_mut().seek(*days), true);
        }
        // Decode the 2k textures off the UI thread, then switch from flat
        // shading to photoreal.
        let textures =
            resource(|| (), |_| async { spawn_background(async { Textures::load().map(Arc::new) }).await });
        {
            let scene = scene.clone();
            effect(move || match textures.state() {
                AsyncState::Ready(t) => {
                    scene.borrow_mut().textures = Some(t);
                    state.textures_ready.set(true);
                }
                AsyncState::Failed(e) => {
                    eprintln!("solar-explorer: surface maps unavailable: {e}");
                    state.textures_error.set(Some(e));
                }
                AsyncState::Loading => {}
            });
        }
        // Sample the simulation clock for the (cached) clock overlay.
        {
            let scene = scene.clone();
            let task = spawn_local(async move {
                loop {
                    sleep(std::time::Duration::from_millis(200)).await;
                    let (days, readout) = {
                        let s = scene.borrow();
                        (s.days, s.readout)
                    };
                    state.days.set((days * 1440.0).floor() / 1440.0);
                    state.readout.set(readout);
                }
            });
            on_cleanup(move || drop(task));
        }

        move |_, _| {
            let (dragging, hovering) = {
                let s = scene.borrow();
                (s.is_dragging(), s.hovered.is_some())
            };
            let paint_scene = scene.clone();
            let (wheel, down, moved, up, up_out) =
                (scene.clone(), scene.clone(), scene.clone(), scene.clone(), scene.clone());
            div()
                .absolute()
                .inset_0()
                .when(dragging, |d| d.cursor_grabbing())
                .when(!dragging && hovering, |d| d.cursor_pointer())
                .on_scroll(move |e: &ScrollEvent, _, _| {
                    let delta = e.delta.pixel_delta(px(24.)).y / px(1.);
                    wheel.borrow_mut().scroll(delta);
                })
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, _| {
                    down.borrow_mut().mouse_down(e.position)
                })
                .on_mouse_move(move |e: &MouseMoveEvent, _, _| {
                    moved.borrow_mut().mouse_move(e.position, e.pressed_button == Some(MouseButton::Left))
                })
                .on_mouse_up(MouseButton::Left, move |e: &MouseUpEvent, _, _| {
                    // Release the borrow before writing the signal: the
                    // selection watcher borrows the scene to start a flight.
                    let picked = up.borrow_mut().mouse_up(e.position);
                    if picked.is_some() {
                        state.selected.set(picked);
                    }
                })
                .on_mouse_up_out(MouseButton::Left, move |e: &MouseUpEvent, _, _| {
                    up_out.borrow_mut().mouse_up(e.position);
                })
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, cx| {
                            let speed = state.speed.get_untracked();
                            let selected = state.selected.get_untracked();
                            paint_scene.borrow_mut().paint(bounds, window, cx, speed, selected);
                        },
                    )
                    .size_full(),
                )
        }
    })
}

// ---------------------------------------------------------------------------
// Sidebar: the atlas entry for the selected body
// ---------------------------------------------------------------------------

const OVERVIEW_NOTES: [&str; 3] = [
    "The Solar System formed about 4.6 billion years ago from a collapsing cloud of gas and dust.",
    "Sunlight takes more than four hours to reach Neptune.",
    "At their average distance, all the planets would fit side by side between Earth and the Moon.",
];

fn sidebar() -> Component {
    component(|| {
        let state = expect_context::<Explorer>();
        move |_, _| {
            let selected = state.selected.get();
            let note_index = state.note();

            let (kicker, name, kind, figures, note, notes): (
                String,
                String,
                String,
                Vec<(&str, String)>,
                &str,
                usize,
            ) = match selected {
                None => (
                    "An orrery".into(),
                    "The Solar System".into(),
                    "One star, eight planets, and a great deal of empty space".into(),
                    vec![
                        ("Age", "4.6 billion yr".into()),
                        ("Span", "≈ 60 AU".into()),
                        ("Planets", "8".into()),
                        ("Scale", "Compressed".into()),
                    ],
                    OVERVIEW_NOTES[note_index % OVERVIEW_NOTES.len()],
                    OVERVIEW_NOTES.len(),
                ),
                Some(i) => {
                    let b = &BODIES[i];
                    let kicker = match (i, b.parent) {
                        (SUN, _) => "Star".to_string(),
                        (_, Some(p)) => format!("Satellite of {}", BODIES[p].name),
                        _ => {
                            let n = BODIES[..=i].iter().filter(|b| b.au.is_some()).count();
                            format!(
                                "Planet {} from the Sun",
                                ["I", "II", "III", "IV", "V", "VI", "VII", "VIII"][n - 1]
                            )
                        }
                    };
                    let distance = match (b.au, b.parent) {
                        (Some(au), _) => format!("{au} AU"),
                        (None, Some(_)) => "384,400 km".into(),
                        (None, None) => "—".into(),
                    };
                    let year = if i == SUN {
                        "230 million yr".to_string()
                    } else if b.orbit.period > 730.0 {
                        format!("{:.1} yr", b.orbit.period / 365.25)
                    } else {
                        format!("{:.2} d", b.orbit.period)
                    };
                    (
                        kicker,
                        b.name.to_string(),
                        b.kind.to_string(),
                        vec![
                            ("Radius", format!("{} km", group(b.radius_km as u64))),
                            (if b.parent.is_some() { "From Earth" } else { "From Sun" }, distance),
                            (if i == SUN { "Galactic year" } else { "Year" }, year),
                            ("Day", b.day.to_string()),
                            (if i == SUN { "Family" } else { "Moons" }, b.moons.to_string()),
                            ("Temperature", b.temperature.to_string()),
                        ],
                        b.trivia[note_index % b.trivia.len()],
                        b.trivia.len(),
                    )
                }
            };

            let grid =
                div().flex().flex_wrap().gap_y_5().children(figures.into_iter().map(|(label, value)| {
                    div()
                        .w(px(180.))
                        .pr_4()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(caps(label.to_uppercase()))
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(px(14.))
                                .line_height(px(19.))
                                .child(selectable_text(value).key(label)),
                        )
                }));

            // The note can be selected and copied; only "NEXT" turns the page.
            let note_block = div()
                .id("note")
                .occlude()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(caps(format!("NOTE {:02} / {:02}", note_index % notes + 1, notes)))
                        .child(
                            div()
                                .id("next-note")
                                .cursor_pointer()
                                .on_click(move |_, _, _| state.next_note())
                                .tooltip(tooltip("Next note (remembered for each body)"))
                                .child(caps("NEXT →").text_color(amber())),
                        ),
                )
                .child(
                    div()
                        .font_family(SERIF)
                        .italic()
                        .text_size(px(21.))
                        .line_height(px(27.))
                        .child(selectable_text(note).key("note-text")),
                );

            // Earth and the Moon link to each other.
            let related = selected.and_then(|i| {
                let other = match (i, BODIES[i].parent) {
                    (_, Some(p)) => Some(p),
                    (i, None) => BODIES.iter().position(|b| b.parent == Some(i)),
                }?;
                let label = if BODIES[i].parent.is_some() { "Back to" } else { "Its moon" };
                Some(
                    div()
                        .id("related")
                        .occlude()
                        .cursor_pointer()
                        .flex()
                        .gap_2()
                        .on_click(move |_, _, _| state.selected.set(Some(other)))
                        .child(caps(label.to_uppercase()))
                        .child(caps(format!("{} →", BODIES[other].name.to_uppercase())).text_color(amber())),
                )
            });

            div()
                .size_full()
                .pl_12()
                .pr_10()
                .pt(px(76.))
                .pb(px(120.))
                .flex()
                .flex_col()
                .gap_6()
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(ink().opacity(0.9), 0.55),
                    gpui::linear_color_stop(ink().opacity(0.), 1.),
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(caps(kicker.to_uppercase()).text_color(amber()))
                        .child(div().font_family(SERIF).text_size(px(76.)).line_height(px(78.)).child(name))
                        .child(
                            div()
                                .font_family(SERIF)
                                .italic()
                                .text_size(px(22.))
                                .line_height(px(27.))
                                .text_color(dim())
                                .child(kind),
                        ),
                )
                .child(div().h(px(1.)).w_full().bg(hairline()))
                .child(grid)
                .child(div().h(px(1.)).w_full().bg(hairline()))
                .child(note_block)
                .children(related)
                .child(div().flex_1())
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(9.5))
                        .text_color(faint())
                        .child("Surface maps: Solar System Scope, CC BY 4.0"),
                )
        }
    })
}

// ---------------------------------------------------------------------------
// Clock: elapsed time and the rate of time
// ---------------------------------------------------------------------------

fn clock() -> Component {
    component(|| {
        let state = expect_context::<Explorer>();
        let jump_open = signal(false);
        move |_, _| {
            let days = state.days.get();
            let speed = state.speed.get();
            div()
                .size_full()
                .pt(px(30.))
                .pr_12()
                .flex()
                .flex_col()
                .items_end()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_5()
                        .font_family(MONO)
                        .text_size(px(13.))
                        // The hour means something only while you can follow it.
                        .when(speed.abs() < 0.5, |d| d.child(caps(ephemeris::time(days))))
                        .child(
                            div()
                                .id("date")
                                .tooltip(tooltip("The planets are where they really are on this date"))
                                .child(ephemeris::date(days).to_uppercase()),
                        )
                        .child(jump_menu(state, jump_open)),
                )
                .child(div().flex().gap_4().children(SPEEDS.iter().enumerate().map(|(i, (value, name))| {
                    let value = *value;
                    let active = speed == value;
                    div()
                        .id(("speed", i))
                        .debug_selector(move || format!("speed-{i}"))
                        .occlude()
                        .cursor_pointer()
                        .pb_0p5()
                        .border_b_1()
                        .border_color(if active { amber() } else { gpui::transparent_black() })
                        .font_family(MONO)
                        .text_size(px(10.5))
                        .text_color(if active { amber() } else { dim() })
                        .hover(|s| s.text_color(paper()))
                        .on_click(move |_, _, _| state.speed.set(value))
                        .tooltip(tooltip(if value == 0.0 {
                            "Pause time (Space toggles)".to_string()
                        } else if value == LIVE {
                            "The sky right now, following the clock (N)".to_string()
                        } else {
                            format!("{name} of simulated time (Space pauses)")
                        }))
                        .child(name.to_uppercase())
                })))
        }
    })
}

// ---------------------------------------------------------------------------
// Rail: every body at its (square-root) distance from the Sun
// ---------------------------------------------------------------------------

fn rail() -> Component {
    component(|| {
        let state = expect_context::<Explorer>();
        move |_, _| {
            let selected = state.selected.get();
            let readout = state.readout.get();
            let loading = !state.textures_ready.get();
            let max = 30.07f32.sqrt();
            // Position along the rail, 0..1.
            let at = |au: f32| 0.035 + 0.93 * au.sqrt() / max;

            let marks = BODIES.iter().enumerate().filter(|(_, b)| b.parent.is_none()).map(|(i, b)| {
                let x = at(b.au.unwrap_or(0.0));
                let active = selected == Some(i)
                    || BODIES.iter().position(|m| m.parent == Some(i)).is_some_and(|m| selected == Some(m));
                // Dot size from the real radius, log-scaled.
                let size = (2.0 + (b.radius_km / 2000.0).ln().max(0.0) * 1.6).min(9.0);
                let below = BODIES[..i].iter().filter(|b| b.parent.is_none()).count() % 2 == 0;
                let label = div()
                    .font_family(MONO)
                    .text_size(px(10.))
                    .text_color(if active { amber() } else { dim() })
                    .child(b.name.to_uppercase());
                div()
                    .id(("rail", i))
                    .occlude()
                    .absolute()
                    .left(gpui::relative(x))
                    // A 24px hit area centred on the mark, not a 1px line.
                    .ml(px(-12.))
                    .top_0()
                    .h(px(56.))
                    .w(px(24.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(move |_, _, _| state.selected.set(Some(i)))
                    .tooltip(tooltip(match b.au {
                        Some(au) if i != SUN => format!("{}: {}, {au} AU from the Sun", b.name, b.kind),
                        _ => format!("{}: {}", b.name, b.kind),
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(28. - size / 2.))
                            .size(px(size))
                            .rounded_full()
                            .bg(if active { amber() } else { paper().opacity(0.8) }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(-48.))
                            .w(px(120.))
                            .flex()
                            .justify_center()
                            .whitespace_nowrap()
                            .when(below, |d| d.top(px(40.)))
                            .when(!below, |d| d.top(px(2.)))
                            .child(label),
                    )
            });

            let ticks = [1.0f32, 5.0, 10.0, 20.0, 30.0].map(|au| {
                div().absolute().left(gpui::relative(at(au))).top(px(25.)).w(px(1.)).h(px(6.)).bg(hairline())
            });

            let failed = state.textures_error.get().is_some();
            let status = match (loading, readout) {
                (true, _) if failed => "SURFACE MAPS UNAVAILABLE · FLAT SHADING".to_string(),
                (true, _) => "LOADING SURFACE MAPS…".to_string(),
                (false, Some((i, lat, lon))) => format!(
                    "{}   {:05.2}°{}  {:06.2}°{}",
                    BODIES[i].name.to_uppercase(),
                    lat.abs(),
                    if lat >= 0.0 { "N" } else { "S" },
                    lon.abs(),
                    if lon >= 0.0 { "E" } else { "W" },
                ),
                (false, None) => {
                    format!(
                        "DRAG TO ORBIT · SCROLL TO ZOOM · ← → TO TRAVEL · N FOR NOW · {} FOR MORE",
                        command::format_keys("mod-shift-p").to_uppercase()
                    )
                }
            };

            div()
                .size_full()
                .px_12()
                .pb_5()
                .flex()
                .flex_col()
                .justify_end()
                .gap_2()
                .child(div().flex().justify_end().child(caps(status).text_color(faint())))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(56.))
                        .child(div().absolute().left_0().right_0().top(px(28.)).h(px(1.)).bg(hairline()))
                        .children(ticks)
                        .children(marks),
                )
        }
    })
}

// ---------------------------------------------------------------------------
// Jump-to menu: every body, plus the overview
// ---------------------------------------------------------------------------

fn jump_menu(state: Explorer, open: Signal<bool>) -> Component {
    let trigger = div()
        .id("jump")
        .occlude()
        .cursor_pointer()
        .flex()
        .gap_2()
        .on_click(move |_, _, _| open.update(|o| *o = !*o))
        .child(caps("JUMP TO ▾").text_color(amber()));
    menu("jump-menu", open, trigger, move || {
        let selected = state.selected.get();
        let mut items = vec![
            MenuItem::new("Overview", move || state.selected.set(None))
                .hint("Esc")
                .disabled(selected.is_none()),
            MenuItem::separator(),
        ];
        items.extend(BODIES.iter().enumerate().map(|(i, b)| {
            let label = if b.parent.is_some() { format!("   {}", b.name) } else { b.name.to_string() };
            MenuItem::new(label, move || state.selected.set(Some(i))).disabled(selected == Some(i))
        }));
        items
    })
}

/// 1234567 -> "1,234,567"
fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn groups_thousands() {
        assert_eq!(super::group(0), "0");
        assert_eq!(super::group(1234), "1,234");
        assert_eq!(super::group(1234567), "1,234,567");
    }

    use super::*;
    use ripplet::testing::{click, mount_app, press};

    /// Lets the 200 ms sampler and pending work run. (`settle` would wait
    /// for ever: the scene asks for a new frame on every frame.)
    fn tick(cx: &mut gpui::VisualTestContext) {
        cx.executor().advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
    }

    fn info() -> command::Value {
        command::run("sky.info", Args::new()).unwrap()
    }

    #[gpui::test]
    fn keys_and_buttons_drive_the_app(cx: &mut gpui::TestAppContext) {
        let state = Explorer::new(None);
        let cx = mount_app(cx, move || app(state));
        press(cx, "right");
        assert_eq!(state.selected.get_untracked(), Some(SUN));
        press(cx, "left");
        assert_eq!(state.selected.get_untracked(), Some(BODIES.len() - 1), "wraps around");
        press(cx, "escape");
        assert_eq!(state.selected.get_untracked(), None);
        press(cx, "space");
        assert_eq!(state.speed.get_untracked(), 0.0);
        press(cx, "space");
        assert_eq!(state.speed.get_untracked(), 10.0, "resumes at the speed it had");
        click(cx, "speed-1");
        assert_eq!(state.speed.get_untracked(), LIVE);
        // The palette lists every body, and Escape closes it without flying off.
        command::run("view.go", Args::new().with("body", "saturn")).unwrap();
        press(cx, "ctrl-shift-p");
        press(cx, "escape");
        assert_eq!(info()["body"], "Saturn");
        assert!(command::commands().iter().any(|c| c.label == "Go to the Moon"));
    }

    #[gpui::test]
    fn dates_can_be_set_and_live_returns_to_now(cx: &mut gpui::TestAppContext) {
        let state = Explorer::new(None);
        let cx = mount_app(cx, move || app(state));
        command::run("time.live", Args::new()).unwrap();
        let set = |date: &str| command::run("time.set", Args::new().with("date", date));
        // Twice: the second jump has the same date, and must still jump.
        for _ in 0..2 {
            set("2025-03-14 06:58").unwrap();
            tick(cx);
            assert_eq!(info()["date"], "2025-03-14T06:58Z", "live time stopped, so it stays");
            command::run("time.live", Args::new()).unwrap();
            tick(cx);
            assert!((state.days.get_untracked() - ephemeris::now()).abs() < 0.01, "{}", info()["date"]);
        }
        assert!(set("yesterday").unwrap_err().contains("2025-03-14"), "says how to write a date");
        assert!(command::run("view.go", Args::new().with("body", "Pluto")).unwrap_err().contains("Neptune"));
        assert!(command::run("time.speed", Args::new().with("days_per_second", 1e9)).is_err());
    }
}
