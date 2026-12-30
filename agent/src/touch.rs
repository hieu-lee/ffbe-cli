//! Gestures of one finger, at the points that the snapshot reports. `Finger::touch` of the host
//! hands them to the game.

use crate::host::Finger;
use std::time::Duration;

/// The numbers are those of the PC version's message.
#[derive(Clone, Copy, PartialEq)]
pub enum Act { Down = 0, Move = 1, Up = 2 }

/// Hands one touch at a point to the game.
pub type Deliver<'a> = dyn FnMut(Act, (f32, f32)) -> Result<(), String> + 'a;

impl Finger {
    /// Hold a drag from `from` to `to` while `hold` returns true (it is
    /// polled every 50ms), then release.
    pub fn drag_while(&self, from: (f32, f32), to: (f32, f32), mut hold: impl FnMut() -> bool) -> Result<(), String> {
        self.touch(|send| {
            send(Act::Down, from)?;
            for i in 1..=5 {
                std::thread::sleep(Duration::from_millis(16));
                send(Act::Move, between(from, to, i as f32 / 5.0))?;
            }
            while hold() {
                std::thread::sleep(Duration::from_millis(50));
                send(Act::Move, to)?;
            }
            send(Act::Up, to)
        })
    }

    /// Hold the virtual pad: press at `mid`, then follow `to` (polled every 16 ms, about a frame)
    /// until it returns None, and release. No touch at all (it would be a tap) when it does at once.
    pub fn stick(&self, mid: (f32, f32), mut to: impl FnMut() -> Option<(f32, f32)>) -> Result<(), String> {
        self.touch(|send| {
            let Some(mut at) = to() else { return Ok(()) };
            send(Act::Down, mid)?;
            loop {
                send(Act::Move, at)?;
                std::thread::sleep(Duration::from_millis(16));
                let Some(next) = to() else { return send(Act::Up, at) };
                at = next;
            }
        })
    }

    /// Press at `from`, move to `to` over `ms` milliseconds (staying put for a tap or hold),
    /// then release.
    pub fn gesture(&self, from: (f32, f32), to: (f32, f32), ms: u64) -> Result<(), String> {
        const STEPS: u64 = 10;
        self.touch(|send| {
            send(Act::Down, from)?;
            for i in 1..=STEPS {
                std::thread::sleep(Duration::from_millis(ms / STEPS));
                if from != to {
                    send(Act::Move, between(from, to, i as f32 / STEPS as f32))?;
                }
            }
            send(Act::Up, to)
        })
    }

    /// Tap several points, each after `wait(i)` returns; false leaves out the rest. A tap is a press and
    /// a release back to back, so that taps without a wait between them reach the game in one frame.
    pub fn taps(&self, taps: &[(f32, f32)], mut wait: impl FnMut(usize) -> Result<bool, String>) -> Result<(), String> {
        self.touch(|send| {
            for (i, &at) in taps.iter().enumerate() {
                if !wait(i)? {
                    break;
                }
                send(Act::Down, at)?;
                send(Act::Up, at)?;
            }
            Ok(())
        })
    }
}

/// The point at the part `f` of the way.
fn between(a: (f32, f32), b: (f32, f32), f: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
}
