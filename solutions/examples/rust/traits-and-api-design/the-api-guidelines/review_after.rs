//! A client for the Geo search API, which allows 10 requests per second per key.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let transport = geo::Canned("Lisbon,38.72,-9.14");
//! let mut client = geo::GeoClient::builder("my-key")
//!     .timeout(std::time::Duration::from_secs(5))
//!     .build(transport)?;
//! for place in client.search("Lisbon")? {
//!     println!("{} at {}, {}", place.name, place.lat, place.lon);
//! }
//! # Ok(())
//! # }
//! ```
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::time::Duration;

/// A search result. Plain data, so its fields are public.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// How the client reaches the network. Implement it to use another HTTP
/// stack, or a fake in tests; it stays dyn compatible so the client can box it.
pub trait Transport {
    /// # Errors
    ///
    /// Any I/O or HTTP failure, as an [`io::Error`].
    fn get(&self, url: &str) -> io::Result<String>;
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GeoError {
    #[error("the request failed")]
    Transport(#[source] io::Error),
    #[error("line {line} of the response is not `name,lat,lon`")]
    BadResponse { line: usize },
    #[error("base url must start with http:// or https://")]
    BadBaseUrl,
}

/// Configures a [`GeoClient`]. Created by [`GeoClient::builder`].
#[must_use = "a builder does nothing until you call `build`"]
#[derive(Debug, Clone)]
pub struct GeoClientBuilder {
    api_key: String,
    base_url: String,
    timeout: Duration,
}

impl GeoClientBuilder {
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into();
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Builds the client.
    ///
    /// # Errors
    ///
    /// [`GeoError::BadBaseUrl`] if the base URL is not `http://` or `https://`.
    pub fn build(self, transport: impl Transport + 'static) -> Result<GeoClient, GeoError> {
        if !self.base_url.starts_with("http://") && !self.base_url.starts_with("https://") {
            return Err(GeoError::BadBaseUrl);
        }
        Ok(GeoClient {
            config: self,
            calls_made: 0,
            cache: HashMap::new(),
            transport: Box::new(transport),
        })
    }
}

pub struct GeoClient {
    config: GeoClientBuilder,
    calls_made: u32,
    cache: HashMap<String, Vec<Place>>,
    transport: Box<dyn Transport>,
}

/// Prints the configuration without the API key.
impl fmt::Debug for GeoClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeoClient")
            .field("base_url", &self.config.base_url)
            .field("calls_made", &self.calls_made)
            .finish_non_exhaustive()
    }
}

impl GeoClient {
    /// Starts configuring a client for `api_key`, with the public endpoint and
    /// a 10-second timeout.
    pub fn builder(api_key: impl Into<String>) -> GeoClientBuilder {
        GeoClientBuilder {
            api_key: api_key.into(),
            base_url: "https://geo.example.com/v1".to_string(),
            timeout: Duration::from_secs(10),
        }
    }

    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.config.timeout
    }

    /// Requests made so far; answers served from the cache do not count.
    #[must_use]
    pub fn calls_made(&self) -> u32 {
        self.calls_made
    }

    /// Requests left this second, assuming the 10-per-second limit.
    #[must_use]
    pub fn remaining_quota(&self) -> u32 {
        10u32.saturating_sub(self.calls_made)
    }

    /// Searches for places matching `query`, from the cache when it can.
    ///
    /// # Errors
    ///
    /// [`GeoError::Transport`] if the request fails, and
    /// [`GeoError::BadResponse`] if the reply cannot be parsed.
    pub fn search(&mut self, query: &str) -> Result<Vec<Place>, GeoError> {
        if let Some(hit) = self.cache.get(query) {
            return Ok(hit.clone());
        }
        self.calls_made += 1;
        let body = self
            .transport
            .get(&self.url_for(query))
            .map_err(GeoError::Transport)?;
        let places = body
            .lines()
            .enumerate()
            .map(|(i, line)| parse_place(line).ok_or(GeoError::BadResponse { line: i + 1 }))
            .collect::<Result<Vec<_>, _>>()?;
        self.cache.insert(query.to_string(), places.clone());
        Ok(places)
    }

    /// The cached results, by query, in no particular order.
    pub fn cached(&self) -> impl Iterator<Item = (&str, &[Place])> {
        self.cache.iter().map(|(q, p)| (q.as_str(), p.as_slice()))
    }

    fn url_for(&self, query: &str) -> String {
        let c = &self.config;
        format!("{}/search?q={query}&key={}", c.base_url, c.api_key)
    }
}

/// Writes `places` as CSV lines. Pass `&mut file` to keep using the file.
///
/// # Errors
///
/// Whatever error `out` returns.
pub fn write_csv<'a, W: io::Write>(
    places: impl IntoIterator<Item = &'a Place>,
    mut out: W,
) -> io::Result<()> {
    for p in places {
        writeln!(out, "{},{},{}", p.name, p.lat, p.lon)?;
    }
    Ok(())
}

fn parse_place(line: &str) -> Option<Place> {
    let mut fields = line.split(',');
    let name = fields.next()?.to_string();
    let lat = fields.next()?.trim().parse().ok()?;
    let lon = fields.next()?.trim().parse().ok()?;
    Some(Place { name, lat, lon })
}

/// A transport that answers every request with the same body.
pub struct Canned(pub &'static str);

impl Transport for Canned {
    fn get(&self, _url: &str) -> io::Result<String> {
        Ok(self.0.to_string())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut client = GeoClient::builder("k-123")
        .timeout(Duration::from_secs(5))
        .build(Canned("Lisbon,38.72,-9.14"))?;
    let places = client.search("lisbon")?;
    client.search("lisbon")?; // served from the cache
    let mut csv = Vec::new();
    write_csv(&places, &mut csv)?;
    print!("{}", String::from_utf8(csv)?);
    println!("{client:?}, {} left", client.remaining_quota());
    let broken = GeoClient::builder("k").base_url("geo.example.com").build(Canned(""));
    println!("{}", broken.unwrap_err());
    Ok(())
}
