use super::{invalid, AppResult};
use crate::{matcher, regions};

// The bounds are only an I/O optimization. A record always needs a US address.
// Include the western Aleutians, south Florida, Hawaii and the District of Columbia.
const UNITED_STATES: &[Bounds] = &[
    Bounds([-125.0, 24.0, -66.0, 50.0]),
    Bounds([-161.0, 18.0, -154.0, 23.0]),
    Bounds([-180.0, 50.0, -129.0, 72.0]),
    Bounds([172.0, 50.0, 180.0, 54.0]),
];

#[derive(Clone, Copy, Debug)]
pub(super) struct Bounds(pub [f64; 4]);

impl Bounds {
    pub fn intersects(&self, other: Bounds) -> bool {
        let [west, south, east, north] = self.0;
        let [x1, y1, x2, y2] = other.0;
        x1 <= east && x2 >= west && y1 <= north && y2 >= south
    }

    pub fn centroid(&self) -> (f64, f64) {
        let [a, b, c, d] = self.0;
        ((a + c) / 2., (b + d) / 2.)
    }

    pub fn area(&self) -> f64 {
        let [a, b, c, d] = self.0;
        (c - a) * (d - b)
    }
}

pub(super) struct Scope {
    pub bounds: Vec<Bounds>,
    state: Option<&'static str>,
    city: Option<String>,
    metro: bool,
}

impl Scope {
    pub fn parse(geo: &str) -> AppResult<Self> {
        let normalized = matcher::normalized(geo);
        let Some(place) = regions::place(geo) else {
            if !matches!(
                normalized.as_str(),
                "" | "us"
                    | "usa"
                    | "u s"
                    | "nationwide"
                    | "united states"
                    | "united states of america"
                    | "america"
            ) {
                return Err(invalid(
                    "Choose a US city and state, state, or United States.",
                ));
            }
            return Ok(Self {
                bounds: UNITED_STATES.to_vec(),
                city: None,
                state: None,
                metro: false,
            });
        };
        let mut areas = regions::resolve(geo, 0);
        let area = areas
            .pop()
            .ok_or_else(|| invalid("No geographic bounds for the requested place."))?;
        let [south, west, north, east]: [f64; 4] = area
            .bbox
            .split(',')
            .filter_map(|x| x.parse().ok())
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| invalid("Invalid regional coordinates."))?;
        let bounds = match (place.state, place.metro) {
            ("Alaska", None) => UNITED_STATES[2..].to_vec(),
            ("Hawaii", None) => vec![UNITED_STATES[1]],
            _ => vec![Bounds([west, south, east, north])],
        };
        Ok(Self {
            bounds,
            state: Some(place.state),
            city: regions::requested_city(geo),
            metro: place.metro.is_some(),
        })
    }

    pub fn intersects(&self, other: Bounds) -> bool {
        self.bounds.iter().any(|a| a.intersects(other))
    }

    pub fn location(
        &self,
        country: &str,
        region: &str,
        city: &str,
        x: f64,
        y: f64,
    ) -> Option<String> {
        if country != "US" || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let code = region.strip_prefix("US-").unwrap_or(region);
        if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let actual = regions::place(code)?;
        if self.state.is_some_and(|s| s != actual.state)
            || (self.metro && !self.intersects(Bounds([x, y, x, y])))
            || self
                .city
                .as_deref()
                .is_some_and(|c| matcher::normalized(city) != matcher::normalized(c))
        {
            return None;
        }
        Some(if city.trim().is_empty() {
            format!("{}, United States", actual.state)
        } else {
            format!("{}, {}, United States", city.trim(), actual.state)
        })
    }
}
