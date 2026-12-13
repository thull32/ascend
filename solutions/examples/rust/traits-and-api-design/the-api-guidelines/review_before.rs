//! A client for the Geo search API, which allows 10 requests per second per key.
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::time::Duration;

#[derive(Clone)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// How the client reaches the network. Tests pass a fake.
pub trait Transport {
    fn get(&self, url: &str) -> Result<String, String>;
}

pub struct GeoClient {
    pub base_url: String,
    pub api_key: String,
    pub timeout: Duration,
    pub max_retries: u32,
    pub calls_made: u32,
    cache: HashMap<String, Vec<Place>>,
    transport: Box<dyn Transport>,
}

impl GeoClient {
    pub fn new(
        base_url: &str,
        api_key: &str,
        timeout_secs: u64,
        max_retries: u32,
        transport: Box<dyn Transport>,
    ) -> GeoClient {
        GeoClient {
            base_url: base_url.to_string(),
            api_key: api_key.to_string(),
            timeout: Duration::from_secs(timeout_secs),
            max_retries,
            calls_made: 0,
            cache: HashMap::new(),
            transport,
        }
    }

    pub fn get_base_url(&self) -> String {
        self.base_url.clone()
    }

    pub fn get_calls_made(&self) -> u32 {
        self.calls_made
    }

    pub fn as_url(&self, query: &str) -> String {
        format!("{}/search?q={}&key={}", self.base_url, query, self.api_key)
    }

    /// Searches for places. Returns false if the request failed.
    pub fn search(&mut self, query: String, results: &mut Vec<Place>) -> bool {
        if let Some(hit) = self.cache.get(&query) {
            results.extend(hit.iter().cloned());
            return true;
        }
        self.calls_made += 1;
        let Ok(body) = self.transport.get(&self.as_url(&query)) else {
            return false;
        };
        let places: Vec<Place> = body.lines().filter_map(parse_place).collect();
        results.extend(places.iter().cloned());
        self.cache.insert(query, places);
        true
    }

    pub fn cached_places(&self) -> HashMap<String, Vec<Place>> {
        self.cache.clone()
    }
}

pub fn remaining_quota(client: &GeoClient) -> u32 {
    10u32.saturating_sub(client.calls_made)
}

pub fn save_csv(places: &Vec<Place>, file: &mut File) -> std::io::Result<()> {
    for p in places {
        writeln!(file, "{},{},{}", p.name, p.lat, p.lon)?;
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
