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
}

impl LogTailer {
    /// Only lines written from now on (Client.txt reaches GBs). A file that appears later is read from its start.
    pub fn open_at_end(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let pos = std::fs::metadata(&path).map_or(0, |m| m.len());
        Self { path, pos, pending: Vec::new() }
    }

    /// Every line from the start: session replay and tests.
    pub fn open_from_start(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), pos: 0, pending: Vec::new() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Complete new lines since the last poll. A missing file is not an error: no lines.
    pub fn poll_lines(&mut self) -> io::Result<Vec<String>> {
        let size = match std::fs::metadata(&self.path) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        if size < self.pos {
            self.pos = 0;
            self.pending.clear();
        }
        if size == self.pos {
            return Ok(Vec::new());
        }
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.pos))?;
        let read = f.take(size - self.pos).read_to_end(&mut self.pending)?;
        self.pos += read as u64;
        let Some(nl) = self.pending.iter().rposition(|&b| b == b'\n') else { return Ok(Vec::new()) };
        let lines = String::from_utf8_lossy(&self.pending[..nl])
            .split('\n')
            .map(|l| l.trim_end_matches('\r').to_owned())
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
