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

//! JSON checkpoints for the square root of 3.
//!
//! Newton stores `floor(√3 × 10^scale)`. The continued fraction stores
//! `(2 + √3)^k = p + q√3`. Both extend to a higher digit count.

use std::path::Path;

use checkpoint::{IsqrtResume, Progress, RootFile};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};

use super::{
    Error, Sqrt3Algo, convergent_bits, format_scaled_sqrt3, pell_pow, scale_for_digits,
};

/// Format `digits` significant digits of √3, reading and writing a JSON checkpoint at `path`.
///
/// # Errors
///
/// Returns [`Error::InvalidDigits`] when `digits` is out of range, [`Error::Rounding`]
/// when the scaled integer has the wrong width, and [`Error::Checkpoint`] when the file
/// cannot be read or written.
pub fn format_sqrt3_resumable(digits: u32, algo: Sqrt3Algo, path: &Path) -> Result<String, Error> {
    match run(digits, algo, path, None)? {
        Progress::Finished(text) => Ok(text),
        Progress::Paused => {
            Err(Error::PausedWithoutLimit)
        }
    }
}

fn run(
    digits: u32,
    algo: Sqrt3Algo,
    path: &Path,
    mut limit: Option<u32>,
) -> Result<Progress<String>, Error> {
    let scale = scale_for_digits(digits)?;
    let name = algo.to_string();
    if limit.is_none()
        && let Some(text) = checkpoint::cached_output(path, "sqrt3", &name, digits, true)?
    {
        return Ok(Progress::Finished(text));
    }
    match algo {
        Sqrt3Algo::Newton => {
            let saved = match checkpoint::resume_isqrt(
                IsqrtResume {
                    coeff: 3,
                    guess: 1,
                    scale,
                    path,
                    tool: "sqrt3",
                    algo: &name,
                },
                &mut limit,
                |saved| checkpoint::lift_saved_root(3, scale, super::GUARD_DIGITS, saved),
            )? {
                Progress::Paused => return Ok(Progress::Paused),
                Progress::Finished(saved) => saved,
            };
            finish_root(path, &name, digits, scale, saved, &limit)
        }
        Sqrt3Algo::Cf => {
            let (value, pending) = match sqrt3_cf(scale, path, &name, &mut limit)? {
                Progress::Paused => return Ok(Progress::Paused),
                Progress::Finished(value) => value,
            };
            let text = format_scaled_sqrt3(value, digits)?;
            if limit.is_none() {
                checkpoint::commit_output(path, digits, &text, pending, stamp)?;
            }
            Ok(Progress::Finished(text))
        }
    }
}

fn finish_root(
    path: &Path,
    algo: &str,
    digits: u32,
    scale: u32,
    saved: checkpoint::SavedRoot,
    limit: &Option<u32>,
) -> Result<Progress<String>, Error> {
    let checkpoint::SavedRoot { root, persist } = saved;
    let (text, seed) = if persist {
        let pair = checkpoint::display_and_seed(&root, digits, super::GUARD_DIGITS)?;
        drop(root);
        pair
    } else {
        (
            format_scaled_sqrt3(root, digits)?,
            String::new(),
        )
    };
    if limit.is_none() {
        if persist {
            checkpoint::store_json(
                path,
                &RootFile::finished("sqrt3", algo, digits, text.clone(), seed, scale),
            )?;
        } else {
            checkpoint::store_output(path, digits, &text)?;
        }
    }
    Ok(Progress::Finished(text))
}

fn stamp(state: &mut PellFile, digits: u32, text: &str) {
    state.digits = Some(digits);
    state.text = Some(text.to_string());
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PellFile {
    version: u32,
    tool: String,
    algo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digits: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    k: u64,
    #[serde(with = "checkpoint::uint")]
    p: BigUint,
    #[serde(with = "checkpoint::uint")]
    q: BigUint,
}

fn sqrt3_cf(
    scale: u32,
    path: &Path,
    algo: &str,
    limit: &mut Option<u32>,
) -> Result<Progress<(BigUint, Option<PellFile>)>, Error> {
    let needed_bits = convergent_bits(scale);
    let k_target = ((needed_bits + 2) * 5264 / 10_000 + 1).max(1);
    let mut state = match checkpoint::load_json::<PellFile>(path)? {
        None => PellFile {
            version: checkpoint::VERSION,
            tool: "sqrt3".to_string(),
            algo: algo.to_string(),
            digits: None,
            text: None,
            k: 0,
            p: BigUint::from(1u32),
            q: BigUint::from(0u32),
        },
        Some(file) => {
            checkpoint::require_header(path, file.version, &file.tool, &file.algo, "sqrt3", algo)?;
            file
        }
    };

    let mut dirty = false;
    loop {
        if state.k >= k_target && state.q.bits() >= needed_bits {
            break;
        }
        if state.k >= k_target {
            while state.q.bits() < needed_bits {
                let p_next = (&state.p << 1) + (&state.q << 1) + &state.q;
                let q_next = &state.p + (&state.q << 1);
                state.p = p_next;
                state.q = q_next;
                state.k += 1;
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
        let next = checkpoint::next_doubling(state.k, k_target);
        let (p2, q2) = pell_pow(next - state.k);
        // (p + q√3)(p2 + q2√3) = (p p2 + 3 q q2) + (p q2 + q p2)√3.
        let p_next = &state.p * &p2 + &state.q * &q2 * 3u32;
        let q_next = &state.p * &q2 + &state.q * &p2;
        state.p = p_next;
        state.q = q_next;
        state.k = next;
        dirty = true;
        let done = state.k >= k_target && state.q.bits() >= needed_bits;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Sqrt3Algo, format_sqrt3_with_algo};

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
            std::env::temp_dir().join(format!("consts-sqrt3-{label}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.join("checkpoint.json"))
    }

    fn pause(digits: u32, algo: Sqrt3Algo, path: &Path, writes: u32) {
        assert!(matches!(
            run(digits, algo, path, Some(writes)).unwrap(),
            Progress::Paused
        ));
    }

    #[test]
    fn lifted_roots_match_integer_sqrt() {
        for scale in [1u32, 2, 5, 20, 40, 50] {
            let mut x = BigUint::from(1u32);
            let mut s = 0u32;
            while s < scale {
                let next = if s == 0 { 1 } else { (s * 2).min(scale) };
                let rad = BigUint::from(3u32) * BigUint::from(10u32).pow(next * 2);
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
    fn resumable_matches_a_fresh_run() {
        for algo in [Sqrt3Algo::Newton, Sqrt3Algo::Cf] {
            let path = scratch("fresh");
            let text = format_sqrt3_resumable(25, algo, &path).unwrap();
            assert_eq!(text, format_sqrt3_with_algo(25, algo).unwrap(), "{algo:?}");
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(raw.contains("\"digits\": 25"), "{algo:?}");
            assert!(raw.contains(&format!("\"text\": \"{text}\"")), "{algo:?}");
        }
    }

    #[test]
    fn extend_and_shrink_match_a_fresh_run() {
        for algo in [Sqrt3Algo::Newton, Sqrt3Algo::Cf] {
            let path = scratch("extend");
            format_sqrt3_resumable(12, algo, &path).unwrap();
            let extended = format_sqrt3_resumable(30, algo, &path).unwrap();
            assert_eq!(extended, format_sqrt3_with_algo(30, algo).unwrap());
            let before = std::fs::read(&path).unwrap();
            let shrunk = format_sqrt3_resumable(8, algo, &path).unwrap();
            assert_eq!(shrunk, format_sqrt3_with_algo(8, algo).unwrap());
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn pause_then_resume_matches_a_fresh_run() {
        for algo in [Sqrt3Algo::Newton, Sqrt3Algo::Cf] {
            let path = scratch("pause");
            pause(20, algo, &path, 1);
            assert!(path.is_file());
            let partial = std::fs::read_to_string(&path).unwrap();
            assert!(!partial.contains("\"digits\""), "{algo:?} {partial}");
            assert!(!partial.contains("\"text\""), "{algo:?}");
            let text = format_sqrt3_resumable(20, algo, &path).unwrap();
            assert_eq!(text, format_sqrt3_with_algo(20, algo).unwrap());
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
        let err = format_sqrt3_resumable(10, Sqrt3Algo::Newton, &path).unwrap_err();
        assert!(
            err.to_string().contains("this run is sqrt3 newton"),
            "{err}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        std::fs::write(
            &path,
            "{\n  \"version\": 1,\n  \"tool\": \"sqrt3\",\n  \"algo\": \"newton\",\n  \"scale\": 1,\n  \"root\": \"0x1\",\n  \"extra\": true\n}\n",
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(format_sqrt3_resumable(10, Sqrt3Algo::Newton, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
