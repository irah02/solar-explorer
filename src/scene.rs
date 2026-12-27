//! The 3D viewport: simulation clock, camera animation, input handling and
//! a software 3D renderer drawn with GPUI's GPU-accelerated 2D primitives.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use ripplet::paint::{FloatKey, FrameImages, PixelBuffer, key};

use gpui::{
    App, Bounds, Hsla, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, Window, fill, point, px,
    size,
};
use ripplet::animation::{FrameClock, Spring, Tween, ease};

use crate::data::{BODIES, CITIES, EARTH, SUN, display_orbit, display_radius, focus_distance};
use crate::ephemeris;
use crate::globe::{self, GlobeJob, Rendered, RingStrip, Shading, Textures};
use crate::math::{Camera, Projected, V3, v3};

const OVERVIEW_DISTANCE: f32 = 115.0;
const MAX_DISTANCE: f32 = 420.0;
const FOV: f32 = 50.0;
const FLIGHT_SECONDS: f32 = 1.8;
/// Planets spin at most this many simulated days per real second, so
/// surfaces stay readable at high time warp.
const SPIN_CAP: f32 = 0.2;
/// The speed that follows the real clock: one second per second.
pub const LIVE: f32 = 1.0 / 86_400.0;
/// Width of the app's text column over the left of the scene.
pub const SIDEBAR_WIDTH: f32 = 460.0;
/// Device pixels the photoreal renderer may spend per frame on one body.
const GLOBE_BUDGET: f32 = 1_000_000.0;
/// While the camera moves, render at lower resolution (motion hides it).
const GLOBE_BUDGET_MOVING: f32 = 400_000.0;
const SKY_BUDGET: f32 = 160_000.0;

fn px_f(p: Pixels) -> f32 {
    p / px(1.0)
}

fn hex(color: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = gpui::rgb(color).into();
    c.a = alpha;
    c
}

fn with_lightness(c: Hsla, l: f32) -> Hsla {
    Hsla { l: l.clamp(0.0, 0.97), ..c }
}

fn circle(window: &mut Window, x: f32, y: f32, r: f32, color: Hsla) {
    window.paint_quad(
        fill(Bounds::new(point(px(x - r), px(y - r)), size(px(2.0 * r), px(2.0 * r))), color)
            .corner_radii(px(r)),
    );
}

fn ring_outline(window: &mut Window, x: f32, y: f32, r: f32, width: f32, color: Hsla) {
    window.paint_quad(
        fill(
            Bounds::new(point(px(x - r), px(y - r)), size(px(2.0 * r), px(2.0 * r))),
            gpui::transparent_black(),
        )
        .corner_radii(px(r))
        .border_widths(px(width))
        .border_color(color),
    );
}

/// Strokes a polyline; `None` points (behind the camera) break the line.
fn stroke(window: &mut Window, points: &[Option<(f32, f32)>], width: f32, color: Hsla) {
    let mut builder = PathBuilder::stroke(px(width));
    let (mut pen_down, mut segments) = (false, 0);
    for p in points {
        match p {
            Some((x, y)) if pen_down => {
                builder.line_to(point(px(*x), px(*y)));
                segments += 1;
            }
            Some((x, y)) => {
                builder.move_to(point(px(*x), px(*y)));
                pen_down = true;
            }
            None => pen_down = false,
        }
    }
    if segments > 0
        && let Ok(path) = builder.build()
    {
        window.paint_path(path, color);
    }
}

fn label(window: &mut Window, cx: &mut App, text: &str, x: f32, y: f32, font_size: f32, color: Hsla) {
    // Atlas style: small monospace capitals.
    let text = text.to_uppercase();
    let text = text.as_str();
    let run = TextRun {
        len: text.len(),
        font: gpui::font("IBM Plex Mono"),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line =
        window.text_system().shape_line(SharedString::from(text.to_owned()), px(font_size), &[run], None);
    let width = px_f(line.width);
    let _ =
        line.paint(point(px(x - width / 2.0), px(y)), px(font_size * 1.3), TextAlign::Left, None, window, cx);
}

/// Deterministic pseudo-random numbers (no extra dependency).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
    }
}

struct Star {
    dir: V3,
    size: f32,
    brightness: f32,
    twinkle_speed: f32,
    phase: f32,
    hue: f32,
}

struct Drag {
    start: (f32, f32),
    yaw: f32,
    pitch: f32,
    moved: f32,
}

struct Hit {
    index: usize,
    x: f32,
    y: f32,
    radius: f32,
}

pub struct Scene {
    clock: FrameClock,
    /// Simulated time, in days since J2000 (see [`crate::ephemeris`]).
    pub days: f64,
    /// Real seconds since start (for twinkle and glow).
    time: f32,
    idle: f32,
    yaw: Spring,
    pitch: Spring,
    distance: Spring,
    /// Distance the user zoomed to (the camera eases towards it).
    zoom: f32,
    flight: Tween,
    flight_from: V3,
    flight_from_distance: f32,
    flight_hop: f32,
    focus: Option<usize>,
    target: V3,
    drag: Option<Drag>,
    hits: Vec<Hit>,
    pub hovered: Option<usize>,
    stars: Vec<Star>,
    pub reduce_motion: bool,
    /// Photoreal textures, once loaded (flat shading until then).
    pub textures: Option<Arc<Textures>>,
    spin_days: f64,
    /// Rendered planet/sky images, reused while their inputs are unchanged.
    images: FrameImages,
    last_cam: Option<Camera>,
    last_positions: Vec<V3>,
    /// Body, latitude° and longitude° under the cursor.
    pub readout: Option<(usize, f32, f32)>,
}

impl Scene {
    pub fn new() -> Self {
        let mut rng = Lcg(0x5eed_501a);
        let stars = (0..1100)
            .map(|_| {
                // Uniform direction on the sphere.
                let z = rng.next() * 2.0 - 1.0;
                let a = rng.next() * TAU;
                let r = (1.0 - z * z).sqrt();
                let bright = rng.next();
                Star {
                    dir: v3(r * a.cos(), z, r * a.sin()),
                    size: 0.5 + bright.powi(3) * 1.9,
                    brightness: 0.25 + bright * 0.75,
                    twinkle_speed: 0.5 + rng.next() * 2.5,
                    phase: rng.next() * TAU,
                    hue: if rng.next() < 0.5 { 0.6 } else { 0.11 },
                }
            })
            .collect();
        let mut distance = Spring::with_params(320.0, 22.0, 1.0); // slow, cinematic intro
        distance.set_target(OVERVIEW_DISTANCE);
        Scene {
            clock: FrameClock::new(),
            days: ephemeris::now(),
            time: 0.0,
            idle: 0.0,
            yaw: Spring::with_params(1.1, 60.0, 1.0),
            pitch: Spring::with_params(0.9, 60.0, 1.0),
            distance,
            zoom: OVERVIEW_DISTANCE,
            flight: Tween::idle(1.0),
            flight_from: V3::ZERO,
            flight_from_distance: OVERVIEW_DISTANCE,
            flight_hop: 0.0,
            focus: None,
            target: V3::ZERO,
            drag: None,
            hits: Vec::new(),
            hovered: None,
            stars,
            reduce_motion: false,
            textures: None,
            spin_days: ephemeris::now(),
            images: FrameImages::new(),
            last_cam: None,
            last_positions: Vec::new(),
            readout: None,
        }
        .with_intro()
    }

    fn with_intro(mut self) -> Self {
        self.yaw.set_target(0.55);
        self.pitch.set_target(0.42);
        self
    }

    // ----- simulation ------------------------------------------------------

    fn orbit_point(index: usize, center: V3, angle: f32) -> V3 {
        let r = display_orbit(index);
        let flat = v3(r * angle.cos(), 0.0, -r * angle.sin());
        center + flat.rotate_x(BODIES[index].inclination.to_radians())
    }

    fn angle(index: usize, days: f64) -> f32 {
        BODIES[index].orbit.angle(days) as f32
    }

    /// Tilts the axis towards ecliptic longitude 90°. That's exact for Earth,
    /// so its seasons fall on the right dates, and 10° off for Saturn.
    fn tilt(index: usize) -> f32 {
        -BODIES[index].obliquity.to_radians()
    }

    fn spin(&self, index: usize) -> f32 {
        let body = &BODIES[index];
        if body.parent.is_some() {
            // Tidally locked: the same face always points at the parent.
            Self::angle(index, self.days) + PI
        } else if index == EARTH {
            ephemeris::earth_rotation(self.spin_days) as f32
        } else {
            ((self.spin_days / body.rotation_days as f64).fract() as f32) * TAU
        }
    }

    fn positions(days: f64) -> Vec<V3> {
        let mut out = vec![V3::ZERO; BODIES.len()];
        for i in 1..BODIES.len() {
            let center = BODIES[i].parent.map_or(V3::ZERO, |p| out[p]);
            out[i] = Self::orbit_point(i, center, Self::angle(i, days));
        }
        out
    }

    // ----- camera control --------------------------------------------------

    /// Moves time to `days`. Earth turns to the hour of that moment, too.
    pub fn seek(&mut self, days: f64) {
        self.days = days;
        self.spin_days = days;
    }

    /// Flies the camera to a body (or back to the overview).
    pub fn focus(&mut self, index: Option<usize>) {
        if self.focus == index {
            return;
        }
        let to = Self::positions(self.days)[index.unwrap_or(SUN)];
        self.flight_from = self.target;
        self.flight_from_distance = self.distance.value;
        self.flight_hop = ((self.target - to).length() * 0.45).min(60.0);
        self.focus = index;
        self.zoom = index.map_or(OVERVIEW_DISTANCE, focus_distance);
        let duration = if self.reduce_motion { 0.0 } else { FLIGHT_SECONDS };
        self.flight = Tween::new(0.0, 1.0, duration, ease::in_out_cubic);
        self.pitch.set_target(if index.is_some() { 0.28 } else { 0.42 });
        // Arrive on the day side, ~43° off the Sun line, so the terminator
        // gives the globe depth (a dark disc tells you nothing).
        if index.is_some_and(|i| i != SUN) {
            let sun_yaw = (-to.x).atan2(-to.z);
            let want = sun_yaw + 0.75;
            let turns = ((self.yaw.target - want) / TAU).round();
            self.yaw.set_target(want + turns * TAU);
        }
        self.idle = 0.0;
    }

    fn min_distance(&self) -> f32 {
        // Close enough to skim the surface, Google Earth style.
        self.focus.map_or(8.0, |i| display_radius(i) * if BODIES[i].rings { 2.5 } else { 1.22 })
    }

    /// `delta` > 0 zooms in.
    pub fn scroll(&mut self, delta: f32) {
        self.zoom = (self.zoom * (-delta * 0.0022).exp()).clamp(self.min_distance(), MAX_DISTANCE);
        self.idle = 0.0;
    }

    pub fn mouse_down(&mut self, at: Point<Pixels>) {
        self.drag = Some(Drag {
            start: (px_f(at.x), px_f(at.y)),
            yaw: self.yaw.target,
            pitch: self.pitch.target,
            moved: 0.0,
        });
        self.idle = 0.0;
    }

    pub fn mouse_move(&mut self, at: Point<Pixels>, pressed: bool) {
        let (x, y) = (px_f(at.x), px_f(at.y));
        match (&mut self.drag, pressed) {
            (Some(drag), true) => {
                let (dx, dy) = (x - drag.start.0, y - drag.start.1);
                drag.moved = drag.moved.max(dx.hypot(dy));
                self.yaw.set_target(drag.yaw - dx * 0.006);
                self.pitch.set_target((drag.pitch + dy * 0.006).clamp(-1.4, 1.4));
                self.idle = 0.0;
            }
            _ => {
                self.drag = None;
                self.hovered = self.pick(x, y);
                self.readout = self.surface_point(x, y);
            }
        }
    }

    /// Returns the clicked body if this was a click rather than a drag.
    pub fn mouse_up(&mut self, at: Point<Pixels>) -> Option<usize> {
        let drag = self.drag.take()?;
        (drag.moved < 5.0).then(|| self.pick(px_f(at.x), px_f(at.y))).flatten()
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moved >= 5.0)
    }

    /// Horizontal shift of the view centre, leaving room for the sidebar.
    fn frame_shift(&self, width: f32) -> f32 {
        if width >= 760.0 { SIDEBAR_WIDTH / 2.0 } else { 0.0 }
    }

    /// Latitude/longitude of the surface under a screen point.
    fn surface_point(&self, x: f32, y: f32) -> Option<(usize, f32, f32)> {
        let cam = self.last_cam.as_ref()?;
        let d = (cam.forward + cam.right * ((x - cam.cx) / cam.focal) + cam.up * ((cam.cy - y) / cam.focal))
            .normalize();
        let mut best: Option<(f32, usize, V3)> = None;
        for (i, c) in self.last_positions.iter().enumerate() {
            let r = display_radius(i);
            let oc = cam.eye - *c;
            let b = oc.dot(d);
            let disc = b * b - (oc.dot(oc) - r * r);
            if disc < 0.0 {
                continue;
            }
            let t = -b - disc.sqrt();
            if t > 0.0 && best.is_none_or(|(bt, _, _)| t < bt) {
                best = Some((t, i, (oc + d * t) * (1.0 / r)));
            }
        }
        let (_, i, n) = best?;
        let (lat, lon) = globe::world_to_lat_lon(n, Self::tilt(i), self.spin(i));
        Some((i, lat.to_degrees(), lon.to_degrees()))
    }

    fn pick(&self, x: f32, y: f32) -> Option<usize> {
        self.hits
            .iter()
            .filter_map(|h| {
                let d = (h.x - x).hypot(h.y - y);
                (d <= h.radius).then_some((d / h.radius, h.index))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }

    // ----- frame -----------------------------------------------------------

    /// Advances simulation and camera animation by `dt` seconds; returns
    /// the bodies' positions.
    pub fn advance(&mut self, dt: f32, speed: f32) -> Vec<V3> {
        self.time += dt;
        self.idle += dt;
        if speed == LIVE {
            // Read the clock: adding up frames would drift, and stop in sleep.
            self.seek(ephemeris::now());
        } else {
            self.days += dt as f64 * speed as f64;
            self.spin_days += dt as f64 * speed.clamp(-SPIN_CAP, SPIN_CAP) as f64;
        }

        self.flight.step(dt);
        let positions = Self::positions(self.days);
        let destination = positions[self.focus.unwrap_or(SUN)];
        let e = self.flight.eased();
        self.target = self.flight_from.lerp(destination, e);
        let hop = self.flight_hop * (PI * self.flight.progress()).sin();
        self.distance
            .set_target(self.flight_from_distance + (self.zoom - self.flight_from_distance) * e + hop);
        if self.idle > 8.0 && self.drag.is_none() {
            // Gentle drift when nobody is interacting.
            self.yaw.set_target(self.yaw.target + dt * 0.03);
        }
        if self.reduce_motion {
            self.distance.snap(self.distance.target);
            self.yaw.snap(self.yaw.target);
            self.pitch.snap(self.pitch.target);
        }
        self.distance.step(dt);
        self.yaw.step(dt);
        self.pitch.step(dt);
        positions
    }

    #[cfg(test)]
    pub fn camera_distance(&self) -> f32 {
        self.distance.value
    }

    pub fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
        speed: f32,
        selected: Option<usize>,
    ) {
        let dt = self.clock.tick();
        let positions = self.advance(dt, speed);

        let (left, top) = (px_f(bounds.origin.x), px_f(bounds.origin.y));
        let (width, height) = (px_f(bounds.size.width), px_f(bounds.size.height));
        let mut cam = Camera::orbit(
            self.target,
            self.distance.value,
            self.yaw.value,
            self.pitch.value,
            FOV,
            (left, top, width, height),
        );
        // Frame the subject in the open space right of the sidebar.
        cam.cx += self.frame_shift(width);

        let viewport = (left, top, width, height);
        let scale_factor = window.scale_factor();
        let textures = self.textures.clone();
        window.paint_quad(fill(bounds, hex(0x03040a, 1.0)));
        let cam_key = camera_bits(&cam);
        if let Some(t) = textures.as_ref() {
            self.paint_rendered(window, key(&("sky", cam_key)), || {
                globe::render_sky(&t.sky, &cam, viewport, SKY_BUDGET)
            });
        }
        self.paint_sky(window, &cam, height, textures.is_some());

        let sun_depth = cam.to_view(V3::ZERO).z;
        let mut near_orbits = Vec::new();
        for i in 1..BODIES.len() {
            self.paint_orbit(window, &cam, &positions, i, selected == Some(i), sun_depth, &mut near_orbits);
        }

        // Painter's algorithm: far to near. Near orbit segments are drawn just
        // after the Sun so they pass in front of it.
        enum Item {
            Body(usize, Projected),
            NearOrbits,
        }
        let mut items: Vec<(f32, Item)> = positions
            .iter()
            .enumerate()
            .filter_map(|(i, p)| cam.project(*p).map(|pr| (pr.depth, Item::Body(i, pr))))
            .collect();
        items.push((sun_depth - 1e-3, Item::NearOrbits));
        items.sort_by(|a, b| b.0.total_cmp(&a.0));

        self.hits.clear();
        let mut labels = Vec::new();
        for (_, item) in items {
            match item {
                Item::NearOrbits => {
                    for (points, w, color) in near_orbits.drain(..) {
                        stroke(window, &points, w, color);
                    }
                }
                Item::Body(i, pr) => {
                    let r = display_radius(i) * pr.scale;
                    match &textures {
                        Some(t) => self.paint_photoreal(
                            window,
                            &cam,
                            &positions,
                            t,
                            i,
                            pr,
                            r,
                            viewport,
                            scale_factor,
                        ),
                        None if i == SUN => self.paint_sun(window, pr.x, pr.y, r),
                        None => self.paint_planet(window, &cam, &positions, i, pr, r),
                    }
                    if selected == Some(i) {
                        // A locator for small bodies; it fades out as the body fills the view.
                        let fade = ((110.0 - r) / 60.0).clamp(0.0, 1.0);
                        let breathe = 0.55 + 0.15 * (self.time * 1.6).sin();
                        if fade > 0.0 {
                            ring_outline(window, pr.x, pr.y, r + 10.0, 1.0, hex(0xe9b45a, breathe * fade));
                        }
                    }
                    self.hits.push(Hit { index: i, x: pr.x, y: pr.y, radius: r.max(9.0) + 4.0 });
                    labels.push((i, pr, r));
                }
            }
        }

        for (i, pr, r) in labels {
            // Moon labels only once its orbit is clearly separated from its planet.
            if let Some(parent) = BODIES[i].parent {
                let orbit_px = cam.project(positions[parent]).map_or(0.0, |p| display_orbit(i) * p.scale);
                if orbit_px < 45.0 {
                    continue;
                }
            }
            let emphasised = selected == Some(i) || self.hovered == Some(i);
            // The selected body is named large in the sidebar.
            if selected == Some(i) {
                continue;
            }
            let color = if emphasised { hex(0xe9b45a, 0.95) } else { hex(0xeae3d6, 0.5) };
            label(window, cx, BODIES[i].name, pr.x, pr.y + r.max(3.0) + 8.0, 10.0, color);
        }
        self.paint_cities(window, cx, &cam, &positions);

        // Free last frame's images now that this frame's are painted.
        self.images.finish(window);
        self.last_cam = Some(cam);
        self.last_positions = positions;
        window.request_animation_frame();
    }

    /// Paints a CPU-rendered image, re-rendering only when `key` changes.
    fn paint_rendered(&mut self, window: &mut Window, key: u64, render: impl FnOnce() -> Option<Rendered>) {
        self.images.paint(window, key, || {
            let img = render()?;
            let bounds = Bounds::new(point(px(img.left), px(img.top)), size(px(img.width), px(img.height)));
            Some((PixelBuffer::from_bgra(img.width_px, img.height_px, img.bgra)?, bounds))
        });
    }

    /// True while the camera is in motion (drag, flight or spring settling).
    fn camera_moving(&self) -> bool {
        self.is_dragging()
            || !self.flight.is_done()
            || !self.yaw.is_settled()
            || !self.pitch.is_settled()
            || !self.distance.is_settled()
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_photoreal(
        &mut self,
        window: &mut Window,
        cam: &Camera,
        positions: &[V3],
        textures: &Textures,
        i: usize,
        pr: Projected,
        r: f32,
        viewport: (f32, f32, f32, f32),
        scale_factor: f32,
    ) {
        let body = &BODIES[i];
        if r < 1.2 {
            circle(window, pr.x, pr.y, 1.3, hex(body.color, 1.0));
            return;
        }
        if i == SUN {
            // Corona behind the textured disc.
            const GLOW: usize = 16;
            for k in (1..=GLOW).rev() {
                let t = k as f32 / GLOW as f32;
                let flicker = 1.0 + 0.012 * (self.time * 1.7 + k as f32).sin();
                circle(
                    window,
                    pr.x,
                    pr.y,
                    r * (1.0 + 3.4 * t * t) * flicker,
                    Hsla { h: 0.1 - 0.04 * t, s: 1.0, l: 0.58, a: 0.05 * (1.0 - t) + 0.008 },
                );
            }
        }
        let tilt = Self::tilt(i);
        let rings = body.rings.then(|| {
            ring_geometry(cam, positions[i], display_radius(i), pr.depth, tilt, Some(&textures.ring))
        });
        if let Some((back, _)) = &rings {
            paint_ring_layers(window, back);
        }
        let job = GlobeJob {
            center: positions[i],
            radius: display_radius(i),
            tilt,
            spin: self.spin(i),
            shading: match (i, body.name) {
                (SUN, _) => Shading::Star,
                (EARTH, _) => Shading::Earth,
                // Regolith: the Moon and Mercury barely darken towards the limb.
                (_, "Moon" | "Mercury") => Shading::Rock(0.9),
                // Dusty, under a thin atmosphere.
                (_, "Mars") => Shading::Rock(0.5),
                _ => Shading::Lit,
            },
            surface: &textures.surfaces[i],
            night: (i == EARTH).then_some(&textures.earth_night),
            clouds: (i == EARTH).then_some((&textures.earth_clouds, (self.spin_days * 0.9) as f32)),
            atmosphere: body.atmosphere.map(|c| {
                let h = hex(c, 1.0).to_rgb();
                [h.r, h.g, h.b]
            }),
            rings: body.rings.then_some(&textures.ring),
        };
        let budget = if self.camera_moving() { GLOBE_BUDGET_MOVING } else { GLOBE_BUDGET };
        let cloud_drift = job.clouds.map_or(0.0, |(_, d)| d);
        // Everything that changes this body's pixels.
        let image_key = key(&(
            i,
            camera_bits(cam),
            [job.center.x, job.center.y, job.center.z, job.spin, cloud_drift, scale_factor, budget].bits(),
        ));
        self.paint_rendered(window, image_key, || {
            globe::render_globe(&job, cam, V3::ZERO, viewport, scale_factor, budget)
        });
        if let Some((_, front)) = &rings {
            paint_ring_layers(window, front);
        }
    }

    /// City markers on the visible, near side of Earth when close enough.
    fn paint_cities(&self, window: &mut Window, cx: &mut App, cam: &Camera, positions: &[V3]) {
        let center = positions[EARTH];
        let r = display_radius(EARTH);
        let Some(pr) = cam.project(center) else { return };
        let on_screen = r * pr.scale;
        if on_screen < 110.0 {
            return;
        }
        let alpha = ((on_screen - 110.0) / 120.0).clamp(0.0, 1.0);
        let (tilt, spin) = (Self::tilt(EARTH), self.spin(EARTH));
        for (name, lat, lon) in CITIES {
            let n = globe::lat_lon_to_world(lat.to_radians(), lon.to_radians(), tilt, spin);
            let p = center + n * r;
            // Facing the camera, with a margin so markers fade before the limb.
            let facing = n.dot((cam.eye - p).normalize());
            if facing < 0.15 {
                continue;
            }
            let Some(sp) = cam.project(p) else { continue };
            let a = alpha * ((facing - 0.15) / 0.25).clamp(0.0, 1.0);
            circle(window, sp.x, sp.y, 3.5, hex(0x0b1020, 0.7 * a));
            circle(window, sp.x, sp.y, 2.0, hex(0xe9b45a, a));
            label(window, cx, name, sp.x, sp.y + 6.0, 9.5, hex(0xeae3d6, 0.85 * a));
        }
    }

    fn paint_sky(&self, window: &mut Window, cam: &Camera, height: f32, photoreal: bool) {
        // Soft nebulae: stacked translucent discs at fixed sky directions.
        let nebulae: &[(V3, u32)] = if photoreal {
            &[]
        } else {
            &[
                (v3(0.8, 0.35, -0.5), 0x5b2a86),
                (v3(-0.7, -0.2, 0.6), 0x1d3b8a),
                (v3(-0.2, 0.75, -0.6), 0x0f5c6e),
            ]
        };
        for &(dir, color) in nebulae {
            if let Some((x, y)) = cam.project_direction(dir.normalize()) {
                for k in 0..9 {
                    let t = k as f32 / 8.0;
                    circle(window, x, y, height * (0.55 - 0.45 * t), hex(color, 0.022));
                }
            }
        }
        for star in &self.stars {
            if let Some((x, y)) = cam.project_direction(star.dir) {
                let twinkle = 0.75 + 0.25 * (self.time * star.twinkle_speed + star.phase).sin();
                let dim = if photoreal { 0.55 } else { 1.0 };
                let color = Hsla { h: star.hue, s: 0.35, l: 0.88, a: star.brightness * twinkle * dim };
                let s = star.size;
                window.paint_quad(
                    fill(Bounds::new(point(px(x - s / 2.0), px(y - s / 2.0)), size(px(s), px(s))), color)
                        .corner_radii(px(s / 2.0)),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_orbit(
        &self,
        window: &mut Window,
        cam: &Camera,
        positions: &[V3],
        index: usize,
        selected: bool,
        sun_depth: f32,
        near: &mut Vec<OrbitLine>,
    ) {
        let body = &BODIES[index];
        let center = body.parent.map_or(V3::ZERO, |p| positions[p]);
        let mut alpha = if selected { 0.5 } else { 0.16 };
        if body.parent.is_some() {
            // Moon orbits only show up close in.
            let on_screen = cam.project(center).map_or(0.0, |p| display_orbit(index) * p.scale);
            alpha *= ((on_screen - 25.0) / 60.0).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                return;
            }
        }
        let base = hex(body.color, alpha);
        let width = if selected { 1.6 } else { 1.0 };
        const STEPS: usize = 200;
        let mut far = Vec::with_capacity(STEPS + 1);
        let mut close = Vec::with_capacity(STEPS + 1);
        for k in 0..=STEPS {
            let p = Self::orbit_point(index, center, k as f32 / STEPS as f32 * TAU);
            let projected = cam.project(p);
            let is_near = projected.is_some_and(|pr| pr.depth < sun_depth) && body.parent.is_none();
            let xy = projected.map(|pr| (pr.x, pr.y));
            far.push(if is_near { None } else { xy });
            close.push(if is_near { xy } else { None });
        }
        stroke(window, &far, width, base);
        near.push((close, width, base));

        // A brighter comet-like trail behind the body.
        let angle = Self::angle(index, self.days);
        const TRAIL: usize = 14;
        for k in 0..TRAIL {
            let a0 = angle - (k as f32) * 0.07;
            let a1 = a0 - 0.075;
            let pts: Vec<_> = [a0, a1]
                .iter()
                .map(|a| cam.project(Self::orbit_point(index, center, *a)).map(|p| (p.x, p.y)))
                .collect();
            let fade = 1.0 - k as f32 / TRAIL as f32;
            stroke(window, &pts, 2.0, hex(body.color, (alpha * 2.6).min(0.8) * fade * fade));
        }
    }

    fn paint_sun(&self, window: &mut Window, x: f32, y: f32, r: f32) {
        const GLOW: usize = 16;
        for k in (1..=GLOW).rev() {
            let t = k as f32 / GLOW as f32;
            let flicker = 1.0 + 0.012 * (self.time * 1.7 + k as f32).sin();
            let rr = r * (1.0 + 3.4 * t * t) * flicker;
            circle(
                window,
                x,
                y,
                rr,
                Hsla { h: 0.1 - 0.04 * t, s: 1.0, l: 0.58, a: 0.05 * (1.0 - t) + 0.008 },
            );
        }
        const CORE: usize = 14;
        for k in 0..CORE {
            let t = k as f32 / (CORE - 1) as f32;
            circle(
                window,
                x,
                y,
                r * (1.0 - 0.7 * t),
                Hsla { h: 0.08 + 0.06 * t, s: 1.0, l: 0.55 + 0.4 * t, a: 1.0 },
            );
        }
    }

    fn paint_planet(
        &self,
        window: &mut Window,
        cam: &Camera,
        positions: &[V3],
        i: usize,
        pr: Projected,
        r: f32,
    ) {
        let body = &BODIES[i];
        let base = hex(body.color, 1.0);
        if r < 1.4 {
            circle(window, pr.x, pr.y, 1.4, base);
            return;
        }

        // Lighting: direction to the Sun, in camera space.
        let light = cam.direction_to_view((V3::ZERO - positions[i]).normalize());
        let facing = -light.z; // 1 = lit side faces us, -1 = we see the night side
        let illum = 0.5 + 0.5 * facing;
        let screen = (light.x, -light.y);
        let len = screen.0.hypot(screen.1).max(1e-4);
        let dir = (screen.0 / len, screen.1 / len);

        let rings = body
            .rings
            .then(|| ring_geometry(cam, positions[i], display_radius(i), pr.depth, Self::tilt(i), None));
        if let Some((back, _)) = &rings {
            paint_ring_layers(window, back);
        }

        // Nested discs, each smaller and shifted towards the light, blend from
        // the dark limb to a highlight: a smooth terminator without shaders.
        let night = base.l * 0.1;
        let peak = (base.l * 1.2).min(0.85) * (0.3 + 0.7 * illum);
        let shift_factor = 0.25 + 0.7 * (1.0 - facing.max(0.0));
        let layers = (r / 1.6).clamp(14.0, 72.0) as usize;
        for k in 0..layers {
            let t = k as f32 / (layers - 1) as f32;
            let rr = r * (1.0 - 0.9 * t);
            let shift = (r - rr) * shift_factor;
            let l = night + (peak - night) * t.powf(0.55);
            circle(window, pr.x + dir.0 * shift, pr.y + dir.1 * shift, rr, with_lightness(base, l));
        }
        if let Some(atmosphere) = body.atmosphere {
            let strength = 0.15 + 0.85 * illum;
            for (grow, alpha) in [(0.6, 0.32), (1.8, 0.14), (3.6, 0.06)] {
                let grow = grow * (r / 40.0).clamp(0.6, 4.0);
                let off = grow * 0.6;
                ring_outline(
                    window,
                    pr.x + dir.0 * off,
                    pr.y + dir.1 * off,
                    r + grow,
                    grow.max(1.0),
                    hex(atmosphere, alpha * strength),
                );
            }
        }

        if let Some((_, front)) = &rings {
            paint_ring_layers(window, front);
        }
    }
}

type Polygon = Vec<(f32, f32)>;
/// Points (`None` breaks the line), width and colour.
type OrbitLine = (Vec<Option<(f32, f32)>>, f32, Hsla);
type RingLayer = (Vec<Polygon>, Hsla);

/// Saturn's rings as filled quads (no gaps between bands), split into the
/// half behind the planet and the half in front of it.
/// The exact camera state, for image cache keys.
fn camera_bits(cam: &Camera) -> [u32; 15] {
    let v = |p: V3| [p.x, p.y, p.z];
    let (e, f, r, u) = (v(cam.eye), v(cam.forward), v(cam.right), v(cam.up));
    [e[0], e[1], e[2], f[0], f[1], f[2], r[0], r[1], r[2], u[0], u[1], u[2], cam.focal, cam.cx, cam.cy].bits()
}

fn ring_geometry(
    cam: &Camera,
    center: V3,
    radius: f32,
    planet_depth: f32,
    tilt: f32,
    strip: Option<&RingStrip>,
) -> (Vec<RingLayer>, Vec<RingLayer>) {
    use globe::{RING_INNER as INNER, RING_OUTER as OUTER};
    // Fallback bands: C ring, B ring, Cassini division, A ring.
    const FLAT: [(f32, f32, f32, f32); 6] = [
        (1.24, 1.52, 0.30, 0.50),
        (1.53, 1.68, 0.80, 0.66),
        (1.68, 1.82, 0.90, 0.72),
        (1.82, 1.95, 0.75, 0.64),
        (2.03, 2.17, 0.62, 0.60),
        (2.19, 2.27, 0.50, 0.56),
    ];
    let bands: Vec<(f32, f32, Hsla)> = match strip {
        Some(strip) => {
            // Lit by how directly sunlight hits the ring plane.
            let normal = V3::UP.rotate_x(tilt);
            let sun_dir = (V3::ZERO - center).normalize();
            let light = 0.3 + 0.7 * normal.dot(sun_dir).abs().powf(0.35);
            const N: usize = 48;
            (0..N)
                .map(|k| {
                    let (t0, t1) = (k as f32 / N as f32, (k + 1) as f32 / N as f32);
                    let c = strip.sample(t0, t1);
                    let rgb =
                        gpui::Rgba { r: c[0] * light, g: c[1] * light, b: c[2] * light, a: c[3] * 0.95 };
                    (INNER + (OUTER - INNER) * t0, INNER + (OUTER - INNER) * t1, rgb.into())
                })
                .filter(|(_, _, c): &(f32, f32, Hsla)| c.a > 0.02)
                .collect()
        }
        None => FLAT
            .iter()
            .map(|&(i, o, a, l)| (i, o, Hsla { a, ..with_lightness(hex(0xd9c38f, 1.0), l) }))
            .collect(),
    };
    const SEGMENTS: usize = 180;
    let at = |r: f32, a: f32| cam.project(center + v3(r * a.cos(), 0.0, r * a.sin()).rotate_x(tilt));
    let (mut back, mut front) = (Vec::new(), Vec::new());
    for (inner, outer, color) in bands {
        let (ri, ro) = (radius * inner, radius * outer + radius * 0.004);
        // Group consecutive segments on the same side of the planet into one
        // polygon (outer arc forwards, inner arc backwards): no internal seams.
        let (mut b, mut f): (Vec<Polygon>, Vec<Polygon>) = (Vec::new(), Vec::new());
        let mut run: Option<(bool, Polygon, Polygon)> = None;
        let mut flush = |run: Option<(bool, Polygon, Polygon)>| {
            if let Some((is_front, mut outer_pts, inner_pts)) = run
                && outer_pts.len() >= 2
            {
                outer_pts.extend(inner_pts.into_iter().rev());
                if is_front { f.push(outer_pts) } else { b.push(outer_pts) }
            }
        };
        for k in 0..=SEGMENTS {
            let a = k as f32 / SEGMENTS as f32 * TAU;
            let (Some(po), Some(pi)) = (at(ro, a), at(ri, a)) else {
                flush(run.take());
                continue;
            };
            let is_front = (po.depth + pi.depth) * 0.5 < planet_depth;
            match &mut run {
                Some((side, outer_pts, inner_pts)) if *side == is_front => {
                    outer_pts.push((po.x, po.y));
                    inner_pts.push((pi.x, pi.y));
                }
                _ => {
                    // Start the new run at this angle; extend the old one to it so runs meet.
                    if let Some((_, outer_pts, inner_pts)) = &mut run {
                        outer_pts.push((po.x, po.y));
                        inner_pts.push((pi.x, pi.y));
                    }
                    flush(run.take());
                    run = Some((is_front, vec![(po.x, po.y)], vec![(pi.x, pi.y)]));
                }
            }
        }
        flush(run.take());
        back.push((b, color));
        front.push((f, color));
    }
    (back, front)
}

fn paint_ring_layers(window: &mut Window, layers: &[RingLayer]) {
    for (polygons, color) in layers {
        if polygons.is_empty() {
            continue;
        }
        let mut builder = PathBuilder::fill();
        for poly in polygons {
            builder.move_to(point(px(poly[0].0), px(poly[0].1)));
            for p in &poly[1..] {
                builder.line_to(point(px(p.0), px(p.1)));
            }
            builder.close();
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, *color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::EARTH;

    fn run(scene: &mut Scene, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            scene.advance(1.0 / 60.0, 10.0);
        }
    }

    #[test]
    fn flying_to_a_body_ends_at_its_focus_distance_and_follows_it() {
        for index in [EARTH, 7, SUN] {
            let mut scene = Scene::new();
            scene.focus(Some(index));
            run(&mut scene, 6.0);
            let expected = focus_distance(index);
            assert!(
                (scene.camera_distance() - expected).abs() < 0.05 * expected,
                "{}: camera at {} instead of {}",
                BODIES[index].name,
                scene.camera_distance(),
                expected
            );
            let body = Scene::positions(scene.days)[index];
            assert!((scene.target - body).length() < 1e-3, "camera keeps tracking the moving body");
        }
    }

    fn at(date: &str) -> f64 {
        ephemeris::parse(date).unwrap()
    }

    /// Degrees from `a` to `b` around the ecliptic, -180..180.
    fn apart(a: usize, b: usize, days: f64) -> f32 {
        let d = (Scene::angle(b, days) - Scene::angle(a, days)).to_degrees();
        (d + 540.0).rem_euclid(360.0) - 180.0
    }

    fn body(name: &str) -> usize {
        BODIES.iter().position(|b| b.name == name).unwrap()
    }

    /// Real events fix where two bodies were, seen from the Sun.
    #[test]
    fn planets_line_up_when_they_really_did() {
        for (what, date, a, b) in [
            ("transit of Venus", "2012-06-06 01:30", "Venus", "Earth"),
            ("transit of Mercury", "2019-11-11 15:20", "Mercury", "Earth"),
            ("Mars at opposition", "2003-08-28 18:00", "Mars", "Earth"),
            ("Mars at opposition", "2025-01-16 02:30", "Mars", "Earth"),
            ("Jupiter at opposition", "2024-12-07 21:00", "Jupiter", "Earth"),
            ("Saturn at opposition", "2024-09-08 04:30", "Saturn", "Earth"),
            ("Uranus at opposition", "2024-11-17 03:00", "Uranus", "Earth"),
            ("Neptune at opposition", "2024-09-21 00:00", "Neptune", "Earth"),
            // At a lunar eclipse the Moon is straight behind Earth.
            ("total lunar eclipse", "2025-03-14 06:58", "Moon", "Earth"),
            ("total lunar eclipse", "2018-07-27 20:22", "Moon", "Earth"),
        ] {
            let d = apart(body(a), body(b), at(date));
            assert!(d.abs() < 2.5, "{what} {date}: {d:.2}° apart");
        }
    }

    /// Where on Earth the Sun is overhead: (latitude, longitude) in degrees.
    fn subsolar(date: &str) -> (f32, f32) {
        let mut scene = Scene::new();
        scene.seek(at(date));
        let sun = (V3::ZERO - Scene::positions(scene.days)[EARTH]).normalize();
        let (lat, lon) = globe::world_to_lat_lon(sun, Scene::tilt(EARTH), scene.spin(EARTH));
        (lat.to_degrees(), lon.to_degrees())
    }

    #[test]
    fn seasons_and_daylight_match_the_calendar() {
        for (date, lat) in [
            ("2025-06-21 02:42", 23.4),
            ("2025-12-21 15:03", -23.4),
            ("2025-03-20 09:01", 0.0),
            ("2025-09-22 18:19", 0.0),
        ] {
            assert!((subsolar(date).0 - lat).abs() < 1.0, "{date}: {:?}", subsolar(date));
        }
        // At noon in Greenwich the Sun is over Greenwich, six hours later over
        // the Americas (within the equation of time, up to 4°).
        for (date, lon) in [
            ("2025-04-15 12:00", 0.0),
            ("2025-04-15 18:00", -90.0),
            ("2026-09-01 06:00", 90.0),
            ("2026-12-25 12:00", 0.0),
        ] {
            assert!((subsolar(date).1 - lon).abs() < 2.0, "{date}: {:?}", subsolar(date));
        }
    }

    #[test]
    fn live_time_follows_the_clock_and_other_speeds_leave_it() {
        let mut scene = Scene::new();
        scene.seek(0.0);
        scene.advance(1.0, 10.0);
        assert!((scene.days - 10.0).abs() < 1e-6);
        scene.advance(1.0, 0.0);
        assert!((scene.days - 10.0).abs() < 1e-6, "paused");
        scene.advance(1.0, -10.0);
        assert!(scene.days.abs() < 1e-6, "time runs backwards too");
        scene.advance(1.0 / 60.0, LIVE);
        assert!((scene.days - ephemeris::now()).abs() < 1e-3);
    }
}
