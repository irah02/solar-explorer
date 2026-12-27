//! The bodies of the Solar System: real orbital elements and facts, plus the
//! compressed scale used for display (true scale would make planets
//! invisible dots).

use crate::ephemeris::Orbit;

pub struct Body {
    pub name: &'static str,
    pub kind: &'static str,
    pub color: u32,
    /// Mean radius in km.
    pub radius_km: f32,
    /// Semi-major axis in AU (around the Sun), or `None` for the Sun / moons.
    pub au: Option<f32>,
    /// How it moves around its parent.
    pub orbit: Orbit,
    /// Orbital inclination to the ecliptic, degrees.
    pub inclination: f32,
    /// Sidereal rotation period in Earth days (negative = retrograde).
    pub rotation_days: f32,
    /// Axial tilt, degrees.
    pub obliquity: f32,
    /// Index of the body this one orbits (for moons).
    pub parent: Option<usize>,
    pub rings: bool,
    pub atmosphere: Option<u32>,
    pub moons: &'static str,
    pub day: &'static str,
    pub temperature: &'static str,
    pub trivia: [&'static str; 3],
}

pub const SUN: usize = 0;
pub const EARTH: usize = 3;

pub static BODIES: &[Body] = &[
    Body {
        name: "Sun",
        kind: "G-type main-sequence star",
        color: 0xffc94a,
        radius_km: 696_340.0,
        au: None,
        orbit: Orbit::new(1.0, 0.0, 0.0, 0.0),
        inclination: 0.0,
        rotation_days: 25.38,
        obliquity: 7.25,
        parent: None,
        rings: false,
        atmosphere: None,
        moons: "8 planets",
        day: "~25 days at the equator",
        temperature: "5,500 °C surface",
        trivia: [
            "The Sun holds about 99.86% of all the mass in the Solar System.",
            "Sunlight takes about 8 minutes 20 seconds to reach Earth.",
            "Its core reaches roughly 15 million °C.",
        ],
    },
    Body {
        name: "Mercury",
        kind: "Terrestrial planet",
        color: 0xa8a29e,
        radius_km: 2_439.7,
        au: Some(0.387),
        orbit: Orbit::new(87.9691, 252.251, 77.456, 0.20563),
        inclination: 7.0,
        rotation_days: 58.646,
        obliquity: 0.03,
        parent: None,
        rings: false,
        atmosphere: None,
        moons: "0",
        day: "176 Earth days (solar day)",
        temperature: "−180 to 430 °C",
        trivia: [
            "A solar day on Mercury lasts 176 Earth days, which is two Mercury years.",
            "It is the closest planet to the Sun, yet not the hottest: Venus is.",
            "Mercury is shrinking: cooling has wrinkled its crust into cliffs called scarps.",
        ],
    },
    Body {
        name: "Venus",
        kind: "Terrestrial planet",
        color: 0xe8c27e,
        radius_km: 6_051.8,
        au: Some(0.723),
        orbit: Orbit::new(224.7008, 181.98, 131.564, 0.00677),
        inclination: 3.39,
        rotation_days: -243.02,
        obliquity: 2.64,
        parent: None,
        rings: false,
        atmosphere: Some(0xf5deb3),
        moons: "0",
        day: "243 Earth days (retrograde)",
        temperature: "≈ 465 °C",
        trivia: [
            "Venus spins backwards compared with most planets.",
            "Its day (243 Earth days) is longer than its year (225 Earth days).",
            "A runaway greenhouse effect makes it the hottest planet.",
        ],
    },
    Body {
        name: "Earth",
        kind: "Terrestrial planet",
        color: 0x3b7ddd,
        radius_km: 6_371.0,
        au: Some(1.0),
        orbit: Orbit::new(365.25636, 100.464, 102.937, 0.01671),
        inclination: 0.0,
        rotation_days: 0.99727,
        obliquity: 23.44,
        parent: None,
        rings: false,
        atmosphere: Some(0x7cc4ff),
        moons: "1",
        day: "24 hours",
        temperature: "≈ 15 °C average",
        trivia: [
            "The only world known to have liquid water oceans on its surface.",
            "Earth is the densest planet in the Solar System.",
            "Its spin is slowing: days grow about 1.7 milliseconds longer per century.",
        ],
    },
    Body {
        name: "Moon",
        kind: "Natural satellite of Earth",
        color: 0xc8c8c8,
        radius_km: 1_737.4,
        au: None,
        orbit: Orbit { precession: 0.111_404, ..Orbit::new(27.321661, 218.316, 83.353, 0.0549) },
        inclination: 5.1,
        rotation_days: 27.32,
        obliquity: 6.68,
        parent: Some(EARTH),
        rings: false,
        atmosphere: None,
        moons: "—",
        day: "27.3 Earth days",
        temperature: "−130 to 120 °C",
        trivia: [
            "The Moon drifts about 3.8 cm farther from Earth every year.",
            "It is tidally locked, so we always see the same side.",
            "Twelve people have walked on its surface.",
        ],
    },
    Body {
        name: "Mars",
        kind: "Terrestrial planet",
        color: 0xc1440e,
        radius_km: 3_389.5,
        au: Some(1.524),
        orbit: Orbit::new(686.9796, 355.447, 336.06, 0.0934),
        inclination: 1.85,
        rotation_days: 1.02596,
        obliquity: 25.19,
        parent: None,
        rings: false,
        atmosphere: None,
        moons: "2",
        day: "24 h 37 min",
        temperature: "≈ −63 °C average",
        trivia: [
            "Olympus Mons is about 22 km tall, roughly 2.5 times the height of Everest.",
            "Its red colour comes from iron oxide (rust) in the dust.",
            "Sunsets on Mars look blue.",
        ],
    },
    Body {
        name: "Jupiter",
        kind: "Gas giant",
        color: 0xc9a37a,
        radius_km: 69_911.0,
        au: Some(5.203),
        orbit: Orbit::new(4332.59, 34.396, 14.728, 0.04839),
        inclination: 1.3,
        rotation_days: 0.41354,
        obliquity: 3.13,
        parent: None,
        rings: false,
        atmosphere: None,
        moons: "90+",
        day: "9 h 56 min",
        temperature: "≈ −110 °C (cloud tops)",
        trivia: [
            "The Great Red Spot is a storm wider than Earth.",
            "Jupiter has the shortest day of any planet: under 10 hours.",
            "More than 1,300 Earths could fit inside it.",
        ],
    },
    Body {
        name: "Saturn",
        kind: "Gas giant",
        color: 0xe3cf8f,
        radius_km: 58_232.0,
        au: Some(9.537),
        orbit: Orbit::new(10759.22, 49.954, 92.599, 0.05386),
        inclination: 2.49,
        rotation_days: 0.44401,
        obliquity: 26.73,
        parent: None,
        rings: true,
        atmosphere: None,
        moons: "140+",
        day: "10 h 33 min",
        temperature: "≈ −140 °C",
        trivia: [
            "Saturn is less dense than water.",
            "Its rings are mostly ice, and only about 10 metres thick in places.",
            "Winds near its equator reach about 1,800 km/h.",
        ],
    },
    Body {
        name: "Uranus",
        kind: "Ice giant",
        color: 0x9fd9e0,
        radius_km: 25_362.0,
        au: Some(19.19),
        orbit: Orbit::new(30688.5, 313.238, 170.954, 0.04726),
        inclination: 0.77,
        rotation_days: -0.71833,
        obliquity: 82.23,
        parent: None,
        rings: false,
        atmosphere: Some(0xc9f1f5),
        moons: "28+",
        day: "17 h 14 min",
        temperature: "≈ −195 °C",
        trivia: [
            "Uranus rotates on its side, tilted about 98°.",
            "Each pole gets about 42 years of continuous sunlight, then 42 of darkness.",
            "It was the first planet discovered with a telescope (1781).",
        ],
    },
    Body {
        name: "Neptune",
        kind: "Ice giant",
        color: 0x3f5fd9,
        radius_km: 24_622.0,
        au: Some(30.07),
        orbit: Orbit::new(60182.0, 304.88, 44.965, 0.00859),
        inclination: 1.77,
        rotation_days: 0.67125,
        obliquity: 28.32,
        parent: None,
        rings: false,
        atmosphere: Some(0x7f9cff),
        moons: "16",
        day: "16 h 6 min",
        temperature: "≈ −200 °C",
        trivia: [
            "Neptune has the fastest winds in the Solar System: over 2,000 km/h.",
            "It was predicted by mathematics before anyone saw it (1846).",
            "One Neptune year lasts about 165 Earth years.",
        ],
    },
];

/// Display radius of a body, in scene units (compressed with a power law).
pub fn display_radius(index: usize) -> f32 {
    match index {
        SUN => 3.6,
        i => 0.25 * (BODIES[i].radius_km / 1000.0).powf(0.55),
    }
}

/// Display orbit radius, in scene units (square-root compressed distances).
pub fn display_orbit(index: usize) -> f32 {
    let body = &BODIES[index];
    match (body.au, body.parent) {
        (Some(au), _) => 4.0 + 12.0 * au.sqrt(),
        (None, Some(_)) => 1.7,
        (None, None) => 0.0,
    }
}

/// How far the camera sits from a focused body.
pub fn focus_distance(index: usize) -> f32 {
    match index {
        SUN => 22.0,
        i if BODIES[i].rings => display_radius(i) * 9.0,
        i => (display_radius(i) * 8.0).max(3.0),
    }
}

/// Major cities, shown as markers when the camera is close to Earth.
/// (name, latitude°, longitude°)
pub static CITIES: &[(&str, f32, f32)] = &[
    ("London", 51.51, -0.13),
    ("Paris", 48.86, 2.35),
    ("Berlin", 52.52, 13.40),
    ("Cairo", 30.04, 31.24),
    ("Lagos", 6.52, 3.38),
    ("Nairobi", -1.29, 36.82),
    ("Moscow", 55.76, 37.62),
    ("Dubai", 25.20, 55.27),
    ("Mumbai", 19.08, 72.88),
    ("Chennai", 13.08, 80.27),
    ("Beijing", 39.90, 116.40),
    ("Tokyo", 35.68, 139.69),
    ("Sydney", -33.87, 151.21),
    ("New York", 40.71, -74.01),
    ("Los Angeles", 34.05, -118.24),
    ("Mexico City", 19.43, -99.13),
    ("São Paulo", -23.55, -46.63),
    ("Buenos Aires", -34.60, -58.38),
];
