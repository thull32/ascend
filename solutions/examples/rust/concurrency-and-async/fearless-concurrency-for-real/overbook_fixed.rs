use std::sync::{Barrier, Mutex};
use std::thread;

struct Bookings {
    booked: Vec<u64>,
    waitlist: Vec<u32>,
}

pub struct Venue {
    capacity: usize,
    state: Mutex<Bookings>, // one lock for everything the invariant mentions
}

impl Venue {
    /// Books `guest` if there is room, and waitlists them otherwise.
    pub fn book(&self, guest: u32) -> bool {
        let ticket = issue_ticket(guest); // slow and touches no shared state: before the lock
        let mut state = self.state.lock().unwrap();
        if state.booked.len() >= self.capacity {
            state.waitlist.push(guest);
            return false;
        }
        state.booked.push(ticket);
        true
    }
}

fn issue_ticket(guest: u32) -> u64 {
    let mut h = u64::from(guest) | 1;
    for _ in 0..500 {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
    }
    h
}

fn main() {
    for run in 1..=5 {
        let venue = Venue {
            capacity: 100,
            state: Mutex::new(Bookings {
                booked: Vec::new(),
                waitlist: Vec::new(),
            }),
        };
        let start = Barrier::new(8);
        thread::scope(|s| {
            for t in 0..8 {
                let (venue, start) = (&venue, &start);
                s.spawn(move || {
                    start.wait();
                    for g in 0..1_000 {
                        venue.book(t * 1_000 + g);
                    }
                });
            }
        });
        let state = venue.state.lock().unwrap();
        println!(
            "run {run}: capacity 100, booked {}, waitlisted {}",
            state.booked.len(),
            state.waitlist.len()
        );
    }
}
