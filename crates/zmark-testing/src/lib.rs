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
    let start = Instant::now();
    if let Err(measured) = compare(most, || start.elapsed(), first, second) {
        panic!("{name}: {measured}, where less than {most} was expected");
    }
}

/// What [`assert_takes_at_most`] checks, by a clock that says how much
/// time has passed. The error says what was measured.
fn compare(
    most: f64,
    clock: impl Fn() -> Duration,
    mut first: impl FnMut(),
    mut second: impl FnMut(),
) -> Result<(), String> {
    let time = |work: &mut dyn FnMut()| {
        let start = clock();
        work();
        clock() - start
    };
    let started = clock();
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
        if clock() - started >= PATIENCE {
            return Err(format!(
                "{best_first:?} and {best_second:?}, {ratio:.1} times as long, \
                 in the best of {rounds} rounds"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Compares works on a clock that only they move: what one takes in
    /// each of its rounds, in milliseconds.
    fn compared(first: impl Fn(usize) -> u64, second: impl Fn(usize) -> u64) -> Result<(), String> {
        // Not zero: only the time since the start counts.
        let now = Cell::new(Duration::from_secs(20));
        let work = |takes: &dyn Fn(usize) -> u64, round: &mut usize| {
            *round += 1;
            now.set(now.get() + Duration::from_millis(takes(*round)));
        };
        let (mut rounds, mut more_rounds) = (0, 0);
        compare(
            25.0,
            || now.get(),
            || work(&first, &mut rounds),
            || work(&second, &mut more_rounds),
        )
    }

    #[test]
    fn slow_work_fails_however_often_it_is_measured() {
        let measured = compared(|_| 1, |_| 60).expect_err("60 times as long");
        assert_eq!(
            measured,
            "1ms and 60ms, 60.0 times as long, in the best of 984 rounds"
        );
        assert!(compared(|_| 2, |_| 50).is_err());
    }

    #[test]
    fn fast_work_passes() {
        assert_eq!(compared(|_| 2, |_| 49), Ok(()));
        // Faster than the clock can tell.
        assert_eq!(compared(|_| 0, |_| 0), Ok(()));
    }

    /// Both are measured the same number of times, and no more than it
    /// takes.
    #[test]
    fn each_work_runs_in_every_round() {
        let (mut first, mut second) = (0, 0);
        assert_linear("nothing", || first += 1, || second += 1);
        assert_eq!((first, second), (FEWEST_ROUNDS, FEWEST_ROUNDS));
    }

    #[test]
    fn a_busy_spell_does_not_fail_fast_work() {
        let busy_at_first = |round| if round <= 40 { 500 } else { 20 };
        assert_eq!(compared(|_| 2, busy_at_first), Ok(()));
        assert_eq!(
            compared(|round| busy_at_first(round) / 10, busy_at_first),
            Ok(())
        );
    }
}
