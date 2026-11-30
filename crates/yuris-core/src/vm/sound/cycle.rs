//! Running the sound worker through a long virtual wait.
//!
//! The worker runs every 20 ms, and the private silent leaf alone keeps it
//! running for ever. A wait has no length limit, but while a sound only
//! loops, its state repeats, and whole periods can be skipped.

use super::super::super::{Fault, Host};
use super::{Node, Runtime};

/// Shorter waits run every iteration of all sounds together.
const LONG_MS: i64 = 10_000;
const ITERATION_MS: i64 = 20;

/// The period of a decoder that refills half a ring at a time can be as long
/// as the product of two sources. After this many iterations, 46 hours, only
/// the cursor and the counters must repeat, and the decoder may be elsewhere
/// in the source.
const EXACT_ITERATIONS: i64 = if cfg!(test) { 1 << 15 } else { 1 << 23 };

/// Run all iterations up to `until`, if that is far away. The runtime has just
/// finished one. Without queued operations sounds do not affect each other.
pub(super) fn run(runtime: &mut Runtime, until: i64, host: &mut impl Host) -> Result<(), Fault> {
    let wait = until.saturating_sub(runtime.now);
    if wait < LONG_MS || !runtime.queue.is_empty() || runtime.global_paused {
        return Ok(());
    }
    // The end of a released sound would let the worker reach its siblings.
    let changing = runtime.active.iter().any(|id| {
        let node = &runtime.nodes[id];
        node.released() && !steady(node)
    });
    if changing {
        return Ok(());
    }
    let iterations = wait / ITERATION_MS;
    let skipped = runtime.skipped()?;
    // The worker rests while nothing plays.
    let mut last = runtime.now;
    for id in &runtime.active {
        let reached = !skipped.contains(id);
        if let Some(node) = runtime.nodes.get_mut(id) {
            last = last.max(run_node(
                node,
                id,
                runtime.version,
                runtime.now,
                iterations,
                reached,
                host,
            )?);
        }
    }
    runtime
        .active
        .retain(|id| runtime.nodes.get(id).is_some_and(Node::playing));
    runtime.now += iterations * ITERATION_MS;
    runtime.next_worker = runtime.now.saturating_add(ITERATION_MS);
    runtime.last_update = last;
    Ok(())
}

/// Returns the time of the last iteration, which can end the sound.
fn run_node(
    node: &mut Node,
    id: &[u8],
    version: u32,
    mut now: i64,
    mut left: i64,
    reached: bool,
    host: &mut impl Host,
) -> Result<i64, Fault> {
    // Brent's search: compare every iteration with a snapshot, and take a new
    // one after twice as many iterations.
    let mut seen: Option<(Node, i32, i32)> = None;
    let (mut length, mut limit, mut searched) = (0, 64, 0);
    while left > 0 && node.playing() {
        now += ITERATION_MS;
        left -= 1;
        node.advance_cursor(now, version)?;
        node.fade(now, version);
        let mut positioned = false;
        if reached {
            positioned = node.natural_end(id, version, host)?;
            node.refill(version)?;
        }
        if positioned || !steady(node) {
            seen = None;
            (length, limit, searched) = (0, 64, 0);
            continue;
        }
        length += 1;
        searched += 1;
        let exact = searched < EXACT_ITERATIONS;
        match &seen {
            Some((snapshot, loop_count, decoder_loops)) if repeats(node, snapshot, now, exact) => {
                let loops = node.loop_count.wrapping_sub(*loop_count);
                let decoded = i64::from(*decoder_loops) - i64::from(node.decoder_loops);
                let mut count = left / length;
                // Stop before a pass that ends the sound or the decoder.
                if loops != 0 {
                    let rest = i64::from(node.loops.wrapping_sub(node.loop_count) as u32);
                    let rest = if rest == 0 { 1 << 32 } else { rest };
                    count = count.min((rest - 1) / i64::from(loops as u32));
                }
                if decoded > 0 {
                    count = count.min((i64::from(node.decoder_loops) - 2).max(0) / decoded);
                }
                let skipped = count * length;
                left -= skipped;
                now += skipped * ITERATION_MS;
                node.position_tick = now;
                node.loop_count = node
                    .loop_count
                    .wrapping_add(loops.wrapping_mul(count as i32));
                node.decoder_loops -= (decoded * count) as i32;
                if frozen_fade(node) {
                    let moved = (skipped * ITERATION_MS) as u32;
                    node.fade_start = node.fade_start.wrapping_add(moved);
                    node.pause_tick = node.pause_tick.wrapping_add(moved);
                }
                seen = None;
                (length, limit, searched) = (0, 64, 0);
            }
            Some(_) if length < limit => {}
            _ => {
                seen = Some((comparable(node, now), node.loop_count, node.decoder_loops));
                length = 0;
                limit *= 2;
            }
        }
    }
    Ok(now)
}

/// A fade that its own pause moves along with the clock.
fn frozen_fade(node: &Node) -> bool {
    matches!(node.state, 2 | 4) && node.paused
}

/// Whether the clock itself changes nothing about the sound.
fn steady(node: &Node) -> bool {
    let endless = node.slope == 0 && node.origin < node.target && node.completed == 0;
    node.state == 3 || frozen_fade(node) || endless
}

fn repeats(node: &Node, snapshot: &Node, now: i64, exact: bool) -> bool {
    // Most iterations differ here.
    if node.ring_position != snapshot.ring_position || node.position != snapshot.position {
        return false;
    }
    if exact {
        return node.decoder_position == snapshot.decoder_position
            && comparable(node, now) == *snapshot;
    }
    let plain = |node: &Node| {
        node.seam
            .is_none_or(|seam| seam == (node.end, node.restart))
    };
    let mut node = comparable(node, now);
    let same = plain(&node) && plain(snapshot);
    node.seam = snapshot.seam;
    node.decoder_position = snapshot.decoder_position;
    node.decoder_time = snapshot.decoder_time;
    node.decoder_loops = snapshot.decoder_loops;
    node.silence_bytes = snapshot.silence_bytes;
    node.pcm = snapshot.pcm.clone();
    same && node == *snapshot
}

/// The state without the counters and times that only move. What they change
/// is checked separately.
fn comparable(node: &Node, now: i64) -> Node {
    let mut node = node.clone();
    if frozen_fade(&node) {
        node.fade_start = node.fade_start.wrapping_sub(now as u32);
        node.pause_tick = node.pause_tick.wrapping_sub(now as u32);
    }
    node.position_tick = 0;
    node.loop_count = 0;
    // Two or more remaining passes behave alike.
    node.decoder_loops = node.decoder_loops.min(2);
    node
}
