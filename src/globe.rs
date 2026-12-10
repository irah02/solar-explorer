//! Photoreal planets: per-pixel ray-traced, texture-mapped spheres rendered
//! on all CPU cores and handed to GPUI as images.
//!
//! Textures: Solar System Scope (https://www.solarsystemscope.com/textures/),
//! licensed CC BY 4.0. See `assets/textures/CREDITS.md`.

use std::f32::consts::{PI, TAU};

use rayon::prelude::*;

use crate::math::{Camera, V3, v3};

// ===========================================================================
// Textures
// ===========================================================================

/// An equirectangular RGB texture (north up, longitude −180°..180° left→right).
pub struct Texture {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

impl Texture {
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgb8();
        let (w, h) = img.dimensions();
        Ok(Texture { width: w as usize, height: h as usize, rgb: img.into_raw() })
    }

    #[inline]
    fn texel(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.width + x) * 3;
        [self.rgb[i] as f32, self.rgb[i + 1] as f32, self.rgb[i + 2] as f32]
    }

    /// Bilinear sample; `u` wraps (longitude), `v` clamps (latitude). 0..1 output.
    #[inline]
    pub fn sample(&self, u: f32, v: f32) -> [f32; 3] {
        let x = u.rem_euclid(1.0) * self.width as f32 - 0.5;
        let y = (v.clamp(0.0, 1.0) * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let w = self.width as i64;
        let xa = (x0 as i64).rem_euclid(w) as usize;
        let xb = (x0 as i64 + 1).rem_euclid(w) as usize;
        let ya = y0 as usize;
        let yb = (ya + 1).min(self.height - 1);
        let (a, b, c, d) = (self.texel(xa, ya), self.texel(xb, ya), self.texel(xa, yb), self.texel(xb, yb));
        let mut out = [0.0; 3];
        for k in 0..3 {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c[k] + (d[k] - c[k]) * fx;
            out[k] = (top + (bottom - top) * fy) / 255.0;
        }
        out
    }
}

/// Saturn's ring colour/opacity from the inner to the outer edge.
pub struct RingStrip {
    rgba: Vec<[f32; 4]>,
}

impl RingStrip {
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
        let y = img.height() / 2;
        let rgba = (0..img.width())
            .map(|x| {
                let p = img.get_pixel(x, y).0;
                [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
            })
            .collect();
        Ok(RingStrip { rgba })
    }

    /// `t` = 0 at the inner edge, 1 at the outer edge. Averages a window so
    /// coarse bands still look right.
    pub fn sample(&self, t0: f32, t1: f32) -> [f32; 4] {
        let n = self.rgba.len();
        let (a, b) =
            ((t0.clamp(0.0, 1.0) * (n - 1) as f32) as usize, (t1.clamp(0.0, 1.0) * (n - 1) as f32) as usize);
        let slice = &self.rgba[a..=b.max(a)];
        let mut sum = [0.0; 4];
        for p in slice {
            for k in 0..4 {
                sum[k] += p[k];
            }
        }
        sum.map(|s| s / slice.len() as f32)
    }
}

pub struct Textures {
    /// Indexed like `data::BODIES`.
    pub surfaces: Vec<Texture>,
    pub earth_night: Texture,
    pub earth_clouds: Texture,
    pub ring: RingStrip,
    pub sky: Texture,
}

macro_rules! tex {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/", $name)).as_slice()
    };
}

impl Textures {
    /// Decodes every texture, in parallel. Takes a few hundred ms.
    pub fn load() -> Result<Self, String> {
        let files: [&[u8]; 13] = [
            tex!("2k_sun.jpg"),
            tex!("2k_mercury.jpg"),
            tex!("2k_venus_atmosphere.jpg"),
            tex!("2k_earth_daymap.jpg"),
            tex!("2k_moon.jpg"),
            tex!("2k_mars.jpg"),
            tex!("2k_jupiter.jpg"),
            tex!("2k_saturn.jpg"),
            tex!("2k_uranus.jpg"),
            tex!("2k_neptune.jpg"),
            tex!("2k_earth_nightmap.jpg"),
            tex!("2k_earth_clouds.jpg"),
            tex!("2k_stars_milky_way.jpg"),
        ];
        let mut decoded =
            files.par_iter().map(|bytes| Texture::decode(bytes)).collect::<Result<Vec<_>, _>>()?;
        let sky = decoded.pop().expect("sky");
        let earth_clouds = decoded.pop().expect("clouds");
        let earth_night = decoded.pop().expect("night");
        let ring = RingStrip::decode(tex!("2k_saturn_ring_alpha.png"))?;
        Ok(Textures { surfaces: decoded, earth_night, earth_clouds, ring, sky })
    }
}

// ===========================================================================
// Rendering
// ===========================================================================

#[derive(Clone, Copy, PartialEq)]
pub enum Shading {
    /// Emissive with limb darkening.
    Star,
    /// Lit by the Sun, diffusely (Lambert): cloud decks and gas giants.
    Lit,
    /// Airless or dusty rock: the lunar-Lambert law. `0.0` is Lambert, `1.0`
    /// is Lommel-Seeliger (a full Moon stays bright right to its edge).
    Rock(f32),
    /// Lit, plus night lights, clouds and ocean glint.
    Earth,
}

pub struct GlobeJob<'a> {
    pub center: V3,
    pub radius: f32,
    /// Axial tilt (radians), around the world X axis.
    pub tilt: f32,
    /// Rotation about the body's axis (radians).
    pub spin: f32,
    pub shading: Shading,
    pub surface: &'a Texture,
    pub night: Option<&'a Texture>,
    /// Cloud texture plus its longitude drift (radians).
    pub clouds: Option<(&'a Texture, f32)>,
    /// Atmosphere tint (0..1 sRGB).
    pub atmosphere: Option<[f32; 3]>,
    /// Rings in the equatorial plane, which shadow the globe.
    pub rings: Option<&'a RingStrip>,
}

/// Saturn's rings, in planet radii.
pub const RING_INNER: f32 = 1.24;
pub const RING_OUTER: f32 = 2.27;

// ---------------------------------------------------------------------------
// Colour: shading happens in linear light, then a gentle shoulder rolls off
// highlights (the Sun, ocean glints) before encoding back to sRGB.
// ---------------------------------------------------------------------------

/// Colour lookup tables, fetched once per render and passed down, so the
/// per-pixel path doesn't touch the lazy initialisation.
#[derive(Clone, Copy)]
struct Lut {
    linear: &'static [f32],
    encode: &'static [u8],
}

impl Lut {
    const N_LINEAR: f32 = 1024.0;
    const N_ENCODE: f32 = 4096.0;

    fn get() -> Lut {
        let linear = LINEAR.get_or_init(|| {
            (0..=Self::N_LINEAR as usize).map(|i| srgb_decode(i as f32 / Self::N_LINEAR)).collect()
        });
        let encode = ENCODE.get_or_init(|| {
            (0..=Self::N_ENCODE as usize)
                .map(|i| (srgb_encode(tone(i as f32 / Self::N_ENCODE * HDR_MAX)) * 255.0 + 0.5) as u8)
                .collect()
        });
        Lut { linear, encode }
    }

    /// sRGB (0..1) to linear light. Textures are sRGB.
    #[inline]
    fn linear(&self, c: f32) -> f32 {
        self.linear[(c.clamp(0.0, 1.0) * Self::N_LINEAR + 0.5) as usize]
    }

    #[inline]
    fn linear3(&self, c: [f32; 3]) -> [f32; 3] {
        c.map(|c| self.linear(c))
    }

    /// Linear light (any brightness) to an sRGB byte, through the tone curve.
    #[inline]
    fn encode(&self, c: f32) -> u8 {
        self.encode[((c * (1.0 / HDR_MAX)).clamp(0.0, 1.0) * Self::N_ENCODE + 0.5) as usize]
    }
}

/// Brightest linear value the tone curve distinguishes.
const HDR_MAX: f32 = 8.0;

static LINEAR: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
static ENCODE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

fn srgb_decode(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn srgb_encode(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Identity up to 0.6, then an exponential shoulder towards 1: textures
/// keep their colours, and anything brighter than white rolls off smoothly
/// instead of clipping.
fn tone(x: f32) -> f32 {
    const KNEE: f32 = 0.6;
    if x <= KNEE { x } else { KNEE + (1.0 - KNEE) * (1.0 - (-(x - KNEE) / (1.0 - KNEE)).exp()) }
}

/// A rendered image and where it goes on screen (logical pixels).
pub struct Rendered {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub width_px: u32,
    pub height_px: u32,
    /// BGRA, straight alpha.
    pub bgra: Vec<u8>,
}

#[inline]
fn rotate_y(p: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    v3(p.x * c + p.z * s, p.y, p.z * c - p.x * s)
}

/// World-space normal -> body-fixed (latitude, longitude) in radians.
#[inline]
pub fn world_to_lat_lon(n: V3, tilt: f32, spin: f32) -> (f32, f32) {
    let local = rotate_y(n.rotate_x(-tilt), -spin);
    (local.y.clamp(-1.0, 1.0).asin(), (-local.z).atan2(local.x))
}

/// Body-fixed (latitude, longitude) -> world-space unit vector.
pub fn lat_lon_to_world(lat: f32, lon: f32, tilt: f32, spin: f32) -> V3 {
    let local = v3(lat.cos() * lon.cos(), lat.sin(), -lat.cos() * lon.sin());
    rotate_y(local, spin).rotate_x(tilt)
}

/// World -> body-fixed rotation, computed once per body per frame instead of
/// per pixel.
#[derive(Clone, Copy)]
struct BodyFrame {
    m: [[f32; 3]; 3],
}

impl BodyFrame {
    fn new(tilt: f32, spin: f32) -> Self {
        let col = |e: V3| rotate_y(e.rotate_x(-tilt), -spin);
        let (x, y, z) = (col(v3(1., 0., 0.)), col(v3(0., 1., 0.)), col(v3(0., 0., 1.)));
        BodyFrame { m: [[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]] }
    }

    /// The body's rotation axis (north) in world space.
    #[inline]
    fn axis(&self) -> V3 {
        v3(self.m[1][0], self.m[1][1], self.m[1][2])
    }

    /// Texture coordinates (u, v) of a world-space unit normal.
    #[inline]
    fn uv(&self, n: V3) -> (f32, f32) {
        let m = &self.m;
        let lx = m[0][0] * n.x + m[0][1] * n.y + m[0][2] * n.z;
        let ly = m[1][0] * n.x + m[1][1] * n.y + m[1][2] * n.z;
        let lz = m[2][0] * n.x + m[2][1] * n.y + m[2][2] * n.z;
        let lon = fast_atan2(-lz, lx);
        let lat = fast_atan2(ly, (lx * lx + lz * lz).sqrt());
        (lon * (1.0 / TAU) + 0.5, 0.5 - lat * (1.0 / PI))
    }
}

/// atan2 with <2.1e-4 rad error (a 2k texel is ~3e-3 rad), several times faster than libm.
#[inline]
fn fast_atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (mn, mx) = if ax < ay { (ax, ay) } else { (ay, ax) };
    if mx == 0.0 {
        return 0.0;
    }
    let a = mn / mx;
    let s = a * a;
    // Minimax polynomial for atan on [0, 1].
    let mut r = ((-0.046_496_475 * s + 0.159_314_22) * s - 0.327_622_76) * s * a + a;
    if ay > ax {
        r = std::f32::consts::FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = PI - r;
    }
    if y < 0.0 { -r } else { r }
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Screen rectangle (logical px) to render, at a resolution that keeps the
/// total under `budget` device pixels.
fn plan(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    viewport: (f32, f32, f32, f32),
    scale_factor: f32,
    budget: f32,
) -> Option<(f32, f32, f32, f32, f32, u32, u32)> {
    let (vl, vt, vw, vh) = viewport;
    let (l, t) = (left.max(vl).floor(), top.max(vt).floor());
    let (r, b) = (right.min(vl + vw).ceil(), bottom.min(vt + vh).ceil());
    if r - l < 1.0 || b - t < 1.0 {
        return None;
    }
    let (w, h) = (r - l, b - t);
    let k = (scale_factor * (budget / (w * h * scale_factor * scale_factor)).sqrt().min(1.0)).max(0.05);
    let (wp, hp) = ((w * k).ceil().max(1.0) as u32, (h * k).ceil().max(1.0) as u32);
    Some((l, t, w, h, k, wp, hp))
}

/// Screen bounding box (left, top, right, bottom) of a sphere's outline.
///
/// Off the view axis a sphere projects to an ellipse stretched towards the
/// screen edge, so a square sized from the on-axis radius clips it. This
/// projects points of the circle where the eye's lines of sight graze the
/// sphere instead. If part of it is behind the camera, the whole viewport.
fn silhouette_bounds(
    cam: &Camera,
    center: V3,
    radius: f32,
    viewport: (f32, f32, f32, f32),
) -> (f32, f32, f32, f32) {
    const SAMPLES: usize = 64;
    let (vl, vt, vw, vh) = viewport;
    let whole = (vl, vt, vl + vw, vt + vh);
    let to_eye = cam.eye - center;
    let d2 = to_eye.dot(to_eye);
    let r2 = radius * radius;
    if d2 <= r2 {
        return whole;
    }
    let n = to_eye * (1.0 / d2.sqrt());
    let tangent_center = center + to_eye * (r2 / d2);
    let tangent_radius = (r2 * (d2 - r2) / d2).sqrt();
    let helper = if n.y.abs() < 0.9 { v3(0.0, 1.0, 0.0) } else { v3(1.0, 0.0, 0.0) };
    let u = n.cross(helper).normalize();
    let v = n.cross(u);
    let (mut l, mut t, mut rt, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for i in 0..SAMPLES {
        let a = i as f32 / SAMPLES as f32 * std::f32::consts::TAU;
        let p = tangent_center + (u * a.cos() + v * a.sin()) * tangent_radius;
        let Some(s) = cam.project(p) else { return whole };
        (l, t, rt, b) = (l.min(s.x), t.min(s.y), rt.max(s.x), b.max(s.y));
    }
    // Sampling slightly undershoots the true extremes: pad by 2% + 2px.
    let (pad_x, pad_y) = ((rt - l) * 0.02 + 2.0, (b - t) * 0.02 + 2.0);
    (l - pad_x, t - pad_y, rt + pad_x, b + pad_y)
}

/// Ray direction (world) through logical screen point (sx, sy).
#[inline]
fn ray(cam: &Camera, sx: f32, sy: f32) -> V3 {
    (cam.forward + cam.right * ((sx - cam.cx) / cam.focal) + cam.up * ((cam.cy - sy) / cam.focal)).normalize()
}

pub fn render_globe(
    job: &GlobeJob,
    cam: &Camera,
    sun: V3,
    viewport: (f32, f32, f32, f32),
    scale_factor: f32,
    budget: f32,
) -> Option<Rendered> {
    let oc_center = cam.eye - job.center;
    let dist = oc_center.length();
    let r = job.radius;
    if dist <= r * 1.001 {
        return None;
    }
    cam.project(job.center)?;
    let halo = if job.atmosphere.is_some() { 1.07 } else { 1.0 };
    let (l, t, rt, b) = silhouette_bounds(cam, job.center, r * halo, viewport);
    let (left, top, w, h, k, wp, hp) = plan(l, t, rt, b, viewport, scale_factor, budget)?;

    let light = (sun - job.center).normalize();
    let frame = BodyFrame::new(job.tilt, job.spin);
    let lut = Lut::get();
    // World size of one rendered pixel at the sphere, for anti-aliasing.
    let pixel_world = dist / cam.focal / k;
    let mut bgra = vec![0u8; (wp * hp * 4) as usize];

    bgra.par_chunks_mut((wp * 4) as usize).enumerate().for_each(|(j, row)| {
        let sy = top + (j as f32 + 0.5) / k;
        for i in 0..wp as usize {
            let sx = left + (i as f32 + 0.5) / k;
            let d = ray(cam, sx, sy);
            let b = oc_center.dot(d);
            // Closest point of the ray to the centre (relative to the centre).
            let closest = oc_center - d * b;
            let miss = closest.length();
            if b > 0.0 {
                continue; // sphere is behind the ray origin
            }

            let (color, alpha) = if miss < r + pixel_world {
                let disc = r * r - miss * miss;
                let n = if disc > 0.0 {
                    let t = -b - disc.sqrt();
                    (oc_center + d * t) * (1.0 / r)
                } else {
                    closest.normalize()
                };
                let coverage = ((r - miss) / pixel_world + 0.5).clamp(0.0, 1.0);
                (shade(job, &lut, &frame, n, d, light), coverage)
            } else if let Some(atmo) = job.atmosphere {
                // Glow just outside the limb, stronger on the day side.
                let x = (miss - r) / (r * (halo - 1.0));
                if x >= 1.0 {
                    continue;
                }
                let lit = smoothstep(-0.35, 0.5, closest.normalize().dot(light));
                (lut.linear3(atmo), (1.0 - x).powi(2) * 0.55 * lit)
            } else {
                continue;
            };

            let px = &mut row[i * 4..i * 4 + 4];
            px[0] = lut.encode(color[2]);
            px[1] = lut.encode(color[1]);
            px[2] = lut.encode(color[0]);
            px[3] = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
        }
    });

    Some(Rendered { left, top, width: w, height: h, width_px: wp, height_px: hp, bgra })
}

#[inline]
/// The colour of the sphere at normal `n`, in linear light.
fn shade(job: &GlobeJob, lut: &Lut, frame: &BodyFrame, n: V3, view_dir: V3, light: V3) -> [f32; 3] {
    let (u, v) = frame.uv(n);
    let albedo = lut.linear3(job.surface.sample(u, v));
    let mu = (-n.dot(view_dir)).max(0.0); // 1 at disc centre, 0 at the limb

    if job.shading == Shading::Star {
        // Solar limb darkening (quadratic law), stronger in blue, so the
        // edge is dimmer and redder. Bright enough that the core reaches
        // the tone curve's shoulder and reads as white-hot.
        let m = 1.0 - mu;
        let limb = |a: f32, b: f32| (1.0 - a * m - b * m * m).max(0.0);
        let (lr, lg, lb) = (limb(0.48, 0.20), limb(0.60, 0.16), limb(0.78, 0.10));
        // The texture supplies only granulation (its brightness); the colour
        // comes from the photosphere: white-hot at the centre, orange-red
        // towards the edge as the blue fades first.
        let granulation = 0.4 + 1.2 * (0.2126 * albedo[0] + 0.7152 * albedo[1] + 0.0722 * albedo[2]);
        return [2.0 * lr * granulation, 1.4 * lg * granulation, 0.45 * lb * granulation];
    }

    let ndl = n.dot(light);
    let mu0 = ndl.max(0.0);
    // Diffuse reflectance (times the cosine), per material.
    let diffuse = match job.shading {
        Shading::Rock(lunar) if mu0 > 0.0 => (1.0 - lunar) * mu0 + lunar * 2.0 * mu0 / (mu0 + mu + 1e-4),
        _ => mu0,
    };
    // Rings shadow the globe where the line to the Sun crosses them.
    let shadow = job.rings.map_or(1.0, |strip| ring_shadow(strip, frame, n, light));
    let sun = 1.35 * shadow; // irradiance: a white surface facing the Sun ≈ white
    let mut color = albedo.map(|c| c * diffuse * sun + c * 0.0015);

    if job.atmosphere.is_some() && ndl > -0.14 && ndl < 0.16 {
        // Twilight: just past the terminator, sunlight reddened by a long
        // path through the air still reaches the ground.
        let twilight = smoothstep(-0.14, 0.0, ndl) * (1.0 - smoothstep(0.0, 0.16, ndl));
        color = [
            color[0] + albedo[0] * twilight * 0.30 * shadow,
            color[1] + albedo[1] * twilight * 0.12 * shadow,
            color[2] + albedo[2] * twilight * 0.04 * shadow,
        ];
    }

    if job.shading == Shading::Earth {
        let day = smoothstep(-0.12, 0.22, ndl);
        let cloud = job.clouds.map_or(0.0, |(tex, drift)| tex.sample(u - drift / TAU, v)[0]);
        // Ocean glint (water is where blue clearly dominates).
        let water = smoothstep(0.02, 0.10, albedo[2] - albedo[0].max(albedo[1]));
        let reflected = light - n * (2.0 * ndl); // reflect(-L, n) negated
        let spec = reflected.dot(view_dir);
        if spec > 0.9 && water > 0.0 {
            // spec^64 by repeated squaring (powf is slow and this is per pixel).
            let mut g = spec;
            for _ in 0..6 {
                g *= g;
            }
            // Warm, and bright enough to bloom into the shoulder.
            let glint = g * 2.2 * water * (1.0 - cloud) * day;
            color = [color[0] + glint, color[1] + glint * 0.93, color[2] + glint * 0.82];
        }
        // Clouds: bright, diffuse, lit like the surface (with its twilight).
        let cloud_lit = 0.85 * mu0 * sun + 0.0015 + 0.12 * smoothstep(-0.14, 0.08, ndl) * (1.0 - mu0);
        color = mix3(color, [cloud_lit, cloud_lit * 0.97, cloud_lit * 0.94], (cloud * 0.95).min(1.0));
        // City lights on the night side, dimmed under clouds.
        if let Some(night) = job.night {
            let lights = lut.linear3(night.sample(u, v));
            let k = (1.0 - day) * (1.0 - cloud * 0.8) * 1.6;
            color =
                [color[0] + lights[0] * k, color[1] + lights[1] * k * 0.85, color[2] + lights[2] * k * 0.6];
        }
    }

    if let Some(atmo) = job.atmosphere {
        // Scattered light towards the limb on the lit side: blue by day,
        // warmer near the terminator.
        let m = 1.0 - mu;
        let fresnel = m * m * m;
        let amount = fresnel * 0.8 * smoothstep(-0.2, 0.35, ndl) * shadow;
        // Most of the disc gets almost none: skip the colour work there.
        if amount > 0.002 {
            let atmo = lut.linear3(atmo);
            let dusk = 1.0 - smoothstep(0.0, 0.3, ndl);
            let tint = [atmo[0] + 0.35 * dusk, atmo[1] + 0.08 * dusk, atmo[2] * (1.0 - 0.4 * dusk)];
            color = mix3(color, tint.map(|c| c * 0.9), amount.min(0.85));
        }
    }
    color
}

/// How much sunlight reaches the point at normal `n` through the rings:
/// 1 is none blocked. The rings lie in the body's equatorial plane.
fn ring_shadow(strip: &RingStrip, frame: &BodyFrame, n: V3, light: V3) -> f32 {
    let axis = frame.axis();
    let ld = light.dot(axis);
    if ld.abs() < 1e-4 {
        return 1.0; // sunlight edge-on to the rings
    }
    // Ray n + light·t (in planet radii) meets the ring plane at t.
    let t = -n.dot(axis) / ld;
    if t <= 0.0 {
        return 1.0;
    }
    let hit = (n + light * t).length();
    if !(RING_INNER..=RING_OUTER).contains(&hit) {
        return 1.0;
    }
    let at = (hit - RING_INNER) / (RING_OUTER - RING_INNER);
    1.0 - 0.9 * strip.sample(at - 0.004, at + 0.004)[3]
}

/// The Milky Way, at low resolution behind everything.
pub fn render_sky(
    sky: &Texture,
    cam: &Camera,
    viewport: (f32, f32, f32, f32),
    budget: f32,
) -> Option<Rendered> {
    let (vl, vt, vw, vh) = viewport;
    let (left, top, w, h, k, wp, hp) = plan(vl, vt, vl + vw, vt + vh, viewport, 1.0, budget)?;
    // Tilt the galactic plane so the band crosses the view diagonally.
    let galactic_tilt = 1.05f32;
    let mut bgra = vec![0u8; (wp * hp * 4) as usize];
    bgra.par_chunks_mut((wp * 4) as usize).enumerate().for_each(|(j, row)| {
        let sy = top + (j as f32 + 0.5) / k;
        for i in 0..wp as usize {
            let d = ray(cam, left + (i as f32 + 0.5) / k, sy).rotate_x(galactic_tilt);
            let lat = fast_atan2(d.y, (d.x * d.x + d.z * d.z).sqrt());
            let lon = fast_atan2(-d.z, d.x);
            let c = sky.sample(lon / TAU + 0.5, 0.5 - lat / PI);
            let px = &mut row[i * 4..i * 4 + 4];
            px[0] = (c[2] * 0.62 * 255.0) as u8;
            px[1] = (c[1] * 0.58 * 255.0) as u8;
            px[2] = (c[0] * 0.58 * 255.0) as u8;
            px[3] = 255;
        }
    });
    Some(Rendered { left, top, width: w, height: h, width_px: wp, height_px: hp, bgra })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_curve_keeps_textures_and_rolls_off_highlights() {
        for x in [0.0f32, 0.1, 0.3, 0.6] {
            assert!((tone(x) - x).abs() < 1e-6, "identity below the knee at {x}");
        }
        let mut last = 0.0;
        for i in 0..=800 {
            let y = tone(i as f32 / 100.0);
            assert!(y >= last && y <= 1.0, "monotonic and never past white");
            last = y;
        }
        // sRGB round trip through the lookup tables.
        // Below the shoulder (linear 0.6 ≈ byte 203) the round trip is exact.
        let lut = Lut::get();
        for byte in [0u8, 1, 40, 128, 200] {
            let back = lut.encode(lut.linear(byte as f32 / 255.0));
            assert!((back as i32 - byte as i32).abs() <= 1, "{byte} -> {back}");
        }
    }

    #[test]
    fn the_body_axis_is_the_tilted_north_pole() {
        for (tilt, spin) in [(0.0f32, 0.0f32), (0.47, 1.3), (-0.4, 4.0)] {
            let axis = BodyFrame::new(tilt, spin).axis();
            let expected = V3::UP.rotate_x(tilt);
            assert!((axis - expected).length() < 1e-5, "{tilt},{spin}: {axis:?} vs {expected:?}");
        }
    }

    #[test]
    fn rings_shadow_the_winter_hemisphere_only() {
        let strip = RingStrip { rgba: vec![[0.8, 0.7, 0.6, 1.0]; 64] };
        let frame = BodyFrame::new(0.0, 0.0);
        // Sun above the ring plane, 30° up: rings shade the southern side.
        let light = v3(30f32.to_radians().cos(), 30f32.to_radians().sin(), 0.0);
        let south = v3(0.2, -0.6, 0.0).normalize() * 1.0;
        let north = v3(0.2, 0.6, 0.0).normalize();
        assert!(ring_shadow(&strip, &frame, north, light) > 0.99);
        assert!(ring_shadow(&strip, &frame, south, light) < 0.5);
    }

    /// Every pixel whose ray hits the sphere must fall inside the bounds,
    /// including spheres far off the view axis (the "boxy Sun" bug).
    #[test]
    fn silhouette_bounds_contain_off_axis_spheres() {
        let viewport = (0.0, 0.0, 1200.0, 800.0);
        let cam = Camera::orbit(v3(0.0, 0.0, 0.0), 10.0, 0.3, 0.2, 60.0, viewport);
        for center in
            [v3(0.0, 0.0, 0.0), cam.right * 5.0 + cam.forward * 2.0, cam.right * -4.0 + cam.up * 3.0]
        {
            let radius = 2.0;
            let (l, t, r, b) = silhouette_bounds(&cam, center, radius, viewport);
            let oc = cam.eye - center;
            let mut hits = 0;
            for y in (0..800).step_by(2) {
                for x in (0..1200).step_by(2) {
                    let d = ray(&cam, x as f32 + 0.5, y as f32 + 0.5);
                    let bproj = oc.dot(d);
                    let miss = (oc - d * bproj).length();
                    if bproj < 0.0 && miss < radius {
                        hits += 1;
                        let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                        assert!(
                            sx >= l && sx <= r && sy >= t && sy <= b,
                            "({sx},{sy}) outside {:?}",
                            (l, t, r, b)
                        );
                    }
                }
            }
            assert!(hits > 100, "sphere at {center:?} is on screen");
        }
    }

    #[test]
    fn lat_lon_round_trips_through_tilt_and_spin() {
        for (lat, lon) in [(0.3f32, 1.2f32), (-1.1, -2.9), (0.0, 0.0), (1.4, 3.0)] {
            let n = lat_lon_to_world(lat, lon, 0.41, 2.3);
            let (lat2, lon2) = world_to_lat_lon(n, 0.41, 2.3);
            assert!((lat - lat2).abs() < 1e-4 && (lon - lon2).abs() < 1e-4, "{lat},{lon} -> {lat2},{lon2}");
        }
    }

    #[test]
    fn fast_atan2_is_accurate_everywhere() {
        let mut worst = 0.0f32;
        for i in 0..2000 {
            let a = i as f32 / 2000.0 * TAU;
            for r in [0.001f32, 1.0, 1000.0] {
                let (y, x) = (a.sin() * r, a.cos() * r);
                worst = worst.max(
                    (fast_atan2(y, x) - y.atan2(x)).abs().min(TAU - (fast_atan2(y, x) - y.atan2(x)).abs()),
                );
            }
        }
        assert!(worst < 3e-4, "max error {worst}");
    }

    #[test]
    fn body_frame_matches_reference_conversion() {
        let frame = BodyFrame::new(0.41, 2.3);
        for (lat, lon) in [(0.3f32, 1.2f32), (-1.1, -2.9), (0.7, 0.1)] {
            let n = lat_lon_to_world(lat, lon, 0.41, 2.3);
            let (u, v) = frame.uv(n);
            assert!((u - (lon / TAU + 0.5)).abs() < 1e-4 && (v - (0.5 - lat / PI)).abs() < 1e-4);
        }
    }

    #[test]
    fn spinning_moves_surface_eastward() {
        // A point at longitude 0 appears further east (counter-clockwise from above) after spinning.
        let before = lat_lon_to_world(0.0, 0.0, 0.0, 0.0);
        let after = lat_lon_to_world(0.0, 0.0, 0.0, 0.5);
        let world_lon = |p: V3| (-p.z).atan2(p.x);
        assert!(world_lon(after) > world_lon(before));
    }

    /// `cargo test -p solar-explorer --release -- --ignored --nocapture bench`
    #[test]
    #[ignore]
    fn bench_render_earth() {
        let t = Textures::load().unwrap();
        let earth = V3::ZERO + v3(16.0, 0.0, 0.0);
        let job = GlobeJob {
            center: earth,
            radius: 0.69,
            tilt: 0.41,
            spin: 1.0,
            shading: Shading::Earth,
            surface: &t.surfaces[3],
            night: Some(&t.earth_night),
            clouds: Some((&t.earth_clouds, 0.3)),
            atmosphere: Some([0.5, 0.75, 1.0]),
            rings: None,
        };
        for (label, distance) in [("full disc ~560px", 2.6), ("filling the view", 1.3)] {
            let cam = Camera::orbit(earth, distance, 0.8, 0.3, 50.0, (0.0, 0.0, 1000.0, 840.0));
            let start = std::time::Instant::now();
            let n = 30;
            let mut px = 0;
            for _ in 0..n {
                let img =
                    render_globe(&job, &cam, V3::ZERO, (0.0, 0.0, 1000.0, 840.0), 1.0, 1_000_000.0).unwrap();
                px = img.width_px * img.height_px;
            }
            let ms = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
            eprintln!("BENCH {label}: {ms:.2} ms/frame for {px} px ({:.1} ns/px)", ms * 1e6 / px as f64);
        }
    }

    /// Renders the app icon: `ICON_OUT=icon.png ICON_YAW=… cargo test -p solar-explorer -- --ignored export_icon`
    #[test]
    #[ignore]
    fn export_icon() {
        let out = std::env::var("ICON_OUT").expect("set ICON_OUT");
        let yaw: f32 = std::env::var("ICON_YAW").ok().and_then(|y| y.parse().ok()).unwrap_or(0.0);
        let t = Textures::load().unwrap();
        let earth = v3(16.0, 0.0, 0.0);
        let job = GlobeJob {
            center: earth,
            radius: 0.69,
            tilt: 0.41,
            spin: 2.2,
            shading: Shading::Earth,
            surface: &t.surfaces[3],
            night: Some(&t.earth_night),
            clouds: Some((&t.earth_clouds, 0.3)),
            atmosphere: Some([0.45, 0.7, 1.0]),
            rings: None,
        };
        let size = 512.0;
        let cam = Camera::orbit(earth, 2.05, yaw, 0.25, 50.0, (0.0, 0.0, size, size));
        let img = render_globe(&job, &cam, V3::ZERO, (0.0, 0.0, size, size), 1.0, 1e9).unwrap();
        // Place the rendered rect into a square canvas, converting BGRA -> RGBA.
        let mut canvas = image::RgbaImage::new(size as u32, size as u32);
        for y in 0..img.height_px {
            for x in 0..img.width_px {
                let i = ((y * img.width_px + x) * 4) as usize;
                let (cx, cy) = (img.left as u32 + x, img.top as u32 + y);
                if cx < size as u32 && cy < size as u32 {
                    let b = &img.bgra[i..i + 4];
                    canvas.put_pixel(cx, cy, image::Rgba([b[2], b[1], b[0], b[3]]));
                }
            }
        }
        canvas.save(out).unwrap();
    }

    #[test]
    fn all_textures_decode() {
        let t = Textures::load().expect("textures decode");
        assert_eq!(t.surfaces.len(), crate::data::BODIES.len());
        assert_eq!((t.sky.width, t.sky.height), (2048, 1024));
    }
}
