//! What the tests of several zMark crates share. Not published: a
//! crate's development dependencies are paths, which cargo leaves out of
//! the published manifest.

use std::time::{Duration, Instant};

/// The rounds that decide on a quiet machine.
const FEWEST_ROUNDS: usize = 5;

/// How long the measurement goes on while the answer is no.
const PATIENCE: Duration = Duration::from_secs(60);

/// Asserts that work grows with its input and not with its square:
/// `big`, on ten times the input of `small`, takes less than 25 times as
/// long. Linear work measures at about 10, quadratic work at 50 and above.
///
/// # Panics
///
/// As [`assert_takes_at_most`] does.
pub fn assert_linear(name: &str, small: impl FnMut(), big: impl FnMut()) {
    assert_takes_at_most(25.0, name, small, big);
}

/// Asserts that `second` takes less than `most` times as long as `first`.
///
/// Both run in turns and the least time of each counts. A busy machine
/// takes the processor away in the middle of a run, more surely the
/// longer the run is, so one that looks too slow is measured again until
/// it is not, or a minute has passed. That lets no slow code through:
/// other work on the machine can only add to the time a run takes, so
/// the least times are the ones nearest the work's own.
///
/// # Panics
///
/// Panics when `second` still takes `most` times as long after a minute.
pub fn assert_takes_at_most(most: f64, name: &str, first: impl FnMut(), second: impl FnMut()) {
    if let Err(measured) = compare(most, PATIENCE, first, second) {
        panic!("{name}: {measured}, where less than {most} was expected");
    }
}

/// What [`assert_takes_at_most`] checks, with the time it may take. The
/// error says what was measured.
fn compare(
    most: f64,
    patience: Duration,
    mut first: impl FnMut(),
    mut second: impl FnMut(),
) -> Result<(), String> {
    fn time(work: &mut impl FnMut()) -> Duration {
        let start = Instant::now();
        work();
        start.elapsed()
    }
    let started = Instant::now();
    let (mut best_first, mut best_second) = (Duration::MAX, Duration::MAX);
    let mut rounds = 0;
    loop {
        rounds += 1;
        best_first = best_first.min(time(&mut first));
        best_second = best_second.min(time(&mut second));
        if rounds < FEWEST_ROUNDS {
            continue;
        }
        let ratio = best_second.as_secs_f64() / best_first.as_secs_f64().max(1e-6);
        if ratio < most {
            return Ok(());
        }
        if started.elapsed() >= patience {
            return Err(format!(
                "{best_first:?} and {best_second:?}, {ratio:.1} times as long, \
                 in the best of {rounds} rounds"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread::sleep;

    use super::*;

    /// Work that takes `millis`, and `delay` more in its first `slow` runs.
    fn work(millis: u64, delay: u64, slow: usize) -> impl FnMut() {
        let mut runs = 0;
        move || {
            runs += 1;
            let extra = if runs <= slow { delay } else { 0 };
            sleep(Duration::from_millis(millis + extra));
        }
    }

    #[test]
    fn slow_work_fails_however_often_it_is_measured() {
        let patience = Duration::from_millis(400);
        let measured = compare(25.0, patience, work(1, 0, 0), work(60, 0, 0));
        assert!(measured.is_err());
    }

    #[test]
    fn a_busy_spell_does_not_fail_fast_work() {
        let slow_start = work(2, 200, FEWEST_ROUNDS + 2);
        assert_eq!(compare(25.0, PATIENCE, work(2, 0, 0), slow_start), Ok(()));
    }
}
