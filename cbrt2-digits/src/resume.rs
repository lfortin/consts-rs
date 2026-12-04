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

//! JSON checkpoints for the cube root of 2.
//!
//! Both algorithms store `floor(∛2 × 10^scale)` and extend it by doubling.

use std::path::Path;

use checkpoint::{Progress, RootFile};
use num_bigint::BigUint;
use num_traits::Zero;

use super::{
    Cbrt2Algo, Error, finish_icbrt, format_scaled_cbrt2, halley_step, newton_step,
    scale_for_digits,
};

/// Format `digits` significant digits of ∛2, reading and writing a JSON checkpoint at `path`.
///
/// # Errors
///
/// Returns [`Error::InvalidDigits`] when `digits` is out of range, [`Error::Rounding`]
/// when the scaled integer has the wrong width, and [`Error::Checkpoint`] when the file
/// cannot be read or written.
pub fn format_cbrt2_resumable(digits: u32, algo: Cbrt2Algo, path: &Path) -> Result<String, Error> {
    match run(digits, algo, path, None)? {
        Progress::Finished(text) => Ok(text),
        Progress::Paused => {
            Err(Error::PausedWithoutLimit)
        }
    }
}

fn run(
    digits: u32,
    algo: Cbrt2Algo,
    path: &Path,
    mut limit: Option<u32>,
) -> Result<Progress<String>, Error> {
    let scale = scale_for_digits(digits)?;
    let name = algo.to_string();
    if limit.is_none()
        && let Some(text) = checkpoint::cached_output(path, "cbrt2", &name, digits, true)?
    {
        return Ok(Progress::Finished(text));
    }
    let (scaled, persist) = match cube_root(scale, path, &name, algo, &mut limit)? {
        Progress::Paused => return Ok(Progress::Paused),
        Progress::Finished(saved) => (saved.root, saved.persist),
    };
    let (text, seed) = if persist {
        let pair = checkpoint::display_and_seed(&scaled, digits, super::GUARD_DIGITS)?;
        drop(scaled);
        pair
    } else {
        (
            format_scaled_cbrt2(scaled, digits)?,
            String::new(),
        )
    };
    if limit.is_none() {
        if persist {
            checkpoint::store_json(
                path,
                &RootFile::finished("cbrt2", &name, digits, text.clone(), seed, scale),
            )?;
        } else {
            checkpoint::store_output(path, digits, &text)?;
        }
    }
    Ok(Progress::Finished(text))
}


struct SavedRoot {
    root: BigUint,
    /// `root` is ahead of the file. The caller stores it once, with the digits.
    persist: bool,
}

fn cube_root(
    scale: u32,
    path: &Path,
    algo_name: &str,
    algo: Cbrt2Algo,
    limit: &mut Option<u32>,
) -> Result<Progress<SavedRoot>, Error> {
    if limit.is_none()
        && let Some(saved) = checkpoint::read_summary(path)?
    {
        checkpoint::require_header(
            path,
            saved.version,
            &saved.tool,
            &saved.algo,
            "cbrt2",
            algo_name,
        )?;
        let requested = scale + 1 - super::GUARD_DIGITS;
        if let Some(seed) = saved.seed
            && let Some(root) = lift_exact(&seed, scale, algo)
        {
            return Ok(Progress::Finished(SavedRoot {
                root,
                persist: true,
            }));
        }
        if let (Some(saved_digits), Some(text)) = (saved.digits, saved.text)
            && (1..requested).contains(&saved_digits)
            && let Some(root) = lift_printed(&text, saved_digits, scale, algo)
        {
            return Ok(Progress::Finished(SavedRoot {
                root,
                persist: true,
            }));
        }
    }
    let (mut scale_now, mut root) = match checkpoint::load_json::<checkpoint::RootFile>(path)? {
        None => (0, BigUint::from(1u32)),
        Some(file) => {
            checkpoint::require_header(
                path,
                file.version,
                &file.tool,
                &file.algo,
                "cbrt2",
                algo_name,
            )?;
            match file.root {
                Some(root) => (file.scale, root),
                None => (0, BigUint::from(1u32)),
            }
        }
    };

    if scale_now > scale {
        let seed = root / BigUint::from(10u32).pow(scale_now - scale);
        let root = icbrt_from_seed(&cube_radicand(scale), seed, scale, scale, algo);
        return Ok(Progress::Finished(SavedRoot {
            root,
            persist: false,
        }));
    }
    if scale_now == scale && scale > 0 {
        return Ok(Progress::Finished(SavedRoot {
            root,
            persist: false,
        }));
    }

    while scale_now < scale {
        let next = if scale_now == 0 {
            1.min(scale)
        } else {
            scale_now.saturating_mul(2).min(scale)
        };
        if next <= scale_now {
            break;
        }
        let correct = scale_now.max(1);
        let rad = cube_radicand(next);
        let seed = root * BigUint::from(10u32).pow(next - scale_now);
        root = icbrt_from_seed(&rad, seed, correct, next, algo);
        scale_now = next;
        if scale_now < scale || limit.is_some() {
            let file = RootFile::in_progress("cbrt2", algo_name, scale_now, root.clone());
            if checkpoint::store_and_count(path, &file, limit)? {
                return Ok(Progress::Paused);
            }
        }
    }
    Ok(Progress::Finished(SavedRoot {
        root,
        persist: limit.is_none(),
    }))
}

fn lift_exact(seed: &str, scale: u32, algo: Cbrt2Algo) -> Option<BigUint> {
    if seed.is_empty() || seed.bytes().any(|byte| !byte.is_ascii_digit()) {
        return None;
    }
    let correct = u32::try_from(seed.len()).ok()?.saturating_sub(1).max(1);
    let value = checkpoint::parse_uint_decimal(seed).ok()?;
    let shift = scale.checked_sub(correct)?;
    let shifted = value * BigUint::from(10u32).pow(shift);
    Some(icbrt_from_seed(
        &cube_radicand(scale),
        shifted,
        correct,
        scale,
        algo,
    ))
}

fn lift_printed(text: &str, saved_digits: u32, scale: u32, algo: Cbrt2Algo) -> Option<BigUint> {
    let value = checkpoint::significant_integer(text, saved_digits)?;
    let shift = scale.checked_sub(saved_digits - 1)?;
    let seed = value * BigUint::from(10u32).pow(shift);
    let correct = saved_digits.saturating_sub(1).max(1);
    Some(icbrt_from_seed(
        &cube_radicand(scale),
        seed,
        correct,
        scale,
        algo,
    ))
}

fn cube_radicand(scale: u32) -> BigUint {
    BigUint::from(2u32) * BigUint::from(10u32).pow(scale.saturating_mul(3))
}

/// Cube root from a seed that is already correct to about `correct` digits.
///
/// Newton doubles the correct digits and Halley triples them, then [`finish_icbrt`]
/// lands on the floor.
fn icbrt_from_seed(
    n: &BigUint,
    mut x: BigUint,
    mut correct: u32,
    scale: u32,
    algo: Cbrt2Algo,
) -> BigUint {
    if n.is_zero() {
        return BigUint::zero();
    }
    if x.is_zero() {
        x = BigUint::from(1u32);
        correct = 1;
    }
    let mut steps = 0u32;
    while correct < scale && steps < 64 {
        let y = match algo {
            Cbrt2Algo::Halley => halley_step(&x, n),
            Cbrt2Algo::Newton => newton_step(&x, n),
        };
        if y.is_zero() || y == x {
            break;
        }
        x = y;
        correct = match algo {
            Cbrt2Algo::Halley => correct.saturating_mul(3).max(correct + 1),
            Cbrt2Algo::Newton => correct.saturating_mul(2).max(correct + 1),
        };
        steps += 1;
    }
    finish_icbrt(x, n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cube_gt;
    use crate::{Cbrt2Algo, format_cbrt2_with_algo};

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
            std::env::temp_dir().join(format!("consts-cbrt2-{label}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.join("checkpoint.json"))
    }

    fn pause(digits: u32, algo: Cbrt2Algo, path: &Path, writes: u32) {
        assert!(matches!(
            run(digits, algo, path, Some(writes)).unwrap(),
            Progress::Paused
        ));
    }

    #[test]
    fn lifted_roots_are_exact_floors() {
        for algo in [Cbrt2Algo::Newton, Cbrt2Algo::Halley] {
            let mut x = BigUint::from(1u32);
            let mut s = 0u32;
            let scale = 40u32;
            while s < scale {
                let next = if s == 0 { 1 } else { (s * 2).min(scale) };
                let rad = cube_radicand(next);
                x = icbrt_from_seed(
                    &rad,
                    x * BigUint::from(10u32).pow(next - s),
                    s.max(1),
                    next,
                    algo,
                );
                s = next;
                assert!(!cube_gt(&x, &rad), "{algo:?} scale {s} high");
                assert!(cube_gt(&(&x + 1u32), &rad), "{algo:?} scale {s} low");
            }
        }
    }

    #[test]
    fn resumable_matches_a_fresh_run() {
        for algo in [Cbrt2Algo::Newton, Cbrt2Algo::Halley] {
            let path = scratch("fresh");
            let text = format_cbrt2_resumable(25, algo, &path).unwrap();
            assert_eq!(text, format_cbrt2_with_algo(25, algo).unwrap(), "{algo:?}");
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(raw.contains("\"digits\": 25"), "{algo:?}");
            assert!(raw.contains(&format!("\"text\": \"{text}\"")), "{algo:?}");
        }
    }

    #[test]
    fn extend_and_shrink_match_a_fresh_run() {
        for algo in [Cbrt2Algo::Newton, Cbrt2Algo::Halley] {
            let path = scratch("extend");
            format_cbrt2_resumable(12, algo, &path).unwrap();
            let extended = format_cbrt2_resumable(30, algo, &path).unwrap();
            assert_eq!(extended, format_cbrt2_with_algo(30, algo).unwrap());
            let before = std::fs::read(&path).unwrap();
            let shrunk = format_cbrt2_resumable(8, algo, &path).unwrap();
            assert_eq!(shrunk, format_cbrt2_with_algo(8, algo).unwrap());
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn pause_then_resume_matches_a_fresh_run() {
        for algo in [Cbrt2Algo::Newton, Cbrt2Algo::Halley] {
            let path = scratch("pause");
            pause(20, algo, &path, 1);
            assert!(path.is_file());
            let partial = std::fs::read_to_string(&path).unwrap();
            assert!(!partial.contains("\"digits\""), "{algo:?} {partial}");
            assert!(!partial.contains("\"text\""), "{algo:?}");
            let text = format_cbrt2_resumable(20, algo, &path).unwrap();
            assert_eq!(text, format_cbrt2_with_algo(20, algo).unwrap());
        }
    }

    #[test]
    fn rejects_a_foreign_or_unknown_checkpoint() {
        let path = scratch("foreign");
        std::fs::write(
            &path,
            "{\n  \"version\": 1,\n  \"tool\": \"pi\",\n  \"algo\": \"newton\",\n  \"scale\": 1,\n  \"root\": \"0x1\"\n}\n",
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        let err = format_cbrt2_resumable(10, Cbrt2Algo::Newton, &path).unwrap_err();
        assert!(
            err.to_string().contains("this run is cbrt2 newton"),
            "{err}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        std::fs::write(
            &path,
            "{\n  \"version\": 1,\n  \"tool\": \"cbrt2\",\n  \"algo\": \"newton\",\n  \"scale\": 1,\n  \"root\": \"0x1\",\n  \"extra\": true\n}\n",
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(format_cbrt2_resumable(10, Cbrt2Algo::Newton, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
