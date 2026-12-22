use super::parse_line;
use crate::event::LogRecord;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Follows Client.txt by polling. The file is reopened on every poll so the game is never blocked
/// on Windows; an incomplete last line is held until its newline arrives; a truncated file restarts at 0.
pub struct LogTailer {
    path: PathBuf,
    pos: u64,
    pending: Vec<u8>,
    /// File size when opened: lines ending up to here are a replay, the rest is live.
    opened_len: u64,
    restarted: bool,
}

/// Written by the game at each launch.
pub const SESSION_MARK: &str = "***** LOG FILE OPENING *****";

impl LogTailer {
    /// Only lines written from now on (Client.txt reaches GBs). A file that appears later is read from its start.
    pub fn open_at_end(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let pos = std::fs::metadata(&path).map_or(0, |m| m.len());
        Self { path, pos, pending: Vec::new(), opened_len: pos, restarted: false }
    }

    /// From the last game launch ("LOG FILE OPENING"), so the app shows the running session when opened late.
    /// shortcut: only the last 64 MB are scanned; a longer session is picked up from that point.
    pub fn open_session(path: impl Into<PathBuf>) -> Self {
        const WINDOW: u64 = 64 << 20;
        const MARK: &[u8] = SESSION_MARK.as_bytes();
        let path = path.into();
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let start = size.saturating_sub(WINDOW);
        let mut buf = Vec::new();
        let read = File::open(&path).and_then(|mut f| {
            f.seek(SeekFrom::Start(start))?;
            f.take(size - start).read_to_end(&mut buf)
        });
        if read.is_err() {
            return Self::open_at_end(path);
        }
        // without the marker, a cut first line simply does not parse
        let from = buf.windows(MARK.len()).rposition(|w| w == MARK).unwrap_or(0);
        // the marker sits after a timestamp: start at its line
        let from = buf[..from].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        Self { path, pos: start + from as u64, pending: Vec::new(), opened_len: size, restarted: false }
    }

    /// Every line from the start: session replay and tests.
    pub fn open_from_start(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let opened_len = std::fs::metadata(&path).map_or(0, |m| m.len());
        Self { path, pos: 0, pending: Vec::new(), opened_len, restarted: false }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn opened_len(&self) -> u64 {
        self.opened_len
    }

    /// First line of the file: tells one Client.txt from another. Empty while there is none.
    pub fn file_id(&self) -> String {
        let mut head = Vec::new();
        let _ = File::open(&self.path).and_then(|f| f.take(256).read_to_end(&mut head));
        match head.iter().position(|&b| b == b'\n') {
            Some(nl) => String::from_utf8_lossy(&head[..nl]).trim_end().to_owned(),
            None => String::new(),
        }
    }

    /// `true` once after the file was truncated (positions start over).
    pub fn take_restarted(&mut self) -> bool {
        std::mem::take(&mut self.restarted)
    }

    /// Complete new lines since the last poll. A missing file is not an error: no lines.
    pub fn poll_lines(&mut self) -> io::Result<Vec<String>> {
        Ok(self.poll_positioned()?.into_iter().map(|(_, l)| l).collect())
    }

    /// Like `poll_lines`, with the file position right after each line's newline.
    pub fn poll_positioned(&mut self) -> io::Result<Vec<(u64, String)>> {
        let size = match std::fs::metadata(&self.path) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        if size < self.pos {
            self.pos = 0;
            self.pending.clear();
            self.opened_len = 0;
            self.restarted = true;
        }
        if size == self.pos {
            return Ok(Vec::new());
        }
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.pos))?;
        let read = f.take(size - self.pos).read_to_end(&mut self.pending)?;
        self.pos += read as u64;
        let Some(nl) = self.pending.iter().rposition(|&b| b == b'\n') else { return Ok(Vec::new()) };
        // positions come from the raw bytes: lossy decoding changes lengths
        let mut end = self.pos - self.pending.len() as u64;
        let lines = self.pending[..nl]
            .split(|&b| b == b'\n')
            .map(|raw| {
                end += raw.len() as u64 + 1;
                (end, String::from_utf8_lossy(raw).trim_end_matches('\r').to_owned())
            })
            .collect();
        self.pending.drain(..=nl);
        Ok(lines)
    }

    pub fn poll_records(&mut self) -> io::Result<Vec<LogRecord>> {
        Ok(self.poll_lines()?.iter().filter_map(|l| parse_line(l)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("eh2-tail-{}-{name}.txt", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn append(p: &Path, s: &str) {
        std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap().write_all(s.as_bytes()).unwrap();
    }

    #[test]
    fn holds_partial_line_and_restarts_on_truncate() {
        let p = temp("partial");
        let mut t = LogTailer::open_from_start(&p);
        assert!(t.poll_lines().unwrap().is_empty()); // missing file

        append(&p, "a\r\nb");
        assert_eq!(t.poll_lines().unwrap(), ["a"]);
        append(&p, "c\n");
        assert_eq!(t.poll_lines().unwrap(), ["bc"]);
        assert!(t.poll_lines().unwrap().is_empty());

        std::fs::write(&p, "new\n").unwrap(); // shorter than pos: truncated
        assert_eq!(t.poll_lines().unwrap(), ["new"]);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn positions_count_raw_bytes() {
        let p = temp("pos");
        std::fs::write(&p, b"id\r\n\xff\xfe\nabc\n").unwrap();
        let mut t = LogTailer::open_from_start(&p);
        assert_eq!(t.file_id(), "id");
        let ends: Vec<u64> = t.poll_positioned().unwrap().into_iter().map(|(e, _)| e).collect();
        assert_eq!(ends, [4, 7, 11]);
        assert_eq!(t.opened_len(), 11);
        std::fs::write(&p, "x\n").unwrap();
        assert_eq!(t.poll_positioned().unwrap(), [(2, "x".to_owned())]);
        assert!(t.take_restarted() && !t.take_restarted());
        assert_eq!(t.opened_len(), 0);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn open_session_starts_at_the_last_launch() {
        let p = temp("session");
        let line = |who: &str| format!("2026/05/19 11:45:25 1 2 [INFO Client 1] : {who} has been slain.\n");
        append(&p, &line("NoMarker"));
        assert_eq!(LogTailer::open_session(&p).poll_records().unwrap().len(), 1);
        append(&p, "2026/05/19 12:00:00 ***** LOG FILE OPENING *****\n");
        append(&p, &line("Exile"));
        let r = LogTailer::open_session(&p).poll_records().unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].event, crate::GameEvent::Death { character: "Exile".into() });
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn open_at_end_skips_history() {
        let p = temp("end");
        append(&p, "2026/05/19 11:45:25 1 2 [INFO Client 1] : Old has been slain.\n");
        let mut t = LogTailer::open_at_end(&p);
        assert!(t.poll_records().unwrap().is_empty());
        append(&p, "noise\n2026/05/19 11:45:26 1 2 [INFO Client 1] : New has been slain.\n");
        let r = t.poll_records().unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].event, crate::GameEvent::Death { character: "New".into() });
        std::fs::remove_file(&p).unwrap();
    }
}
