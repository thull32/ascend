use std::sync::{Barrier, Mutex};
use std::thread;

pub struct Venue {
    capacity: usize,
    booked: Mutex<Vec<u64>>,
    waitlist: Mutex<Vec<u32>>,
}

impl Venue {
    /// Books `guest` if there is room, and waitlists them otherwise.
    pub fn book(&self, guest: u32) -> bool {
        if self.booked.lock().unwrap().len() >= self.capacity {
            self.waitlist.lock().unwrap().push(guest);
            return false;
        }
        let ticket = issue_ticket(guest); // a microsecond of work between check and act
        self.booked.lock().unwrap().push(ticket);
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
            booked: Mutex::new(Vec::new()),
            waitlist: Mutex::new(Vec::new()),
        };
        let start = Barrier::new(8);
        thread::scope(|s| {
            for t in 0..8 {
                let (venue, start) = (&venue, &start);
                s.spawn(move || {
                    start.wait(); // all eight threads start booking together
                    for g in 0..1_000 {
                        venue.book(t * 1_000 + g);
                    }
                });
            }
        });
        let booked = venue.booked.lock().unwrap().len();
        let waiting = venue.waitlist.lock().unwrap().len();
        println!("run {run}: capacity 100, booked {booked}, waitlisted {waiting}");
    }
}
