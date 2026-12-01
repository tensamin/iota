use dashmap::DashSet;
use std::sync::{Arc, Mutex, atomic::AtomicBool};

#[derive(Clone)]
pub struct DaemonState {
    pub app: Arc<Mutex<AppState>>,
    pub active_tasks: Arc<DashSet<String>>,
}

impl DaemonState {
    pub fn new() -> Self {
        Self {
            app: Arc::new(Mutex::new(AppState::new())),
            active_tasks: Arc::new(DashSet::new()),
        }
    }
}

impl Default for DaemonState {
    fn default() -> Self {
        Self::new()
    }
}

pub const MAX_POINTS: usize = 1000;

pub static UNIQUE: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Debug)]
pub struct UiLogEntry {
    pub timestamp_ms: u128,
    pub sender: String,
    pub message: String,
    pub is_error: bool,
}

#[derive(Clone)]
pub struct AppState {
    pub cpu: Vec<(f64, f64)>,
    pub ram: Vec<(f64, f64)>,
    pub storage: Vec<(f64, f64)>,
    pub ping: Vec<(f64, f64)>,
    pub net_up: Vec<(f64, f64)>,
    pub net_down: Vec<(f64, f64)>,
    pub sys_info: String,
    next_sample_id: u64,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            cpu: Vec::new(),
            ram: Vec::new(),
            storage: Vec::new(),
            ping: Vec::new(),
            net_up: Vec::new(),
            net_down: Vec::new(),
            sys_info: String::from("Loading..."),
            next_sample_id: 0,
        }
    }

    pub fn push_cpu(&mut self, pt: (f64, f64)) {
        let x = self.next_sample();
        self.cpu.push((x, pt.1));
        if self.cpu.len() > MAX_POINTS {
            self.cpu.remove(0);
        }
    }

    pub fn push_ram(&mut self, pt: (f64, f64)) {
        let x = self.next_sample();
        self.ram.push((x, pt.1));
        if self.ram.len() > MAX_POINTS {
            self.ram.remove(0);
        }
    }

    pub fn push_storage(&mut self, usage: f64) {
        let x = self.next_sample();
        self.storage.push((x, usage));
        if self.storage.len() > MAX_POINTS {
            self.storage.remove(0);
        }
    }

    pub fn push_ping_val(&mut self, pt: f64) {
        let x = self.next_sample();
        self.ping.push((x, pt));
        if self.ping.len() > MAX_POINTS {
            self.ping.remove(0);
        }
    }

    pub fn push_net_up(&mut self, pt: (f64, f64)) {
        let x = self.next_sample();
        self.net_up.push((x, pt.1));
        if self.net_up.len() > MAX_POINTS {
            self.net_up.remove(0);
        }
    }

    pub fn push_net_down(&mut self, pt: (f64, f64)) {
        let x = self.next_sample();
        self.net_down.push((x, pt.1));
        if self.net_down.len() > MAX_POINTS {
            self.net_down.remove(0);
        }
    }

    fn next_sample(&mut self) -> f64 {
        let value = self.next_sample_id as f64;
        self.next_sample_id = self.next_sample_id.saturating_add(1);
        value
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_coordinates_remain_monotonic_after_history_rollover() {
        let mut state = AppState::new();
        for value in 0..(MAX_POINTS + 25) {
            state.push_ping_val(value as f64);
        }
        assert_eq!(state.ping.len(), MAX_POINTS);
        assert!(state.ping.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
