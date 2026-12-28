use serde::Serialize;
use std::io;
use std::time::{Duration, Instant};

use crate::GoOn;

/// The map has this many squares, whatever the size of the disk.
pub const CELLS: usize = 400;
const CHUNK: u64 = 1 << 20;
const PIECE: u64 = 64 << 10;
const BLOCK: u64 = 4 << 10;
const SLOW: Duration = Duration::from_millis(500);
/// Each bad block can cost the disk seconds. After this many the rest of the
/// chunk is given up.
const GIVE_UP: usize = 32;
const TELL_EVERY: Duration = Duration::from_millis(200);

/// Something to read from. Reads must be aligned to 4 KiB.
pub trait Source: Send {
    fn size(&self) -> u64;
    fn read(&mut self, offset: u64, len: usize) -> io::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cell {
    Unread,
    Good,
    Slow,
    Bad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Range {
    pub start: u64,
    pub len: u64,
}

pub struct Scan {
    pub cells: Vec<Cell>,
    pub read: u64,
    pub total: u64,
    /// Bytes per second, over the time spent reading.
    pub speed: u64,
    pub slow: u64,
    pub bad: Vec<Range>,
    busy: Duration,
}

impl Scan {
    /// One letter per square, for the window.
    pub fn map(&self) -> String {
        let letter = |c: &Cell| match c {
            Cell::Unread => '.',
            Cell::Good => 'g',
            Cell::Slow => 's',
            Cell::Bad => 'b',
        };
        self.cells.iter().map(letter).collect()
    }

    pub fn bad_bytes(&self) -> u64 {
        self.bad.iter().map(|r| r.len).sum()
    }

    fn mark(&mut self, start: u64, end: u64, size: u64, cell: Cell) {
        let square = |at: u64| (at as u128 * CELLS as u128 / size as u128) as usize;
        let first = square(start);
        for old in &mut self.cells[first..square(end.min(size)).max(first + 1)] {
            *old = (*old).max(cell);
        }
    }

    fn add_bad(&mut self, start: u64, len: u64) {
        match self.bad.last_mut() {
            Some(last) if last.start + last.len == start => last.len += len,
            _ => self.bad.push(Range { start, len }),
        }
    }
}

/// Reads the whole disk, or with `quick` one megabyte per square of the map.
/// Never writes.
pub fn scan(
    source: &mut dyn Source,
    quick: bool,
    go_on: GoOn,
    tell: &mut dyn FnMut(&Scan),
) -> io::Result<Scan> {
    let size = source.size() / BLOCK * BLOCK;
    let step = if quick {
        (size / CELLS as u64 / CHUNK).max(1) * CHUNK
    } else {
        CHUNK
    };
    let mut scan = Scan {
        cells: vec![Cell::Unread; CELLS],
        read: 0,
        total: (0..size)
            .step_by(step as usize)
            .map(|at| CHUNK.min(size - at))
            .sum(),
        speed: 0,
        slow: 0,
        bad: Vec::new(),
        busy: Duration::ZERO,
    };
    let mut told = Instant::now();
    let mut at = 0;
    while at < size {
        go_on()?;
        let len = CHUNK.min(size - at);
        let started = Instant::now();
        let mut result = source.read(at, len as usize);
        let mut took = started.elapsed();
        scan.busy += took;
        if result.is_ok() && took > SLOW {
            // Another program may just have been using the disk.
            let again = Instant::now();
            result = source.read(at, len as usize);
            took = again.elapsed();
        }
        let cell = match result {
            Err(e) if gone(&e) => return Err(e),
            Err(_) => {
                narrow(source, at, len, go_on, &mut scan)?;
                Cell::Bad
            }
            Ok(()) if took > SLOW => {
                scan.slow += 1;
                Cell::Slow
            }
            Ok(()) => Cell::Good,
        };
        scan.mark(at, at + step, size, cell);
        scan.read += len;
        scan.speed = (scan.read as f64 / scan.busy.as_secs_f64().max(1e-6)) as u64;
        if told.elapsed() >= TELL_EVERY {
            told = Instant::now();
            tell(&scan);
        }
        at += step;
    }
    tell(&scan);
    Ok(scan)
}

/// The disk was pulled out. Without this check every block after that would
/// count as bad.
fn gone(e: &io::Error) -> bool {
    #[cfg(unix)]
    return matches!(e.raw_os_error(), Some(libc::ENODEV | libc::ENXIO));
    // ERROR_NO_SUCH_DEVICE and ERROR_DEVICE_NOT_CONNECTED.
    #[cfg(not(unix))]
    return e.kind() == io::ErrorKind::NotFound || matches!(e.raw_os_error(), Some(433 | 1167));
}

/// Finds the exact bad blocks of a chunk that could not be read as a whole.
fn narrow(
    source: &mut dyn Source,
    start: u64,
    len: u64,
    go_on: GoOn,
    scan: &mut Scan,
) -> io::Result<()> {
    let end = start + len;
    let mut bad = 0;
    for piece in (start..end).step_by(PIECE as usize) {
        let piece_len = PIECE.min(end - piece);
        if source.read(piece, piece_len as usize).is_ok() {
            continue;
        }
        for block in (piece..piece + piece_len).step_by(BLOCK as usize) {
            go_on()?;
            match source.read(block, BLOCK as usize) {
                Ok(()) => {}
                Err(e) if gone(&e) => return Err(e),
                Err(_) => {
                    bad += 1;
                    if bad == GIVE_UP {
                        scan.add_bad(block, end - block);
                        return Ok(());
                    }
                    scan.add_bad(block, BLOCK);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        size: u64,
        bad: Vec<u64>,
        slow: Option<u64>,
        reads: usize,
        gone_after: usize,
    }

    impl Fake {
        fn new(size: u64) -> Self {
            let bad = Vec::new();
            Self {
                size,
                bad,
                slow: None,
                reads: 0,
                gone_after: usize::MAX,
            }
        }
    }

    impl Source for Fake {
        fn size(&self) -> u64 {
            self.size
        }
        fn read(&mut self, offset: u64, len: usize) -> io::Result<()> {
            assert!(
                offset.is_multiple_of(BLOCK) && (len as u64).is_multiple_of(BLOCK),
                "not aligned"
            );
            assert!(offset + len as u64 <= self.size, "past the end");
            self.reads += 1;
            if self.reads > self.gone_after {
                #[cfg(unix)]
                return Err(io::Error::from_raw_os_error(libc::ENODEV));
                #[cfg(not(unix))]
                return Err(io::ErrorKind::NotFound.into());
            }
            let hit = |at: &u64| (offset..offset + len as u64).contains(at);
            if self.slow.as_ref().is_some_and(hit) {
                std::thread::sleep(SLOW + Duration::from_millis(20));
            }
            if self.bad.iter().any(hit) {
                return Err(io::Error::other("bad sector"));
            }
            Ok(())
        }
    }

    const MB: u64 = 1 << 20;

    fn run(source: &mut Fake, quick: bool) -> Scan {
        scan(source, quick, &|| Ok(()), &mut |_| {}).unwrap()
    }

    #[test]
    fn a_good_disk_is_read_completely() {
        // Not a multiple of anything.
        let mut disk = Fake::new(37 * MB + 12_288 + 512);
        let result = run(&mut disk, false);
        assert_eq!(result.read, 37 * MB + 12_288);
        assert_eq!(result.read, result.total);
        assert!(result.bad.is_empty() && result.map() == "g".repeat(CELLS));
    }

    #[test]
    fn bad_and_slow_places_are_found_exactly() {
        let mut disk = Fake::new(800 * MB);
        disk.bad = vec![5 * MB + 8192, 5 * MB + 12_288, 700 * MB];
        disk.slow = Some(400 * MB);
        let result = run(&mut disk, false);
        let range = |start, len| Range { start, len };
        assert_eq!(
            result.bad,
            [range(5 * MB + 8192, 8192), range(700 * MB, 4096)]
        );
        assert_eq!((result.slow, result.bad_bytes()), (1, 12_288));
        let map = result.map();
        assert_eq!(
            (&map[2..3], &map[200..201], &map[350..351]),
            ("b", "s", "b")
        );
        assert_eq!(map.matches('g').count(), 397);
    }

    #[test]
    fn a_dead_area_does_not_take_forever() {
        let mut disk = Fake::new(10 * MB);
        disk.bad = (0..256).map(|i| 3 * MB + i * BLOCK).collect();
        let result = run(&mut disk, false);
        assert_eq!(
            result.bad,
            [Range {
                start: 3 * MB,
                len: MB
            }]
        );
        assert!(disk.reads < 60, "{}", disk.reads);
    }

    #[test]
    fn quick_reads_a_little_everywhere() {
        let mut disk = Fake::new(100_000 * MB);
        let result = run(&mut disk, true);
        assert_eq!(result.read, 400 * MB);
        assert_eq!(result.read, result.total);
        assert!(!result.map().contains('.'));
    }

    #[test]
    fn pulling_the_disk_out_and_cancelling_stop_the_scan() {
        let mut disk = Fake::new(10 * MB);
        disk.gone_after = 3;
        assert!(scan(&mut disk, false, &|| Ok(()), &mut |_| {}).is_err());
        let stop = || Err(io::ErrorKind::Interrupted.into());
        let mut disk = Fake::new(10 * MB);
        assert!(scan(&mut disk, false, &stop, &mut |_| {}).is_err());
        assert_eq!(disk.reads, 0);
    }
}
