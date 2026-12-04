// Copyright (C) 2026 lfortin
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Lesser General Public License as published
// by the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful, but
// WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU Lesser General Public License for more details.
//
// You should have received a copy of the GNU Lesser General Public License
// along with this program in the file LICENSE. If not, see
// <https://www.gnu.org/licenses/>.

//! JSON checkpoints for the golden ratio.
//!
//! Newton and integer square root store `floor(√5 × 10^scale)` while a run is
//! still doubling, then the scaled golden value as `seed`. The continued
//! fraction stores consecutive Fibonacci numbers `F(n)` and `F(n+1)`.

use std::path::Path;

use checkpoint::{IsqrtResume, Progress, RootFile};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};

use super::{
    Error, GoldenAlgo, fib_pair, format_scaled_golden, golden_bit_limit, scale_for_digits,
};

/// Format `digits` significant digits of φ, reading and writing a JSON checkpoint at `path`.
///
/// # Errors
///
/// Returns [`Error::InvalidDigits`] when `digits` is out of range, [`Error::Rounding`]
/// when the scaled integer has the wrong width, and [`Error::Checkpoint`] when the file
/// cannot be read or written.
pub fn format_golden_resumable(
    digits: u32,
    algo: GoldenAlgo,
    path: &Path,
) -> Result<String, Error> {
    match run(digits, algo, path, None)? {
        Progress::Finished(text) => Ok(text),
        Progress::Paused => {
            Err(Error::PausedWithoutLimit)
        }
    }
}

fn run(
    digits: u32,
    algo: GoldenAlgo,
    path: &Path,
    mut limit: Option<u32>,
) -> Result<Progress<String>, Error> {
    let scale = scale_for_digits(digits)?;
    let name = algo.to_string();
    if limit.is_none()
        && let Some(text) = checkpoint::cached_output(path, "golden", &name, digits, true)?
    {
        return Ok(Progress::Finished(text));
    }
    match algo {
        GoldenAlgo::Newton | GoldenAlgo::Isqrt => {
            if limit.is_none()
                && let Some(saved) = checkpoint::read_summary(path)?
            {
                checkpoint::require_header(
                    path,
                    saved.version,
                    &saved.tool,
                    &saved.algo,
                    "golden",
                    &name,
                )?;
                if let Some(seed) = saved.seed.as_deref()
                    && let Some(phi) = lift_phi(seed, scale)
                {
                    let (text, seed) =
                        checkpoint::display_and_seed(&phi, digits, super::GUARD_DIGITS)?;
                    checkpoint::store_json(
                        path,
                        &RootFile::finished("golden", &name, digits, text.clone(), seed, scale),
                    )?;
                    return Ok(Progress::Finished(text));
                }
            }
            let saved = match checkpoint::resume_isqrt(
                IsqrtResume {
                    coeff: 5,
                    guess: 2,
                    scale,
                    path,
                    tool: "golden",
                    algo: &name,
                },
                &mut limit,
                |saved| lift_printed_summary(scale, saved),
            )? {
                Progress::Paused => return Ok(Progress::Paused),
                Progress::Finished(saved) => saved,
            };
            let checkpoint::SavedRoot { root, persist } = saved;
            let phi = {
                let one = BigUint::from(10u32).pow(scale);
                (one + root) >> 1
            };
            let (text, seed) = if persist {
                let pair = checkpoint::display_and_seed(&phi, digits, super::GUARD_DIGITS)?;
                drop(phi);
                pair
            } else {
                (
                    format_scaled_golden(phi, digits)?,
                    String::new(),
                )
            };
            if limit.is_none() {
                if persist {
                    checkpoint::store_json(
                        path,
                        &RootFile::finished("golden", &name, digits, text.clone(), seed, scale),
                    )?;
                } else {
                    checkpoint::store_output(path, digits, &text)?;
                }
            }
            Ok(Progress::Finished(text))
        }
        GoldenAlgo::Cf => {
            let (value, pending) = match fibonacci(scale, path, &name, &mut limit)? {
                Progress::Paused => return Ok(Progress::Paused),
                Progress::Finished(value) => value,
            };
            let text = format_scaled_golden(value, digits)?;
            if limit.is_none() {
                checkpoint::commit_output(path, digits, &text, pending, stamp)?;
            }
            Ok(Progress::Finished(text))
        }
    }
}

fn stamp(state: &mut FibFile, digits: u32, text: &str) {
    state.digits = Some(digits);
    state.text = Some(text.to_string());
}

fn lift_printed_summary(scale: u32, saved: &checkpoint::CheckpointSummary) -> Option<BigUint> {
    let requested = scale + 1 - super::GUARD_DIGITS;
    let (Some(saved_digits), Some(text)) = (saved.digits, saved.text.as_deref()) else {
        return None;
    };
    if !(1..requested).contains(&saved_digits) {
        return None;
    }
    lift_printed(text, saved_digits, scale)
}

fn lift_phi(seed: &str, scale: u32) -> Option<BigUint> {
    if seed.is_empty() || seed.bytes().any(|byte| !byte.is_ascii_digit()) {
        return None;
    }
    let mut correct = u32::try_from(seed.len()).ok()?.saturating_sub(1).max(1);
    if correct >= scale {
        return None;
    }
    let value = checkpoint::parse_uint_decimal(seed).ok()?;
    let one = BigUint::from(10u32).pow(scale);
    let mut y = value * BigUint::from(10u32).pow(scale - correct);
    let square_scale = &one * &one;
    let mut steps = 0u32;
    while correct < scale && steps < 64 {
        let doubled = &y << 1;
        if doubled <= one {
            return None;
        }
        let denom = doubled - &one;
        let next = (&y * &y + &square_scale) / &denom;
        if next == y {
            return Some(y);
        }
        y = next;
        correct = correct.saturating_mul(2).max(correct + 1);
        steps += 1;
    }
    if correct >= scale { Some(y) } else { None }
}

fn lift_printed(text: &str, saved_digits: u32, scale: u32) -> Option<BigUint> {
    let phi = checkpoint::significant_integer(text, saved_digits)?;
    let place = BigUint::from(10u32).pow(saved_digits - 1);
    let doubled = &phi << 1;
    if doubled < place {
        return None;
    }
    let sqrt5_digits = doubled - place;
    let shift = scale.checked_sub(saved_digits - 1)?;
    let seed = sqrt5_digits * BigUint::from(10u32).pow(shift);
    let correct = saved_digits.saturating_sub(1).max(1);
    Some(checkpoint::isqrt_from_seed(
        &square_radicand(scale),
        seed,
        correct,
        scale,
    ))
}

fn square_radicand(scale: u32) -> BigUint {
    BigUint::from(5u32) * BigUint::from(10u32).pow(scale.saturating_mul(2))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FibFile {
    version: u32,
    tool: String,
    algo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digits: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    n: u64,
    #[serde(with = "checkpoint::uint")]
    q: BigUint,
    #[serde(with = "checkpoint::uint")]
    p: BigUint,
}

fn fibonacci(
    scale: u32,
    path: &Path,
    algo: &str,
    limit: &mut Option<u32>,
) -> Result<Progress<(BigUint, Option<FibFile>)>, Error> {
    let bit_limit = golden_bit_limit(scale);
    let n_target = ((bit_limit + 2) * 14_405 / 10_000 + 1).max(2);
    let mut state = match checkpoint::load_json::<FibFile>(path)? {
        None => FibFile {
            version: checkpoint::VERSION,
            tool: "golden".to_string(),
            algo: algo.to_string(),
            digits: None,
            text: None,
            n: 0,
            q: BigUint::from(0u32),
            p: BigUint::from(1u32),
        },
        Some(file) => {
            checkpoint::require_header(path, file.version, &file.tool, &file.algo, "golden", algo)?;
            file
        }
    };

    let mut dirty = false;
    loop {
        if state.n >= n_target && state.q.bits() >= bit_limit {
            break;
        }
        if state.n >= n_target {
            while state.q.bits() < bit_limit {
                let p_next = &state.p + &state.q;
                state.q = std::mem::replace(&mut state.p, p_next);
                state.n += 1;
            }
            dirty = true;
            if limit.is_some() && checkpoint::store_and_count(path, &state, limit)? {
                return Ok(Progress::Paused);
            }
            if limit.is_some() {
                dirty = false;
            }
            break;
        }
        let next = checkpoint::next_doubling(state.n, n_target);
        let (q, p) = fib_advance(&state.q, &state.p, next - state.n);
        state.q = q;
        state.p = p;
        state.n = next;
        dirty = true;
        let done = state.n >= n_target && state.q.bits() >= bit_limit;
        if (!done || limit.is_some()) && checkpoint::store_and_count(path, &state, limit)? {
            return Ok(Progress::Paused);
        }
        if !done || limit.is_some() {
            dirty = false;
        }
        if done {
            break;
        }
    }

    let value = {
        let one = BigUint::from(10u32).pow(scale);
        (&state.p * one) / &state.q
    };
    let pending = (limit.is_none() && dirty).then_some(state);
    Ok(Progress::Finished((value, pending)))
}

/// `(F(n+d), F(n+d+1))` from `(F(n), F(n+1))`.
fn fib_advance(q: &BigUint, p: &BigUint, distance: u64) -> (BigUint, BigUint) {
    let (fd, fd1) = fib_pair(distance);
    let earlier = &fd1 - &fd;
    let new_q = &fd * p + &earlier * q;
    let new_p = &fd1 * p + &fd * q;
    (new_q, new_p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GoldenAlgo, format_golden_with_algo};

    struct Scratch(std::path::PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = std::path::Path;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl AsRef<std::path::Path> for Scratch {
        fn as_ref(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Some(dir) = self.0.parent() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    fn scratch(label: &str) -> Scratch {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("consts-golden-{label}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.join("checkpoint.json"))
    }

    fn pause(digits: u32, algo: GoldenAlgo, path: &Path, writes: u32) {
        assert!(matches!(
            run(digits, algo, path, Some(writes)).unwrap(),
            Progress::Paused
        ));
    }

    #[test]
    fn lifted_roots_match_integer_sqrt() {
        for scale in [1u32, 2, 5, 20, 40, 50] {
            let mut x = BigUint::from(2u32);
            let mut s = 0u32;
            while s < scale {
                let next = if s == 0 { 1 } else { (s * 2).min(scale) };
                let rad = BigUint::from(5u32) * BigUint::from(10u32).pow(next * 2);
                x = checkpoint::isqrt_from_seed(
                    &rad,
                    x * BigUint::from(10u32).pow(next - s),
                    s.max(1),
                    next,
                );
                s = next;
                assert_eq!(x, rad.sqrt(), "scale {s}");
            }
        }
    }

    #[test]
    fn phi_lift_returns_only_a_converged_value() {
        assert!(lift_phi("", 30).is_none());
        assert!(lift_phi("1", 30).is_none());
        let scale = 30u32;
        let sqrt5 = (BigUint::from(5u32) * BigUint::from(10u32).pow(scale * 2)).sqrt();
        let phi = (BigUint::from(10u32).pow(scale) + sqrt5) >> 1;
        let (_text, seed) = checkpoint::display_and_seed(&phi, 11, super::super::GUARD_DIGITS).unwrap();
        let lifted = lift_phi(&seed, 60).unwrap();
        let sqrt5_wide = (BigUint::from(5u32) * BigUint::from(10u32).pow(120)).sqrt();
        let expected = (BigUint::from(10u32).pow(60) + sqrt5_wide) >> 1;
        assert_eq!(lifted, expected);
    }

    #[test]
    fn resumable_matches_a_fresh_run() {
        for algo in [GoldenAlgo::Newton, GoldenAlgo::Isqrt, GoldenAlgo::Cf] {
            let path = scratch("fresh");
            let text = format_golden_resumable(25, algo, &path).unwrap();
            assert_eq!(text, format_golden_with_algo(25, algo).unwrap(), "{algo:?}");
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(raw.contains("\"digits\": 25"), "{algo:?}");
            assert!(raw.contains(&format!("\"text\": \"{text}\"")), "{algo:?}");
        }
    }

    #[test]
    fn extend_and_shrink_match_a_fresh_run() {
        for algo in [GoldenAlgo::Newton, GoldenAlgo::Isqrt, GoldenAlgo::Cf] {
            let path = scratch("extend");
            format_golden_resumable(12, algo, &path).unwrap();
            let extended = format_golden_resumable(30, algo, &path).unwrap();
            assert_eq!(extended, format_golden_with_algo(30, algo).unwrap());
            let before = std::fs::read(&path).unwrap();
            let shrunk = format_golden_resumable(8, algo, &path).unwrap();
            assert_eq!(shrunk, format_golden_with_algo(8, algo).unwrap());
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn pause_then_resume_matches_a_fresh_run() {
        for algo in [GoldenAlgo::Newton, GoldenAlgo::Isqrt, GoldenAlgo::Cf] {
            let path = scratch("pause");
            pause(20, algo, &path, 1);
            assert!(path.is_file());
            let partial = std::fs::read_to_string(&path).unwrap();
            assert!(!partial.contains("\"digits\""), "{algo:?} {partial}");
            assert!(!partial.contains("\"text\""), "{algo:?}");
            let text = format_golden_resumable(20, algo, &path).unwrap();
            assert_eq!(text, format_golden_with_algo(20, algo).unwrap());
        }
    }

    #[test]
    fn rejects_a_foreign_or_unknown_checkpoint() {
        let path = scratch("foreign");
        std::fs::write(
            &path,
            "{\n  \"version\": 1,\n  \"tool\": \"pi\",\n  \"algo\": \"newton\",\n  \"scale\": 1,\n  \"root\": \"0x2\"\n}\n",
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        let err = format_golden_resumable(10, GoldenAlgo::Newton, &path).unwrap_err();
        assert!(
            err.to_string().contains("this run is golden newton"),
            "{err}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        std::fs::write(
            &path,
            "{\n  \"version\": 1,\n  \"tool\": \"golden\",\n  \"algo\": \"newton\",\n  \"scale\": 1,\n  \"root\": \"0x2\",\n  \"extra\": true\n}\n",
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(format_golden_resumable(10, GoldenAlgo::Newton, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
