//! PERF-3: how long the Island takes from its shortcut to its first painted frame.
//!
//! The desktop records one sample per show (the shortcut or `--toggle`/`--show` up to the page's first frame after
//! it was mapped) and reports `status.firstFrameMs = {last, p95, samples}` in Link's `app.status` and `--status`.
//! The p95 is over the last [`WINDOW`] shows, nearest-rank, so one slow cold start (the WebView is created on
//! demand) shows in `last` and fades out of `p95` as warm shows follow.

use std::collections::VecDeque;

use serde_json::{Value, json};

/// How many recent shows the p95 covers.
pub const WINDOW: usize = 20;
/// A show that took longer than this was not a show the user waited for (a page that loaded while the machine
/// slept, a debugger): it isn't recorded.
pub const MAX_SAMPLE_MS: u64 = 60_000;

#[derive(Debug, Default, Clone)]
pub struct FirstFrameStats {
    recent: VecDeque<u64>,
}

impl FirstFrameStats {
    pub const fn new() -> Self {
        Self {
            recent: VecDeque::new(),
        }
    }

    pub fn record(&mut self, ms: u64) {
        if ms > MAX_SAMPLE_MS {
            return;
        }
        if self.recent.len() == WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(ms);
    }

    pub fn last(&self) -> Option<u64> {
        self.recent.back().copied()
    }

    /// Nearest-rank 95th percentile of the recent shows.
    pub fn p95(&self) -> Option<u64> {
        if self.recent.is_empty() {
            return None;
        }
        let mut sorted: Vec<u64> = self.recent.iter().copied().collect();
        sorted.sort_unstable();
        let rank = (sorted.len() * 95).div_ceil(100).max(1);
        sorted.get(rank - 1).copied()
    }

    pub fn samples(&self) -> usize {
        self.recent.len()
    }

    /// `{last, p95, samples}`; `last` and `p95` are null before the first show.
    pub fn to_json(&self) -> Value {
        json!({ "last": self.last(), "p95": self.p95(), "samples": self.samples() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_stats_report_nulls() {
        let stats = FirstFrameStats::default();
        assert_eq!(
            stats.to_json(),
            json!({"last": null, "p95": null, "samples": 0})
        );
    }

    #[test]
    fn p95_is_nearest_rank_over_the_last_twenty_shows() {
        let mut stats = FirstFrameStats::default();
        // A cold start, then warm shows.
        stats.record(480);
        for ms in 1..=19 {
            stats.record(40 + ms);
        }
        assert_eq!(stats.samples(), 20);
        assert_eq!(stats.last(), Some(59));
        // 20 samples: rank ceil(19) = 19th smallest, below the cold start.
        assert_eq!(stats.p95(), Some(59));
        let mut with_two_slow = stats.clone();
        with_two_slow.record(300);
        // The cold start left the window; 300 is now the largest, and the 19th smallest is 59.
        assert_eq!(with_two_slow.samples(), 20);
        assert_eq!(with_two_slow.p95(), Some(59));
        with_two_slow.record(310);
        assert_eq!(with_two_slow.p95(), Some(300));
    }

    #[test]
    fn one_sample_is_its_own_p95_and_absurd_samples_are_dropped() {
        let mut stats = FirstFrameStats::default();
        stats.record(72);
        assert_eq!(
            stats.to_json(),
            json!({"last": 72, "p95": 72, "samples": 1})
        );
        stats.record(MAX_SAMPLE_MS + 1);
        assert_eq!(stats.samples(), 1);
    }
}
